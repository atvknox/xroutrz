use crate::error::{Result, SsgError};
use pulldown_cmark::{html, CodeBlockKind, CowStr, Event, Options, Parser, Tag, TagEnd};

pub fn render_markdown(input: &str) -> Result<String> {
    render_markdown_with_highlighting(input, false)
}

/// Render Markdown and optionally add lightweight lexical highlighting to
/// fenced code blocks. Token contents are HTML-escaped before being wrapped
/// in fixed, themeable CSS classes.
pub fn render_markdown_with_highlighting(input: &str, highlight: bool) -> Result<String> {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_FOOTNOTES);
    options.insert(Options::ENABLE_STRIKETHROUGH);

    let parser = Parser::new_ext(input, options);
    let mut output = String::new();

    if highlight {
        let mut events = Vec::new();
        let mut code_block: Option<(String, String)> = None;

        for event in parser {
            match event {
                Event::Start(Tag::CodeBlock(kind)) if code_block.is_none() => {
                    let language = match kind {
                        CodeBlockKind::Fenced(language) => language.to_string(),
                        CodeBlockKind::Indented => String::new(),
                    };
                    code_block = Some((language, String::new()));
                }
                Event::Text(text) if code_block.is_some() => {
                    if let Some((_, code)) = code_block.as_mut() {
                        code.push_str(&text);
                    }
                }
                Event::End(TagEnd::CodeBlock) if code_block.is_some() => {
                    if let Some((language, code)) = code_block.take() {
                        events.push(Event::Html(CowStr::from(highlight_code_block(
                            &code, &language,
                        ))));
                    }
                }
                Event::SoftBreak | Event::HardBreak if code_block.is_some() => {
                    if let Some((_, code)) = code_block.as_mut() {
                        code.push('\n');
                    }
                }
                other if code_block.is_some() => {
                    if let Some((_, code)) = code_block.as_mut() {
                        match other {
                            Event::Code(value) | Event::InlineHtml(value) | Event::Html(value) => {
                                code.push_str(&value);
                            }
                            _ => {}
                        }
                    }
                }
                other => events.push(other),
            }
        }
        html::push_html(&mut output, events.into_iter());
    } else {
        html::push_html(&mut output, parser);
    }

    if output.is_empty() && !input.trim().is_empty() {
        return Err(SsgError::Markdown("Markdown produced empty output".into()));
    }

    Ok(output)
}

fn highlight_code_block(code: &str, language: &str) -> String {
    let language = language
        .split(|ch: char| ch.is_whitespace() || ch == ',')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let language_class: String = language
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();

    let mut output = String::from("<pre><code");
    if !language_class.is_empty() {
        output.push_str(" class=\"language-");
        output.push_str(&language_class);
        output.push('"');
    }
    output.push('>');
    tokenize_code(code, &language, &mut output);
    output.push_str("</code></pre>\n");
    output
}

fn tokenize_code(code: &str, language: &str, output: &mut String) {
    let chars: Vec<char> = code.chars().collect();
    let hash_comments = matches!(
        language,
        "py" | "python" | "sh" | "bash" | "shell" | "zsh" | "toml" | "yaml" | "yml" | "ini"
    );
    let sql_comments = language == "sql";
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        let next = chars.get(i + 1).copied();

        if ch == '<' && chars.get(i..i + 4) == Some(&['<', '!', '-', '-'][..]) {
            let start = i;
            i += 4;
            while i + 2 < chars.len() {
                if chars[i] == '-' && chars[i + 1] == '-' && chars[i + 2] == '>' {
                    i += 3;
                    break;
                }
                i += 1;
            }
            push_token("tok-comment", &chars[start..i], output);
            continue;
        }

        if (ch == '/' && next == Some('/')) || (ch == '-' && next == Some('-') && sql_comments) {
            let start = i;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            push_token("tok-comment", &chars[start..i], output);
            continue;
        }
        if ch == '/' && next == Some('*') {
            let start = i;
            i += 2;
            while i + 1 < chars.len() {
                if chars[i] == '*' && chars[i + 1] == '/' {
                    i += 2;
                    break;
                }
                i += 1;
            }
            push_token("tok-comment", &chars[start..i], output);
            continue;
        }

        if ch == '#' && hash_comments {
            let start = i;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            push_token("tok-comment", &chars[start..i], output);
            continue;
        }

        if matches!(ch, '\'' | '"' | '`') {
            let quote = ch;
            let start = i;
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' {
                    i = (i + 2).min(chars.len());
                    continue;
                }
                let current = chars[i];
                i += 1;
                if current == quote {
                    break;
                }
            }
            push_token("tok-string", &chars[start..i], output);
            continue;
        }

        if ch.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || matches!(chars[i], '_' | '.'))
            {
                i += 1;
            }
            push_token("tok-number", &chars[start..i], output);
            continue;
        }

        if ch.is_ascii_alphabetic() || ch == '_' || ch == '$' {
            let start = i;
            i += 1;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || matches!(chars[i], '_' | '$'))
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let class = if matches!(
                word.as_str(),
                "true" | "false" | "null" | "None" | "True" | "False" | "nil"
            ) {
                Some("tok-literal")
            } else if is_keyword(language, &word) {
                Some("tok-keyword")
            } else if word.chars().next().is_some_and(char::is_uppercase) {
                Some("tok-type")
            } else {
                None
            };
            if let Some(class) = class {
                push_token(class, &chars[start..i], output);
            } else {
                escape_text(&word, output);
            }
            continue;
        }

        escape_char(ch, output);
        i += 1;
    }
}

fn is_keyword(language: &str, word: &str) -> bool {
    let common = matches!(
        word,
        "if" | "else"
            | "for"
            | "while"
            | "return"
            | "break"
            | "continue"
            | "switch"
            | "case"
            | "default"
            | "try"
            | "catch"
            | "finally"
            | "throw"
            | "new"
            | "class"
            | "struct"
            | "enum"
            | "interface"
            | "extends"
            | "implements"
            | "public"
            | "private"
            | "protected"
            | "static"
            | "void"
            | "int"
            | "float"
            | "double"
            | "char"
            | "bool"
            | "var"
            | "const"
            | "let"
            | "function"
            | "import"
            | "from"
            | "as"
            | "export"
            | "async"
            | "await"
            | "yield"
            | "def"
            | "pass"
            | "lambda"
            | "with"
            | "raise"
            | "except"
            | "elif"
            | "match"
            | "mut"
            | "pub"
            | "use"
            | "impl"
            | "trait"
            | "mod"
            | "crate"
            | "where"
            | "type"
            | "ref"
            | "move"
            | "dyn"
            | "unsafe"
            | "extern"
            | "loop"
            | "in"
            | "of"
            | "fn"
            | "self"
            | "Self"
            | "super"
            | "package"
            | "select"
            | "insert"
            | "update"
            | "delete"
            | "create"
            | "table"
            | "primary"
            | "key"
            | "begin"
            | "commit"
            | "rollback"
    );
    if common {
        return true;
    }
    match language {
        "python" | "py" => matches!(
            word,
            "and" | "or" | "not" | "is" | "global" | "nonlocal" | "assert" | "del"
        ),
        "javascript" | "js" | "typescript" | "ts" | "jsx" | "tsx" => matches!(
            word,
            "typeof" | "instanceof" | "delete" | "undefined" | "this"
        ),
        "go" => matches!(
            word,
            "go" | "defer" | "select" | "chan" | "range" | "fallthrough"
        ),
        "sql" => matches!(
            word,
            "where"
                | "join"
                | "on"
                | "group"
                | "by"
                | "order"
                | "having"
                | "values"
                | "into"
                | "set"
        ),
        _ => false,
    }
}

fn push_token(class: &str, token: &[char], output: &mut String) {
    output.push_str("<span class=\"");
    output.push_str(class);
    output.push_str("\">");
    for ch in token {
        escape_char(*ch, output);
    }
    output.push_str("</span>");
}

fn escape_text(value: &str, output: &mut String) {
    for ch in value.chars() {
        escape_char(ch, output);
    }
}

fn escape_char(ch: char, output: &mut String) {
    match ch {
        '&' => output.push_str("&amp;"),
        '<' => output.push_str("&lt;"),
        '>' => output.push_str("&gt;"),
        '"' => output.push_str("&quot;"),
        '\'' => output.push_str("&#39;"),
        _ => output.push(ch),
    }
}

#[cfg(test)]
mod tests {
    use super::render_markdown_with_highlighting;

    #[test]
    fn syntax_highlighting_wraps_tokens_and_escapes_code() {
        let html = render_markdown_with_highlighting(
            "```rust\nfn main() { println!(\"<hi>\"); }\n```",
            true,
        )
        .expect("markdown should render");
        assert!(html.contains("tok-keyword"));
        assert!(html.contains("tok-string"));
        assert!(html.contains("&lt;hi&gt;"));
        assert!(!html.contains("<hi>"));
    }

    #[test]
    fn syntax_highlighting_is_optional() {
        let html = render_markdown_with_highlighting("```text\nhello\n```", false)
            .expect("markdown should render");
        assert!(!html.contains("tok-keyword"));
        assert!(html.contains("<pre>"));
    }
}
