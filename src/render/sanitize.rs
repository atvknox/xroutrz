use crate::error::{Result, SsgError};
use ammonia::Builder;
use std::collections::{HashMap, HashSet};

pub fn sanitize_html(input: &str) -> Result<String> {
    // Per-tag attribute allowlist. The general policy is:
    //   - structural HTML attributes only, never event handlers
    //   - data-label on table cells (inert HTML5 data attribute, used by CSS
    //     for the responsive column headers in the device/AUR tables)
    //   - target on links (ammonia adds rel="noopener noreferrer" via link_rel)
    //   - aria-* and role are handled via generic_attributes below
    //   - no inline style, no script, no iframe, no svg, no form, no embed
    let mut tag_attrs: HashMap<&str, HashSet<&str>> = HashMap::new();

    tag_attrs.insert("a", HashSet::from(["href", "title", "target"]));
    tag_attrs.insert("img", HashSet::from(["src", "alt", "title", "loading"]));
    tag_attrs.insert("code", HashSet::from(["class"]));
    tag_attrs.insert("pre", HashSet::from(["class"]));
    tag_attrs.insert("span", HashSet::from(["class"]));
    tag_attrs.insert("div", HashSet::from(["class"]));
    tag_attrs.insert("p", HashSet::from(["class"]));
    tag_attrs.insert("h1", HashSet::from(["class", "id"]));
    tag_attrs.insert("h2", HashSet::from(["class", "id"]));
    tag_attrs.insert("h3", HashSet::from(["class", "id"]));
    tag_attrs.insert("h4", HashSet::from(["class", "id"]));
    tag_attrs.insert("ul", HashSet::from(["class"]));
    tag_attrs.insert("li", HashSet::from(["class"]));
    tag_attrs.insert(
        "th",
        HashSet::from(["colspan", "rowspan", "scope", "data-label"]),
    );
    tag_attrs.insert("td", HashSet::from(["colspan", "rowspan", "data-label"]));
    tag_attrs.insert("table", HashSet::from(["class"]));
    tag_attrs.insert("thead", HashSet::new());
    tag_attrs.insert("tbody", HashSet::new());
    tag_attrs.insert("tr", HashSet::new());

    let mut builder = Builder::default();

    builder
        .tags(HashSet::from([
            "a",
            "abbr",
            "b",
            "blockquote",
            "br",
            "code",
            "dd",
            "del",
            "div",
            "dl",
            "dt",
            "em",
            "h1",
            "h2",
            "h3",
            "h4",
            "h5",
            "h6",
            "hr",
            "i",
            "img",
            "ins",
            "kbd",
            "li",
            "ol",
            "p",
            "pre",
            "q",
            "s",
            "samp",
            "small",
            "span",
            "strong",
            "sub",
            "sup",
            "table",
            "tbody",
            "td",
            "tfoot",
            "th",
            "thead",
            "tr",
            "u",
            "ul",
            "var",
        ]))
        .tag_attributes(tag_attrs)
        .url_schemes(HashSet::from(["http", "https", "mailto"]))
        .link_rel(Some("noopener noreferrer"))
        .clean_content_tags(HashSet::from(["script", "style"]))
        // class and id on any allowed tag; aria-* and role for accessibility.
        // Note: ammonia's generic_attributes is a flat set, not a prefix match,
        // so aria-* has to be enumerated. The full ARIA attribute set is large;
        // the common ones used by assistive technology and by this site are
        // listed explicitly. Unknown aria-* attributes on content are stripped,
        // which is the safe default.
        .generic_attributes(HashSet::from([
            "class",
            "id",
            "lang",
            "title",
            "role",
            "aria-label",
            "aria-labelledby",
            "aria-describedby",
            "aria-hidden",
            "aria-live",
            "aria-atomic",
            "aria-relevant",
            "aria-controls",
            "aria-expanded",
            "aria-haspopup",
            "aria-current",
            "aria-selected",
            "aria-checked",
            "aria-disabled",
            "aria-pressed",
            "aria-level",
            "aria-valuemin",
            "aria-valuemax",
            "aria-valuenow",
        ]))
        // target is only allowed on <a>, and ammonia will add rel="noopener
        // noreferrer" to every link it processes. The combination
        // target="_blank" rel="noopener noreferrer" is the standard safe
        // pattern for external links.
        .add_tag_attributes("a", &["target"]);

    let cleaned = builder.clean(input).to_string();

    // Defense in depth: verify forbidden constructs are gone.
    let lower = cleaned.to_lowercase();
    for forbidden in [
        "<script",
        "<iframe",
        "<object",
        "<embed",
        "<svg",
        "<form",
        "onclick=",
        "onerror=",
        "onload=",
        "javascript:",
        "data:text/html",
        "expression(",
        "style=",
    ] {
        if lower.contains(forbidden) {
            return Err(SsgError::Security(format!(
                "Sanitization failed: forbidden content '{}' remains",
                forbidden
            )));
        }
    }

    Ok(cleaned)
}
