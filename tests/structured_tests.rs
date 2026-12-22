use xroutrz::content::parse_site_xml;
use xroutrz::render::component::render_site_sections;
use xroutrz::render::template::TemplateEngine;
use xroutrz::theme::Theme;

const THEME_DIR: &str = "themes/default";
const SCHEMA: &str = include_str!("../themes/default/content.rng");

fn valid_site() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8"?>
<site lang="en">
  <title>Test Site</title>
  <description>A test site</description>
  <section name="home" enabled="true">
    <title>Home</title>
    <paragraph>Hello from home.</paragraph>
  </section>
  <section name="about" enabled="true">
    <title>About</title>
    <meta>~/about</meta>
    <paragraph>Hello from about.</paragraph>
  </section>
</site>"#
}

#[test]
fn test_structured_valid_site_parses() {
    let supported = vec!["home".to_string(), "about".to_string()];
    let site = parse_site_xml(valid_site(), SCHEMA, &supported).expect("valid site should parse");
    assert_eq!(site.title, "Test Site");
    assert_eq!(site.sections.len(), 2);
    assert_eq!(site.sections[0].name, "home");
    assert_eq!(site.sections[1].name, "about");
    assert!(site.sections.iter().all(|s| s.enabled));
}

#[test]
fn test_structured_unknown_section_rejected() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<site>
  <title>Test</title>
  <section name="mystery" enabled="true">
    <paragraph>Unknown section.</paragraph>
  </section>
</site>"#;
    let supported = vec!["home".to_string(), "about".to_string()];
    let result = parse_site_xml(xml, SCHEMA, &supported);
    assert!(result.is_err(), "unknown section must be rejected");
    let msg = format!("{}", result.unwrap_err());
    assert!(
        msg.contains("mystery"),
        "error must name the unknown section, got: {}",
        msg
    );
}

#[test]
fn test_structured_empty_title_rejected() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<site>
  <title></title>
  <section name="home"><paragraph>x</paragraph></section>
</site>"#;
    let supported = vec!["home".to_string()];
    assert!(parse_site_xml(xml, SCHEMA, &supported).is_err());
}

#[test]
fn test_structured_section_enabled_false_is_skipped() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<site>
  <title>T</title>
  <section name="home" enabled="true">
    <paragraph>visible</paragraph>
  </section>
  <section name="about" enabled="false">
    <paragraph>hidden</paragraph>
  </section>
</site>"#;
    let supported = vec!["home".to_string(), "about".to_string()];
    let site = parse_site_xml(xml, SCHEMA, &supported).expect("valid site");
    assert!(!site.sections[1].enabled, "about section must be disabled");
}

#[test]
fn test_structured_renders_fields_and_slot() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<site>
  <title>T</title>
  <section name="home" enabled="true">
    <title>Home</title>
    <card-grid>
      <entry slug="about" icon="01">
        <title>About Me</title>
        <paragraph>Body text.</paragraph>
        <cta>→ Learn more...</cta>
      </entry>
    </card-grid>
  </section>
</site>"#;
    let supported = vec!["home".to_string()];
    let site = parse_site_xml(xml, SCHEMA, &supported).expect("valid site");

    let theme_dir = std::path::Path::new(THEME_DIR);
    let theme = Theme::load(theme_dir).expect("theme loads");
    let templates = TemplateEngine::new(&theme.layouts, Some(&theme.components), &theme.meta)
        .expect("templates load");

    let rendered = render_site_sections(&site, &templates, "spa").expect("renders");
    assert_eq!(rendered.len(), 1);
    let body = &rendered[0].body;
    // Field extraction: <title> becomes the `title` variable, <cta> becomes `cta`,
    // <paragraph> renders via its component into `slot`.
    assert!(
        body.contains("About Me"),
        "title field must render, got: {}",
        body
    );
    assert!(
        body.contains("Body text."),
        "paragraph slot must render, got: {}",
        body
    );
    assert!(
        body.contains("→ Learn more..."),
        "cta field must render, got: {}",
        body
    );
    assert!(
        body.contains(r#"class="card"#),
        "card class must be present, got: {}",
        body
    );
    assert!(
        body.contains(r#"data-route="about"#),
        "data-route attr must be present, got: {}",
        body
    );
}

#[test]
fn test_paragraph_inline_components_preserve_mixed_content_order() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<site>
  <title>T</title>
  <section name="home" enabled="true">
    <paragraph>Before <strong>bold <em>inside</em></strong> after &amp; safe <code>let x = 1;</code> and <link href="https://example.com">a link</link>.</paragraph>
  </section>
</site>"#;
    let supported = vec!["home".to_string()];
    let site = parse_site_xml(xml, SCHEMA, &supported).expect("valid site");
    let theme = Theme::load(std::path::Path::new(THEME_DIR)).expect("theme loads");
    let templates = TemplateEngine::new(&theme.layouts, Some(&theme.components), &theme.meta)
        .expect("templates load");
    let rendered = render_site_sections(&site, &templates, "multi").expect("renders");
    let body = &rendered[0].body;

    let before = body.find("Before ").expect("leading text");
    let bold = body.find("<strong>bold ").expect("strong component");
    let inside = body.find("<em>inside</em>").expect("nested em component");
    let after = body.find(" after &amp; safe ").expect("trailing text");
    let code = body.find("<code>let x = 1;</code>").expect("inline code");
    let link = body
        .find("<a href=\"https://example.com\">a link</a>")
        .expect("inline link");
    assert!(before < bold && bold < inside && inside < after && after < code && code < link);
}

#[test]
fn test_structured_element_enabled_false_skipped() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<site>
  <title>T</title>
  <section name="home" enabled="true">
    <paragraph enabled="false">hidden paragraph</paragraph>
    <paragraph>visible paragraph</paragraph>
  </section>
</site>"#;
    let supported = vec!["home".to_string()];
    let site = parse_site_xml(xml, SCHEMA, &supported).expect("valid site");
    let theme_dir = std::path::Path::new(THEME_DIR);
    let theme = Theme::load(theme_dir).expect("theme loads");
    let templates = TemplateEngine::new(&theme.layouts, Some(&theme.components), &theme.meta)
        .expect("templates load");
    let rendered = render_site_sections(&site, &templates, "multi").expect("renders");
    let body = &rendered[0].body;
    assert!(
        !body.contains("hidden paragraph"),
        "disabled paragraph must not render"
    );
    assert!(
        body.contains("visible paragraph"),
        "enabled paragraph must render"
    );
}

#[test]
fn test_raw_html_sanitized_and_nested_elements_preserved() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<site>
  <title>T</title>
  <section name="home" enabled="true">
    <raw-html>Before <code>inline</code> after <script>alert(1)</script></raw-html>
  </section>
</site>"#;
    let supported = vec!["home".to_string()];
    let site = parse_site_xml(xml, SCHEMA, &supported).expect("valid site");
    let theme_dir = std::path::Path::new(THEME_DIR);
    let theme = Theme::load(theme_dir).expect("theme loads");
    let templates = TemplateEngine::new(&theme.layouts, Some(&theme.components), &theme.meta)
        .expect("templates load");
    let rendered = render_site_sections(&site, &templates, "multi").expect("renders");
    let body = &rendered[0].body;
    assert!(
        body.contains("<code>inline</code>"),
        "inline code preserved: {}",
        body
    );
    assert!(!body.contains("<script"), "script stripped: {}", body);
    assert!(
        !body.contains("alert(1)"),
        "script content stripped: {}",
        body
    );
    // The order must be preserved: "Before" then <code> then "after".
    let before_pos = body.find("Before").expect("Before present");
    let code_pos = body.find("<code>inline</code>").expect("code present");
    let after_pos = body.find("after").expect("after present");
    assert!(
        before_pos < code_pos && code_pos < after_pos,
        "mixed content order preserved"
    );
}

#[test]
fn test_theme_load_rejects_missing_toml() {
    let tmp = std::env::temp_dir().join("ssg_theme_notoml");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let result = Theme::load(&tmp);
    let _ = std::fs::remove_dir_all(&tmp);
    assert!(
        result.is_err(),
        "theme without theme.toml must fail to load"
    );
}

#[test]
fn test_theme_load_rejects_traversal_in_schema_ref() {
    let tmp = std::env::temp_dir().join("ssg_theme_traversal");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let toml = r#"name = "evil"
content_schema = "../etc/passwd"
"#;
    std::fs::write(tmp.join("theme.toml"), toml).unwrap();
    let result = Theme::load(&tmp);
    let _ = std::fs::remove_dir_all(&tmp);
    assert!(result.is_err(), "theme.toml with ../ must be rejected");
}
