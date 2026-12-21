use crate::error::{Result, SsgError};
use crate::validate::validate_xml_content;
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone)]
pub struct PageContent {
    pub slug: String,
    pub title: String,
    pub description: Option<String>,
    pub canonical: Option<String>,
    pub layout: Option<String>,
    pub body: BodyContent,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum BodyContent {
    Markdown(String),
    HtmlFragment(String),
}

/// Validate a URL/path slug before it is used in an output path or route.
/// Keeping this alphabet small also avoids URL delimiter and encoding surprises.
pub fn validate_route_slug(slug: &str) -> Result<()> {
    let valid = !slug.is_empty()
        && slug != "."
        && slug != ".."
        && slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    if !valid {
        return Err(SsgError::PathTraversal(format!(
            "Invalid slug '{}': use only ASCII letters, digits, '-' or '_'",
            slug
        )));
    }
    Ok(())
}

/// Reject pages that would overwrite one another during output generation.
pub fn validate_unique_page_slugs(pages: &[PageContent]) -> Result<()> {
    let mut seen = HashSet::new();
    for page in pages {
        let key = page.slug.to_ascii_lowercase();
        if !seen.insert(key) {
            return Err(SsgError::SchemaValidation(format!(
                "Duplicate page slug '{}'; each page must have a unique slug",
                page.slug
            )));
        }
    }
    Ok(())
}

/// A page's `<canonical>` is later handed to templates as pre-escaped HTML, so
/// it must be validated here. It may be empty, an absolute http(s) URL, or a
/// root-relative path (`/about/`). Anything else, or any character that could
/// break out of an HTML attribute, is rejected.
fn validate_canonical(url: &str) -> Result<()> {
    if url.is_empty() {
        return Ok(());
    }
    if url.chars().any(|c| {
        c.is_control() || c.is_whitespace() || matches!(c, '\'' | '"' | '<' | '>' | '&' | '\\')
    }) {
        return Err(SsgError::Security(format!(
            "canonical '{}' contains a forbidden character",
            url
        )));
    }

    if url.starts_with('/') {
        if url.starts_with("//") {
            return Err(SsgError::Security(format!(
                "canonical '{}' must not be protocol-relative",
                url
            )));
        }
        // Parse as a URL reference to reject malformed percent escapes while
        // keeping the value root-relative.
        url::Url::parse(&format!("https://canonical.invalid{}", url))
            .map_err(|e| SsgError::Security(format!("canonical '{}' is malformed: {}", url, e)))?;
        return Ok(());
    }

    let parsed = url::Url::parse(url)
        .map_err(|e| SsgError::Security(format!("canonical '{}' is malformed: {}", url, e)))?;
    let authority = url
        .split_once("://")
        .map(|(_, remainder)| remainder.split('/').next().unwrap_or_default())
        .unwrap_or_default();
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || authority.contains('@')
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(SsgError::Security(format!(
            "canonical '{}' must be an http(s) URL with a host and no credentials, or a root-relative path",
            url
        )));
    }
    Ok(())
}

/// Parse a per-page fragment XML file (compatibility model).
pub fn parse_xml_page(xml: &str, schema: &str) -> Result<PageContent> {
    validate_xml_content(xml, schema)?;

    let doc = roxmltree::Document::parse(xml).map_err(|e| SsgError::XmlParse(format!("{}", e)))?;

    let root = doc.root_element();
    if root.tag_name().name() != "page" {
        return Err(SsgError::SchemaValidation(
            "Root element must be <page>".into(),
        ));
    }

    let layout = root.attribute("layout").map(|s| s.to_string());
    let slug = root
        .attribute("slug")
        .map(|s| s.to_string())
        .unwrap_or_else(|| "index".to_string());

    validate_route_slug(&slug)?;

    let mut title = String::new();
    let mut description = None;
    let mut canonical = None;
    let mut tags = Vec::new();

    if let Some(meta) = root.children().find(|n| n.has_tag_name("meta")) {
        for child in meta.children() {
            match child.tag_name().name() {
                "title" => title = child.text().unwrap_or("").to_string(),
                "description" => description = Some(child.text().unwrap_or("").to_string()),
                "canonical" => {
                    let value = child.text().unwrap_or("").trim().to_string();
                    validate_canonical(&value)?;
                    canonical = Some(value);
                }
                "tags" => {
                    for tag in child.children().filter(|n| n.has_tag_name("tag")) {
                        tags.push(tag.text().unwrap_or("").to_string());
                    }
                }
                _ => {}
            }
        }
    }

    let body = if let Some(body_node) = root.children().find(|n| n.has_tag_name("body")) {
        if let Some(md) = body_node.children().find(|n| n.has_tag_name("markdown")) {
            BodyContent::Markdown(collect_text(md))
        } else if let Some(html) = body_node.children().find(|n| n.has_tag_name("html")) {
            // The <html> fragment contains nested elements, so its content is
            // the concatenation of all descendants, not just the first text
            // node. Re-serialize the children back to XML so the sanitizer
            // sees the fragment as HTML, not stripped text.
            BodyContent::HtmlFragment(serialize_children(html))
        } else {
            BodyContent::Markdown(String::new())
        }
    } else {
        BodyContent::Markdown(String::new())
    };

    Ok(PageContent {
        slug,
        title,
        description,
        canonical,
        layout,
        body,
        tags,
    })
}

// ---------------------------------------------------------------------------
// Structured content model (theme-driven).
//
// A <site> document has metadata plus one or more <section> elements. Each
// section has a `name` that the theme declares in theme.toml and that maps to
// a component template. Sections contain typed child elements that the theme's
// component templates render.
// ---------------------------------------------------------------------------

/// A node in the structured content tree. Every element in the user's
/// content.xml becomes one of these.
/// A node in the element's content, in document order. Text and child
/// elements are interleaved as they appeared in the source XML. This is what
/// allows mixed content like "text <code>x</code> more text" to round-trip.
#[derive(Debug, Clone)]
pub enum Node {
    Text(String),
    Element(Element),
}

#[derive(Debug, Clone)]
pub struct Element {
    /// XML tag name, e.g. "entry", "paragraph", "link".
    pub tag: String,
    /// Attributes as (name, value) pairs. Attribute order is preserved.
    pub attrs: Vec<(String, String)>,
    /// Direct text content (concatenated across text nodes). Kept as a
    /// convenience for components that only need text.
    pub text: String,
    /// Child elements in document order. Kept as a convenience for components
    /// that only need element children. Note: order relative to text is lost
    /// here; use `nodes` for mixed content.
    pub children: Vec<Element>,
    /// Ordered content: text and elements interleaved as in the source.
    pub nodes: Vec<Node>,
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// True unless `enabled="false"` is explicitly present.
    pub fn is_enabled(&self) -> bool {
        !matches!(self.attr("enabled"), Some("false") | Some("0") | Some("no"))
    }
}

#[derive(Debug, Clone)]
pub struct Section {
    pub name: String,
    pub title: Option<String>,
    pub meta: Option<String>,
    pub enabled: bool,
    pub children: Vec<Element>,
}

#[derive(Debug, Clone)]
pub struct SiteContent {
    pub title: String,
    pub description: Option<String>,
    pub lang: Option<String>,
    pub sections: Vec<Section>,
}

/// Parse and schema-validate a structured `content.xml`.
///
/// `schema` is the active theme's content.rng. `supported_sections` comes from
/// theme.toml and is used for an early, human-friendly error when the user
/// writes a section the theme does not define. The schema is authoritative;
/// this check exists so the error is clearer than a raw RELAX NG message.
pub fn parse_site_xml(
    xml: &str,
    schema: &str,
    supported_sections: &[String],
) -> Result<SiteContent> {
    validate_xml_content(xml, schema)?;

    let doc = roxmltree::Document::parse(xml).map_err(|e| SsgError::XmlParse(format!("{}", e)))?;

    let root = doc.root_element();
    if root.tag_name().name() != "site" {
        return Err(SsgError::SchemaValidation(
            "Structured content root element must be <site>".into(),
        ));
    }

    let title = root
        .children()
        .find(|n| n.has_tag_name("title"))
        .and_then(|n| n.text())
        .unwrap_or("")
        .trim()
        .to_string();
    if title.is_empty() {
        return Err(SsgError::SchemaValidation(
            "<site> must contain a non-empty <title>".into(),
        ));
    }

    let description = root
        .children()
        .find(|n| n.has_tag_name("description"))
        .and_then(|n| n.text())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let lang = root.attribute("lang").map(|s| s.to_string()).or_else(|| {
        root.children()
            .find(|n| n.has_tag_name("lang"))
            .and_then(|n| n.text())
            .map(|s| s.trim().to_string())
    });

    let mut sections = Vec::new();
    let mut section_names = HashSet::new();
    for section_node in root.children().filter(|n| n.has_tag_name("section")) {
        let name = section_node
            .attribute("name")
            .ok_or_else(|| {
                SsgError::SchemaValidation("<section> requires a `name` attribute".into())
            })?
            .to_string();
        validate_route_slug(&name)?;
        if !section_names.insert(name.to_ascii_lowercase()) {
            return Err(SsgError::SchemaValidation(format!(
                "Duplicate section name/slug '{}' (section names are case-insensitive)",
                name
            )));
        }

        if !supported_sections.is_empty() && !supported_sections.contains(&name) {
            return Err(SsgError::SchemaValidation(format!(
                "Section '{}' is not declared by this theme. Supported sections: {}",
                name,
                supported_sections.join(", ")
            )));
        }

        let enabled = !matches!(
            section_node.attribute("enabled"),
            Some("false") | Some("0") | Some("no")
        );

        let title = section_node
            .children()
            .find(|n| n.has_tag_name("title"))
            .and_then(|n| n.text())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let meta = section_node
            .children()
            .find(|n| n.has_tag_name("meta"))
            .and_then(|n| n.text())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let mut children = Vec::new();
        for child in section_node.children().filter(|n| n.is_element()) {
            if child.has_tag_name("title") {
                continue;
            }
            children.push(element_from_node(child)?);
        }

        sections.push(Section {
            name,
            title,
            meta,
            enabled,
            children,
        });
    }

    if sections.is_empty() {
        return Err(SsgError::SchemaValidation(
            "<site> must contain at least one <section>".into(),
        ));
    }

    Ok(SiteContent {
        title,
        description,
        lang,
        sections,
    })
}

/// Re-serialize the children of an XML element as an HTML-like fragment
/// string. Element tags, attributes, and text are emitted in document order.
/// The output is a well-formed fragment; the sanitizer downstream handles
/// which tags and attributes survive.
fn serialize_children(node: roxmltree::Node) -> String {
    let mut out = String::new();
    for child in node.children() {
        serialize_node(child, &mut out);
    }
    out
}

fn serialize_node(node: roxmltree::Node, out: &mut String) {
    match node.node_type() {
        roxmltree::NodeType::Element => {
            out.push('<');
            out.push_str(node.tag_name().name());
            for attr in node.attributes() {
                out.push(' ');
                out.push_str(attr.name());
                out.push_str("=\"");
                // Escape attribute value characters that would break HTML.
                for c in attr.value().chars() {
                    match c {
                        '"' => out.push_str("&quot;"),
                        '&' => out.push_str("&amp;"),
                        '<' => out.push_str("&lt;"),
                        '>' => out.push_str("&gt;"),
                        _ => out.push(c),
                    }
                }
                out.push('"');
            }
            out.push('>');
            for child in node.children() {
                serialize_node(child, out);
            }
            out.push_str("</");
            out.push_str(node.tag_name().name());
            out.push('>');
        }
        roxmltree::NodeType::Text => {
            if let Some(t) = node.text() {
                // Escape text content for HTML.
                for c in t.chars() {
                    match c {
                        '&' => out.push_str("&amp;"),
                        '<' => out.push_str("&lt;"),
                        '>' => out.push_str("&gt;"),
                        _ => out.push(c),
                    }
                }
            }
        }
        _ => {}
    }
}

/// Concatenate all descendant text nodes in document order. Used for
/// <html> fragments and <markdown> content, where the text is not necessarily
/// a single text node (it can be split by comments, PIs, or — for <html> —
/// nested elements whose text is still part of the fragment).
fn collect_text(node: roxmltree::Node) -> String {
    let mut out = String::new();
    for child in node.children() {
        match child.node_type() {
            roxmltree::NodeType::Text => {
                if let Some(t) = child.text() {
                    out.push_str(t);
                }
            }
            roxmltree::NodeType::Element => {
                out.push_str(&collect_text(child));
            }
            _ => {}
        }
    }
    out
}

fn element_from_node(node: roxmltree::Node) -> Result<Element> {
    let tag = node.tag_name().name().to_string();
    let attrs: Vec<(String, String)> = node
        .attributes()
        .map(|a| (a.name().to_string(), a.value().to_string()))
        .collect();

    let mut text = String::new();
    let mut children = Vec::new();
    let mut nodes = Vec::new();

    for child in node.children() {
        match child.node_type() {
            roxmltree::NodeType::Text => {
                if let Some(t) = child.text() {
                    text.push_str(t);
                    nodes.push(Node::Text(t.to_string()));
                }
            }
            roxmltree::NodeType::Element => {
                let el = element_from_node(child)?;
                children.push(el.clone());
                nodes.push(Node::Element(el));
            }
            _ => {}
        }
    }

    Ok(Element {
        tag,
        attrs,
        text: text.trim().to_string(),
        children,
        nodes,
    })
}

/// Attrs as a template-friendly map (used by the renderer).
pub fn attrs_map(el: &Element) -> BTreeMap<String, String> {
    el.attrs.iter().cloned().collect()
}

/// Serialize an Element back into an HTML-like fragment string. Used by the
/// structured renderer for `<raw-html>` elements so their nested content is
/// preserved and passed through the sanitizer as real markup, not lost text.
pub fn serialize_element_html(el: &Element) -> String {
    let mut out = String::new();
    out.push('<');
    out.push_str(&el.tag);
    for (k, v) in &el.attrs {
        out.push(' ');
        out.push_str(k);
        out.push_str("=\"");
        for c in v.chars() {
            match c {
                '"' => out.push_str("&quot;"),
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                _ => out.push(c),
            }
        }
        out.push('"');
    }
    out.push('>');
    for node in &el.nodes {
        match node {
            Node::Text(t) => {
                for c in t.chars() {
                    match c {
                        '&' => out.push_str("&amp;"),
                        '<' => out.push_str("&lt;"),
                        '>' => out.push_str("&gt;"),
                        _ => out.push(c),
                    }
                }
            }
            Node::Element(child) => {
                out.push_str(&serialize_element_html(child));
            }
        }
    }
    out.push_str("</");
    out.push_str(&el.tag);
    out.push('>');
    out
}

#[cfg(test)]
mod tests {
    use super::{validate_route_slug, validate_unique_page_slugs, BodyContent, PageContent};

    fn page(slug: &str) -> PageContent {
        PageContent {
            slug: slug.to_string(),
            title: slug.to_string(),
            description: None,
            canonical: None,
            layout: None,
            body: BodyContent::Markdown(String::new()),
            tags: Vec::new(),
        }
    }

    #[test]
    fn route_slugs_allow_safe_segments_only() {
        for slug in ["home", "about-me", "docs_v2", "Page123"] {
            assert!(validate_route_slug(slug).is_ok(), "rejected {slug:?}");
        }
        for slug in [
            "",
            ".",
            "..",
            "../secret",
            "a/b",
            "a\\b",
            "a?b",
            "a#b",
            "two words",
            "é",
        ] {
            assert!(validate_route_slug(slug).is_err(), "accepted {slug:?}");
        }
    }

    #[test]
    fn page_slugs_are_unique_case_insensitively() {
        assert!(validate_unique_page_slugs(&[page("about"), page("contact")]).is_ok());
        assert!(validate_unique_page_slugs(&[page("About"), page("about")]).is_err());
    }

    #[test]
    fn canonical_urls_reject_credentials_and_accept_http_urls() {
        assert!(super::validate_canonical("https://example.com/about/?q=1").is_ok());
        assert!(super::validate_canonical("/about/").is_ok());
        assert!(super::validate_canonical("https://@example.com/about/").is_err());
        assert!(super::validate_canonical("//example.com/about/").is_err());
    }

    #[test]
    fn structured_section_names_are_unique_case_insensitively() {
        let xml = r#"<site><title>Test</title>
            <section name="home"><title>Home</title></section>
            <section name="HOME"><title>Another home</title></section>
        </site>"#;
        let schema = include_str!("../themes/default/content.rng");
        let supported = vec!["home".to_string(), "HOME".to_string()];
        let error = super::parse_site_xml(xml, schema, &supported)
            .expect_err("duplicate section names must be rejected");
        assert!(error.to_string().contains("Duplicate section"));
    }
}
