//! Conservative HTML formatter used when minification is disabled.
//!
//! This is intentionally a source formatter, not an HTML reserializer: tag
//! markup, attributes, entities, inline text, and raw-text contents are kept
//! verbatim. It only adds indentation between structural block elements.

#[derive(Debug)]
enum Node {
    Text(String),
    Markup(String),
    Element(Element),
}

#[derive(Debug)]
struct Element {
    name: String,
    open: String,
    close: Option<String>,
    children: Vec<Node>,
    raw: bool,
}

const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

// These elements are parsed as raw text by HTML. `pre`, `textarea`, `title`,
// SVG and MathML are also kept opaque here so their whitespace is not changed.
const RAW_ELEMENTS: &[&str] = &[
    "script",
    "style",
    "textarea",
    "title",
    "xmp",
    "iframe",
    "noembed",
    "noframes",
    "plaintext",
    "pre",
    "listing",
    "svg",
    "math",
];

const BLOCK_ELEMENTS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "dd",
    "details",
    "dialog",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "li",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "table",
    "ul",
    "script",
    "style",
    "noscript",
];

const FORMAT_CONTAINERS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "dd",
    "details",
    "dialog",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "header",
    "li",
    "main",
    "nav",
    "noscript",
    "ol",
    "section",
    "table",
    "tbody",
    "tfoot",
    "thead",
    "tr",
    "ul",
];

/// Format rendered HTML with four-space indentation.
///
/// Structural elements are placed on separate lines. Inline content and the
/// contents of whitespace-sensitive elements (`script`, `style`, `pre`,
/// `textarea`, `title`, SVG, and MathML) are preserved byte-for-byte.
pub fn format_html(input: &str) -> String {
    format_html_document(input, true)
}

/// Format a standalone CSS or JavaScript asset. Unsupported formats, invalid
/// UTF-8, or parser errors return `None`, allowing the caller to copy the
/// original file unchanged.
pub fn is_format_asset(path: &std::path::Path) -> bool {
    matches!(
        path.extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("css" | "js" | "mjs" | "cjs")
    )
}

pub fn format_asset_bytes(path: &std::path::Path, source: &[u8]) -> Option<Vec<u8>> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    let language = match extension.as_str() {
        "css" => tidy::Language::hint("css")?,
        "js" | "mjs" | "cjs" => tidy::Language::hint("js")?,
        _ => return None,
    };
    let text = std::str::from_utf8(source).ok()?;
    let path_hint = path.to_str();

    match format_with_tidy(text, language, path_hint) {
        Ok(formatted) => Some(formatted.into_bytes()),
        Err(error) => {
            eprintln!(
                "Warning: could not format asset {}: {}; copying it unchanged",
                path.display(),
                error
            );
            None
        }
    }
}

fn format_with_tidy(
    source: &str,
    language: tidy::Language,
    path: Option<&str>,
) -> std::result::Result<String, tidy::Error> {
    let mut options = tidy::Options::default();

    options.share(&tidy::Shared {
        indent: Some(4),
        tabs: Some(false),
        ..tidy::Shared::default()
    });

    let mut embed = |_: tidy::embed::Request<'_>| -> Option<String> { None };
    tidy::format(source, language, &options, path, &mut embed)
}

fn attribute_value(tag: &str, wanted: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let mut cursor = 1;

    // Skip the element name.
    while cursor < bytes.len()
        && !bytes[cursor].is_ascii_whitespace()
        && !matches!(bytes[cursor], b'>' | b'/')
    {
        cursor += 1;
    }

    while cursor < bytes.len() {
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }

        if cursor >= bytes.len() || bytes[cursor] == b'>' {
            break;
        }

        if bytes[cursor] == b'/' {
            cursor += 1;
            continue;
        }

        let start = cursor;

        while cursor < bytes.len()
            && !bytes[cursor].is_ascii_whitespace()
            && !matches!(bytes[cursor], b'=' | b'/' | b'>')
        {
            cursor += 1;
        }

        if cursor == start {
            cursor += 1;
            continue;
        }

        let name = String::from_utf8_lossy(&bytes[start..cursor]);

        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }

        let value = if bytes.get(cursor) == Some(&b'=') {
            cursor += 1;

            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }

            if cursor >= bytes.len() {
                String::new()
            } else if matches!(bytes[cursor], b'\'' | b'"') {
                let quote = bytes[cursor];
                cursor += 1;
                let value_start = cursor;

                while cursor < bytes.len() && bytes[cursor] != quote {
                    cursor += 1;
                }

                let value = String::from_utf8_lossy(&bytes[value_start..cursor]).into_owned();

                if cursor < bytes.len() {
                    cursor += 1;
                }

                value
            } else {
                let value_start = cursor;

                while cursor < bytes.len()
                    && !bytes[cursor].is_ascii_whitespace()
                    && bytes[cursor] != b'>'
                {
                    cursor += 1;
                }

                String::from_utf8_lossy(&bytes[value_start..cursor]).into_owned()
            }
        } else {
            String::new()
        };

        if name.eq_ignore_ascii_case(wanted) {
            return Some(value);
        }
    }

    None
}

fn normalized_mime(value: &str) -> String {
    value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

fn embedded_language(element: &Element) -> Option<tidy::Language> {
    match element.name.as_str() {
        "style" => {
            if let Some(value) = attribute_value(&element.open, "type") {
                if normalized_mime(&value) != "text/css" {
                    return None;
                }
            }

            tidy::Language::hint("css")
        }

        "script" => {
            // External scripts have no inline source to format.
            if attribute_value(&element.open, "src").is_some() {
                return None;
            }

            if let Some(value) = attribute_value(&element.open, "type") {
                let mime = normalized_mime(&value);

                if !matches!(
                    mime.as_str(),
                    "" | "module"
                        | "text/javascript"
                        | "application/javascript"
                        | "text/ecmascript"
                        | "application/ecmascript"
                        | "application/x-javascript"
                ) {
                    // Preserve JSON, import maps and custom script types.
                    return None;
                }
            }

            tidy::Language::hint("js")
        }

        _ => None,
    }
}

fn format_embedded_body(element: &Element) -> Option<String> {
    let language = embedded_language(element)?;

    let source = element
        .children
        .iter()
        .filter_map(|child| match child {
            Node::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<String>();

    if source.trim().is_empty() {
        return None;
    }

    match format_with_tidy(&source, language, None) {
        Ok(formatted) => Some(formatted),
        Err(error) => {
            eprintln!(
                "Warning: could not format embedded {} content: {}; preserving original",
                element.name, error
            );
            None
        }
    }
}

fn render_formatted_raw(source: &str, depth: usize, output: &mut String) {
    let body = source.trim_matches(|character| matches!(character, '\r' | '\n'));

    if body.trim().is_empty() {
        return;
    }

    let lines: Vec<&str> = body.lines().collect();

    output.push('\n');

    for (index, line) in lines.iter().enumerate() {
        push_indent(output, depth + 1);
        output.push_str(line);

        if index + 1 < lines.len() {
            output.push('\n');
        }
    }

    output.push('\n');
    push_indent(output, depth);
}

fn format_html_document(input: &str, format_embedded: bool) -> String {
    let nodes = parse_document(input);
    let mut output = String::with_capacity(input.len() + input.len() / 8);

    for node in &nodes {
        if is_whitespace_text(node) {
            continue;
        }

        if !output.is_empty() && !output.ends_with('\n') {
            output.push('\n');
        }

        render_node(node, 0, &mut output, format_embedded);

        if !output.ends_with('\n') {
            output.push('\n');
        }
    }

    output
}

fn parse_document(input: &str) -> Vec<Node> {
    let bytes = input.as_bytes();
    let mut roots = Vec::new();
    let mut stack: Vec<Element> = Vec::new();
    let mut cursor = 0;

    while cursor < bytes.len() {
        if bytes[cursor] != b'<' {
            let next = bytes[cursor..]
                .iter()
                .position(|byte| *byte == b'<')
                .map(|offset| cursor + offset)
                .unwrap_or(bytes.len());
            append_node(
                &mut stack,
                &mut roots,
                Node::Text(input[cursor..next].to_string()),
            );
            cursor = next;
            continue;
        }

        if input[cursor..].starts_with("<!--") {
            let end = input[cursor + 4..]
                .find("-->")
                .map(|offset| cursor + 4 + offset + 3)
                .unwrap_or(bytes.len());
            append_node(
                &mut stack,
                &mut roots,
                Node::Markup(input[cursor..end].to_string()),
            );
            cursor = end;
            continue;
        }

        // Doctypes, processing instructions and declarations are standalone
        // markup tokens. Their source spelling is retained exactly.
        if input[cursor..].starts_with("<!") || input[cursor..].starts_with("<?") {
            let end = find_tag_end(input, cursor)
                .map(|end| end + 1)
                .unwrap_or(bytes.len());
            append_node(
                &mut stack,
                &mut roots,
                Node::Markup(input[cursor..end].to_string()),
            );
            cursor = end;
            continue;
        }

        let Some(tag_end) = find_tag_end(input, cursor) else {
            append_node(
                &mut stack,
                &mut roots,
                Node::Text(input[cursor..].to_string()),
            );
            break;
        };
        let token_end = tag_end + 1;
        let token = &input[cursor..token_end];
        let Some((name, closing)) = parse_tag_name(token) else {
            append_node(&mut stack, &mut roots, Node::Text("<".to_string()));
            cursor += 1;
            continue;
        };

        if closing {
            close_element(&mut stack, &mut roots, &name, token);
            cursor = token_end;
            continue;
        }

        let self_closing = token[..token.len() - 1].trim_end().ends_with('/');
        if VOID_ELEMENTS.contains(&name.as_str()) || self_closing {
            append_node(
                &mut stack,
                &mut roots,
                Node::Element(Element {
                    name,
                    open: token.to_string(),
                    close: None,
                    children: Vec::new(),
                    raw: false,
                }),
            );
            cursor = token_end;
            continue;
        }

        if RAW_ELEMENTS.contains(&name.as_str()) {
            let content_start = token_end;
            if name == "plaintext" {
                append_node(
                    &mut stack,
                    &mut roots,
                    Node::Element(Element {
                        name,
                        open: token.to_string(),
                        close: None,
                        children: vec![Node::Text(input[content_start..].to_string())],
                        raw: true,
                    }),
                );
                break;
            }
            if let Some(close_start) = find_raw_close(input, &name, content_start) {
                let close_end = find_tag_end(input, close_start)
                    .map(|end| end + 1)
                    .unwrap_or(bytes.len());
                append_node(
                    &mut stack,
                    &mut roots,
                    Node::Element(Element {
                        name,
                        open: token.to_string(),
                        close: Some(input[close_start..close_end].to_string()),
                        children: vec![Node::Text(input[content_start..close_start].to_string())],
                        raw: true,
                    }),
                );
                cursor = close_end;
            } else {
                append_node(
                    &mut stack,
                    &mut roots,
                    Node::Element(Element {
                        name,
                        open: token.to_string(),
                        close: None,
                        children: vec![Node::Text(input[content_start..].to_string())],
                        raw: true,
                    }),
                );
                break;
            }
            continue;
        }

        stack.push(Element {
            name,
            open: token.to_string(),
            close: None,
            children: Vec::new(),
            raw: false,
        });
        cursor = token_end;
    }

    while let Some(element) = stack.pop() {
        append_node(&mut stack, &mut roots, Node::Element(element));
    }

    roots
}

fn append_node(stack: &mut [Element], roots: &mut Vec<Node>, node: Node) {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(node);
    } else {
        roots.push(node);
    }
}

fn close_element(stack: &mut Vec<Element>, roots: &mut Vec<Node>, name: &str, closing: &str) {
    let Some(position) = stack.iter().rposition(|element| element.name == name) else {
        append_node(stack, roots, Node::Markup(closing.to_string()));
        return;
    };

    while stack.len() - 1 > position {
        if let Some(unclosed) = stack.pop() {
            append_node(stack, roots, Node::Element(unclosed));
        }
    }

    if let Some(mut element) = stack.pop() {
        element.close = Some(closing.to_string());
        append_node(stack, roots, Node::Element(element));
    }
}

fn find_tag_end(input: &str, start: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut quote = None;
    for (offset, byte) in bytes.iter().enumerate().skip(start + 1) {
        match (*byte, quote) {
            (b'\'', None) => quote = Some(b'\''),
            (b'"', None) => quote = Some(b'"'),
            (b'\'', Some(b'\'')) | (b'"', Some(b'"')) => quote = None,
            (b'>', None) => return Some(offset),
            _ => {}
        }
    }
    None
}

fn parse_tag_name(token: &str) -> Option<(String, bool)> {
    let bytes = token.as_bytes();
    if bytes.first() != Some(&b'<') {
        return None;
    }

    let mut cursor = 1;
    while bytes
        .get(cursor)
        .is_some_and(|byte| byte.is_ascii_whitespace())
    {
        cursor += 1;
    }
    let closing = bytes.get(cursor) == Some(&b'/');
    if closing {
        cursor += 1;
        while bytes
            .get(cursor)
            .is_some_and(|byte| byte.is_ascii_whitespace())
        {
            cursor += 1;
        }
    }

    let start = cursor;
    while bytes
        .get(cursor)
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_' | b':'))
    {
        cursor += 1;
    }

    if cursor == start {
        return None;
    }

    Some((token[start..cursor].to_ascii_lowercase(), closing))
}

fn find_raw_close(input: &str, name: &str, from: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut needle = Vec::with_capacity(name.len() + 2);
    needle.extend_from_slice(b"</");
    needle.extend_from_slice(name.as_bytes());

    for (index, window) in bytes.windows(needle.len()).enumerate().skip(from) {
        if window[0] == b'<' && window.eq_ignore_ascii_case(&needle) {
            let next = bytes.get(index + needle.len()).copied();
            if next.is_some_and(|byte| byte == b'>' || byte.is_ascii_whitespace()) {
                return Some(index);
            }
        }
    }
    None
}

fn is_whitespace_text(node: &Node) -> bool {
    matches!(node, Node::Text(text) if text.trim().is_empty())
}

fn is_block_element(name: &str) -> bool {
    BLOCK_ELEMENTS.contains(&name)
}

fn should_format_children(element: &Element) -> bool {
    if element.raw || element.children.is_empty() {
        return false;
    }

    let force_children = matches!(element.name.as_str(), "html" | "head" | "body");
    let mut has_block_child = false;

    for child in &element.children {
        match child {
            Node::Text(text) if text.trim().is_empty() => {}
            Node::Text(_) => return false,
            Node::Markup(_) => {}
            Node::Element(child) => {
                if force_children || is_block_element(&child.name) {
                    has_block_child = true;
                } else {
                    return false;
                }
            }
        }
    }

    if force_children {
        true
    } else {
        FORMAT_CONTAINERS.contains(&element.name.as_str()) && has_block_child
    }
}

fn render_node(node: &Node, depth: usize, output: &mut String, format_embedded: bool) {
    match node {
        Node::Text(text) | Node::Markup(text) => output.push_str(text),
        Node::Element(element) => render_element(element, depth, output, format_embedded),
    }
}

fn render_element(element: &Element, depth: usize, output: &mut String, format_embedded: bool) {
    output.push_str(&element.open);

    if element.raw {
        let formatted = if format_embedded {
            format_embedded_body(element)
        } else {
            None
        };

        if let Some(formatted) = formatted {
            render_formatted_raw(&formatted, depth, output);
        } else {
            for child in &element.children {
                render_node(child, depth + 1, output, false);
            }
        }
    } else if should_format_children(element) {
        let children: Vec<&Node> = element
            .children
            .iter()
            .filter(|child| !is_whitespace_text(child))
            .collect();

        if !children.is_empty() {
            output.push('\n');

            for (index, child) in children.iter().enumerate() {
                push_indent(output, depth + 1);
                render_node(child, depth + 1, output, format_embedded);

                if index + 1 < children.len() {
                    output.push('\n');
                }
            }

            output.push('\n');
            push_indent(output, depth);
        }
    } else {
        for child in &element.children {
            render_node(child, depth + 1, output, format_embedded);
        }
    }

    if let Some(close) = &element.close {
        output.push_str(close);
    }
}

fn push_indent(output: &mut String, depth: usize) {
    for _ in 0..depth {
        output.push_str("    ");
    }
}

#[cfg(test)]
mod tests {
    use super::{format_asset_bytes, format_html, format_html_document};

    #[test]
    fn formats_document_structure_with_four_space_indentation() {
        let input = "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Example</title></head><body><main><h1>Hello</h1><p>A <strong>small</strong> test.</p></main></body></html>";
        let output = format_html(input);
        let normalized = output.to_ascii_lowercase();
        assert!(
            normalized.starts_with("<!doctype html>\n<html lang=\"en\">"),
            "Unexpected formatted HTML prefix: {output:?}"
        );
        assert!(output.contains("\n    <head>"));
        assert!(output.contains("\n        <meta charset=\"utf-8\">"));
        assert!(output.contains("\n    </head>"));
        assert!(output.contains("<p>A <strong>small</strong> test.</p>"));
        assert!(output.ends_with("</html>\n"));
    }

    #[test]
    fn formats_embedded_css_and_javascript_but_preserves_preformatted_text() {
        let input = concat!(
            "<!doctype html><html><body><p>Hello <em>there</em>!</p>",
            "<script>const value = '<tag>';run(value);</script>",
            "<style>.x{white-space:pre;color:red}</style>",
            "<pre>  first line\n    second line  </pre>",
            "<textarea>  first\nsecond  </textarea></body></html>"
        );
        let output = format_html(input);

        assert!(output.contains("<p>Hello <em>there</em>!</p>"));
        let script_start = output.find("<script>").expect("script tag") + "<script>".len();
        let script_end = output[script_start..]
            .find("</script>")
            .map(|offset| script_start + offset)
            .expect("script close tag");
        let script = &output[script_start..script_end];
        assert!(script.contains("const value"));
        assert!(script.contains("run(value"));
        assert!(
            script.lines().count() >= 2,
            "JavaScript should be formatted onto separate lines"
        );

        let style_start = output.find("<style>").expect("style tag") + "<style>".len();
        let style_end = output[style_start..]
            .find("</style>")
            .map(|offset| style_start + offset)
            .expect("style close tag");
        let style = &output[style_start..style_end];
        assert!(style.contains(".x {"));
        assert!(style.contains("color: red;"));
        assert!(
            style.lines().count() >= 3,
            "CSS declarations should be formatted onto separate lines"
        );
        assert!(output.contains("<pre>  first line\n    second line  </pre>"));
        assert!(output.contains("<textarea>  first\nsecond  </textarea>"));
    }

    #[test]
    fn formats_external_css_and_javascript_assets() {
        use std::path::Path;

        let css = format_asset_bytes(Path::new("style.css"), b"body{color:red;margin:0}")
            .expect("CSS should format");
        let css = String::from_utf8(css).expect("formatted CSS is UTF-8");
        assert!(css.contains("body {"));
        assert!(css.contains("color: red;"));

        let js = format_asset_bytes(
            Path::new("script.js"),
            b"function greet(){console.log('hello')}greet()",
        )
        .expect("JavaScript should format");
        let js = String::from_utf8(js).expect("formatted JavaScript is UTF-8");
        assert!(js.contains("function greet()"));
        assert!(js.contains("console.log"));
        assert!(js.contains("greet();"));
    }

    #[test]
    fn unsupported_assets_are_left_to_the_copy_pipeline() {
        use std::path::Path;
        assert!(format_asset_bytes(Path::new("image.png"), b"not text").is_none());
    }

    #[test]
    fn preserves_inline_spacing_and_raw_text_contents() {
        let input = concat!(
            "<!doctype html><html><body><p>Hello <em>there</em>!</p>",
            "<script>const value = '<tag>';\nrun(value);</script>",
            "<style>.x { white-space: pre; }</style>",
            "<pre>  first line\n    second line  </pre>",
            "<textarea>  first\nsecond  </textarea></body></html>"
        );
        let output = format_html_document(input, false);

        assert!(output.contains("<p>Hello <em>there</em>!</p>"));
        assert!(output.contains("<script>const value = '<tag>';\nrun(value);</script>"));
        assert!(output.contains("<style>.x { white-space: pre; }</style>"));
        assert!(output.contains("<pre>  first line\n    second line  </pre>"));
        assert!(output.contains("<textarea>  first\nsecond  </textarea>"));
    }

    #[test]
    fn formatting_is_idempotent() {
        let input = "<!DOCTYPE html><html><head><title>Test</title></head><body><div><p>Hello</p><p>World</p></div></body></html>";
        let once = format_html(input);
        let twice = format_html(&once);
        assert_eq!(once, twice);
    }

    #[test]
    fn attributes_with_greater_than_inside_quotes_are_not_split() {
        let input = "<html><body><div data-value=\"a > b\"><p>safe</p></div></body></html>";
        let output = format_html(input);
        assert!(output.contains("<div data-value=\"a > b\">"));
        assert!(output.contains("<p>safe</p>"));
    }
}
