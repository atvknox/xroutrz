use xroutrz::render::markdown::render_markdown;
use xroutrz::render::sanitize::sanitize_html;
use xroutrz::validate::validate_xml_content;

const SCHEMA: &str = include_str!("../schemas/pages.rng");

#[test]
fn test_valid_xml_page() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<page layout="default.html" slug="test">
  <meta>
    <title>Test</title>
    <description>Desc</description>
  </meta>
  <body><markdown># Hello</markdown></body>
</page>"#;
    validate_xml_content(xml, SCHEMA).expect("valid page should pass schema");
}

#[test]
fn test_malformed_xml_rejected() {
    let xml = "<page><meta><title>Broken</title></meta>";
    assert!(validate_xml_content(xml, SCHEMA).is_err());
}

#[test]
fn test_dtd_rejected() {
    let xml = r#"<?xml version="1.0"?>
<!DOCTYPE page [<!ENTITY xxe SYSTEM "file:///etc/passwd">]>
<page><meta><title>Test</title></meta><body><markdown>&xxe;</markdown></body></page>"#;
    assert!(validate_xml_content(xml, SCHEMA).is_err());
}

#[test]
fn test_unexpected_element_rejected() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<page>
  <meta><title>Test</title><evil>bad</evil></meta>
  <body><markdown>hi</markdown></body>
</page>"#;
    assert!(validate_xml_content(xml, SCHEMA).is_err());
}

#[test]
fn test_excessive_nesting_rejected() {
    let mut xml = String::from("<page><meta><title>Deep</title></meta><body><markdown>");
    for _ in 0..200 {
        xml.push_str("<div>");
    }
    xml.push('x');
    for _ in 0..200 {
        xml.push_str("</div>");
    }
    xml.push_str("</markdown></body></page>");
    assert!(validate_xml_content(&xml, SCHEMA).is_err());
}

#[test]
fn test_oversized_input_rejected() {
    let huge = "A".repeat(11 * 1024 * 1024);
    let xml = format!(
        "<page><meta><title>Big</title></meta><body><markdown>{}</markdown></body></page>",
        huge
    );
    assert!(validate_xml_content(&xml, SCHEMA).is_err());
}

#[test]
fn test_script_sanitized() {
    let dirty = r#"<p>Hello</p><script>alert('xss')</script>"#;
    let clean = sanitize_html(dirty).expect("sanitize should succeed");
    assert!(!clean.contains("<script"));
    assert!(!clean.contains("alert"));
    assert!(clean.contains("Hello"));
}

#[test]
fn test_inline_event_handler_stripped() {
    let dirty = r#"<p onclick="alert('xss')">Click me</p>"#;
    let clean = sanitize_html(dirty).expect("sanitize should succeed");
    assert!(!clean.contains("onclick"));
    assert!(clean.contains("Click me"));
}

#[test]
fn sanitizer_preserves_security_looking_text_in_code_samples() {
    let dirty =
        r#"<pre><code>onclick="example()" style="color:red" javascript:alert(1)</code></pre>"#;
    let clean = sanitize_html(dirty).expect("inert text must not fail sanitization");
    assert!(clean.contains("onclick="));
    assert!(clean.contains("style="));
    assert!(clean.contains("javascript:"));
    assert!(clean.contains("<code>"));
}

#[test]
fn sanitizer_removes_content_ids_to_prevent_dom_clobbering() {
    let dirty = r#"<h1 id="location">Title</h1><div id="__proto__">Body</div>"#;
    let clean = sanitize_html(dirty).expect("sanitize");
    assert!(clean.contains("Title"));
    assert!(clean.contains("Body"));
    assert!(!clean.contains(" id="));
}

#[test]
fn test_javascript_url_rejected() {
    let dirty = r#"<a href="javascript:alert('xss')">Click</a>"#;
    let clean = sanitize_html(dirty).expect("sanitize should succeed");
    assert!(!clean.to_lowercase().contains("javascript:"));
}

#[test]
fn test_iframe_rejected() {
    let dirty = r#"<iframe src="https://evil.com"></iframe>"#;
    let clean = sanitize_html(dirty).expect("sanitize should succeed");
    assert!(!clean.contains("<iframe"));
}

#[test]
fn test_svg_rejected() {
    let dirty = r#"<svg onload="alert('xss')"></svg>"#;
    let clean = sanitize_html(dirty).expect("sanitize should succeed");
    assert!(!clean.contains("<svg"));
}

#[test]
fn test_form_rejected() {
    let dirty = r#"<form action="https://evil.com"><input name="x"></form>"#;
    let clean = sanitize_html(dirty).expect("sanitize should succeed");
    assert!(!clean.contains("<form"));
    assert!(!clean.contains("<input"));
}

#[test]
fn test_markdown_rendering() {
    let md = "# Hello\n\nThis is **bold** and *italic*.";
    let html = render_markdown(md).expect("markdown render");
    assert!(html.contains("<h1>Hello</h1>"));
    assert!(html.contains("<strong>bold</strong>"));
    assert!(html.contains("<em>italic</em>"));
}

#[test]
fn test_markdown_javascript_link_then_sanitize() {
    let md = "[link](javascript:alert('xss'))";
    let html = render_markdown(md).expect("markdown render");
    let safe = sanitize_html(&html).expect("sanitize");
    assert!(!safe.to_lowercase().contains("javascript:"));
}

#[test]
fn test_link_rel_added() {
    let dirty = r#"<a href="https://example.com">link</a>"#;
    let clean = sanitize_html(dirty).expect("sanitize");
    assert!(clean.contains("rel=\"noopener noreferrer\""));
}

#[test]
fn test_slug_with_dotdot_rejected() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<page slug="../etc">
  <meta><title>Bad</title></meta>
  <body><markdown>hi</markdown></body>
</page>"#;
    use xroutrz::content::parse_xml_page;
    assert!(
        parse_xml_page(xml, SCHEMA).is_err(),
        "slug with .. must be rejected"
    );
}

#[test]
fn test_slug_containing_slash_rejected() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<page slug="a/b">
  <meta><title>Bad</title></meta>
  <body><markdown>hi</markdown></body>
</page>"#;
    use xroutrz::content::parse_xml_page;
    assert!(
        parse_xml_page(xml, SCHEMA).is_err(),
        "slug with / must be rejected"
    );
}

#[test]
fn test_base_url_rejects_script_injection() {
    let tmp = std::env::temp_dir().join("ssg_base_url_test");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let bad = "title = \"T\"\ndescription = \"D\"\nbase_url = \"https://example.com/\\\"><script>alert(1)</script>\"\n\n[features]\n[theme]\n";
    std::fs::write(tmp.join("ssg.toml"), bad).unwrap();
    let result = xroutrz::config::load_config(&tmp);
    let _ = std::fs::remove_dir_all(&tmp);
    assert!(
        result.is_err(),
        "base_url with HTML-breaking chars must be rejected"
    );
}

#[test]
fn test_minify_preserves_pre_whitespace() {
    let html = "<html><body><pre>  line1\n  line2\n</pre></body></html>";
    let minified = xroutrz::minify_html(html).expect("minify should succeed");
    assert!(
        minified.contains("  line1\n  line2\n"),
        "pre content must be preserved verbatim: got {:?}",
        minified
    );
}

#[test]
fn test_minify_preserves_attribute_values() {
    let html = r#"<html><body><a href="https://example.com/?a=1&amp;b=2" title="Hello World">x</a></body></html>"#;
    let minified = xroutrz::minify_html(html).expect("minify should succeed");
    assert!(
        minified.contains("https://example.com/?a=1&amp;b=2"),
        "href must be preserved"
    );
    assert!(minified.contains("Hello World"), "title must be preserved");
}

#[test]
fn test_minify_removes_comments() {
    let html = "<html><body><!-- secret comment --><p>hi</p></body></html>";
    let minified = xroutrz::minify_html(html).expect("minify should succeed");
    assert!(
        !minified.contains("secret comment"),
        "comments must be stripped"
    );
    assert!(minified.contains("<p>hi</p>"));
}

#[test]
fn test_features_default_has_minify_off_and_rss_off() {
    let f = xroutrz::config::Features::default();
    assert!(f.markdown, "markdown on by default");
    assert!(!f.html_minify, "html_minify off by default");
    assert!(f.dev_server, "dev_server on by default");
    assert!(!f.rss, "rss off by default");
    assert!(!f.sitemap, "sitemap off by default");
    assert!(!f.search_index, "search_index off by default");
    assert!(!f.syntax_highlight, "syntax_highlight off by default");
    assert!(!f.asset_fingerprint, "asset_fingerprint off by default");
}

#[test]
fn test_link_rel_added_doc() {
    // The rel attribute is added by ammonia's link_rel setting, which is
    // part of the sanitization boundary. Duplicated here as a smoke test
    // after the crate split.
    let dirty = r#"<a href="https://example.com">link</a>"#;
    let clean = sanitize_html(dirty).expect("sanitize");
    assert!(clean.contains("rel=\"noopener noreferrer\""));
}

// ---------------------------------------------------------------------------
// pages-model <canonical> validation
// ---------------------------------------------------------------------------

fn page_with_canonical(canonical: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<page layout="default.html" slug="test">
  <meta>
    <title>T</title>
    <canonical>{}</canonical>
  </meta>
  <body><markdown>hi</markdown></body>
</page>"#,
        canonical
    )
}

#[test]
fn test_canonical_attribute_injection_rejected() {
    use xroutrz::content::parse_xml_page;
    for bad in [
        "https://example.com/&quot;&gt;&lt;script&gt;",
        "https://example.com/\" onmouseover=\"x",
        "https://example.com/'><b>",
        "javascript:alert(1)",
        "data:text/html,hi",
        "//evil.example/path",
        "relative/path",
    ] {
        // The XML-escaped forms above decode to HTML-breaking characters;
        // raw quotes are written as-is inside element text, which is legal XML.
        let xml = page_with_canonical(bad);
        assert!(
            parse_xml_page(&xml, SCHEMA).is_err(),
            "canonical {:?} must be rejected",
            bad
        );
    }
}

#[test]
fn test_canonical_legitimate_values_accepted() {
    use xroutrz::content::parse_xml_page;
    for (input, expected) in [
        ("https://example.com/about/", "https://example.com/about/"),
        ("http://example.com/", "http://example.com/"),
        ("/about/", "/about/"),
        ("", ""),
        // surrounding whitespace in the XML is trimmed, not rejected
        ("\n   https://example.com/x/\n  ", "https://example.com/x/"),
    ] {
        let xml = page_with_canonical(input);
        let page = parse_xml_page(&xml, SCHEMA)
            .unwrap_or_else(|e| panic!("canonical {:?} should be accepted: {}", input, e));
        assert_eq!(page.canonical.as_deref(), Some(expected));
    }
}

#[test]
fn test_page_without_canonical_still_parses() {
    use xroutrz::content::parse_xml_page;
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<page layout="default.html" slug="test">
  <meta><title>T</title></meta>
  <body><markdown>hi</markdown></body>
</page>"#;
    let page = parse_xml_page(xml, SCHEMA).expect("page without canonical must parse");
    assert!(page.canonical.is_none());
}
