use crate::content::{Element, Section, SiteContent};
use crate::error::{Result, SsgError};
use crate::render::sanitize::sanitize_html;
use crate::render::template::TemplateEngine;
use minijinja::Value;
use std::collections::BTreeMap;

/// Render one element to HTML using the theme's component template.
///
/// Field vs component rule:
/// - If the element has a component template `<tag>.html`, render it via
///   that template, with children rendered recursively into `slot`.
/// - If the element has NO component template AND has no child elements,
///   it is treated as a field of its parent: its text and attributes are
///   made available to the parent's template as variables named after the
///   tag. It produces no output of its own.
/// - If the element has NO component template AND has child elements, it
///   is an error — the theme declared the element in its schema but did not
///   ship a renderer for it.
///
/// `enabled="false"` skips the element entirely.
fn render_element(el: &Element, templates: &TemplateEngine, routing: &str) -> Result<String> {
    if !el.is_enabled() {
        return Ok(String::new());
    }

    if el.tag == "raw-html" {
        // raw-html may contain nested tags (e.g. <code>), so serialize the
        // element back to an HTML fragment string and sanitize the whole
        // fragment. The text-only path is used when there are no child
        // elements.
        let fragment = if el.children.is_empty() {
            el.text.clone()
        } else {
            crate::content::serialize_element_html(el)
        };
        let cleaned = sanitize_html(&fragment)?;
        if templates.has_template("raw-html.html") {
            let mut ctx: BTreeMap<String, Value> = BTreeMap::new();
            ctx.insert("raw".into(), Value::from_safe_string(cleaned));
            ctx.insert("slot".into(), Value::from_safe_string(String::new()));
            return templates.render("raw-html.html", &ctx);
        }
        return Ok(cleaned);
    }

    let component_name = format!("{}.html", el.tag);
    if !templates.has_template(&component_name) {
        if el.children.is_empty() {
            // Field of the parent — no output.
            return Ok(String::new());
        }
        return Err(SsgError::Template(format!(
            "Element <{}> has child elements but no component template '{}'",
            el.tag, component_name
        )));
    }

    // Render mixed content in document order. Leaf elements without their own
    // component remain fields for the parent (for example <title> inside an
    // <entry>); component children and raw text contribute to the slot.
    let mut field_ctx: BTreeMap<String, Value> = BTreeMap::new();
    let mut slot = String::new();
    for node in &el.nodes {
        match node {
            crate::content::Node::Text(text) => push_escaped_text(&mut slot, text),
            crate::content::Node::Element(child) => {
                if !child.is_enabled() {
                    continue;
                }
                let child_component = format!("{}.html", child.tag);
                if !templates.has_template(&child_component) && child.children.is_empty() {
                    field_ctx.insert(child.tag.clone(), Value::from(child.text.clone()));
                } else {
                    slot.push_str(&render_element(child, templates, routing)?);
                }
            }
        }
    }

    // Build the component context. Attributes go first, then fields, then
    // the standard text/slot/tag.
    let mut ctx: BTreeMap<String, Value> = BTreeMap::new();
    for (k, v) in &el.attrs {
        ctx.insert(k.clone(), Value::from(v.clone()));
    }
    for (k, v) in field_ctx {
        ctx.insert(k, v);
    }
    ctx.insert("text".into(), Value::from(el.text.clone()));
    ctx.insert("slot".into(), Value::from_safe_string(slot));
    ctx.insert("routing".into(), Value::from(routing));
    ctx.insert("tag".into(), Value::from(el.tag.clone()));

    templates.render(&component_name, &ctx).map_err(|e| {
        SsgError::Template(format!(
            "Failed to render element <{}> with component '{}': {}",
            el.tag, component_name, e
        ))
    })
}

fn push_escaped_text(output: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&#39;"),
            _ => output.push(ch),
        }
    }
}

/// Render one section's children into the HTML that the layout receives as
/// `section.body`.
pub fn render_section(
    section: &Section,
    templates: &TemplateEngine,
    routing: &str,
) -> Result<String> {
    let mut field_ctx: BTreeMap<String, Value> = BTreeMap::new();
    let mut slot = String::new();
    for child in &section.children {
        if !child.is_enabled() {
            continue;
        }
        let child_component = format!("{}.html", child.tag);
        if !templates.has_template(&child_component) && child.children.is_empty() {
            field_ctx.insert(child.tag.clone(), Value::from(child.text.clone()));
        } else {
            slot.push_str(&render_element(child, templates, routing)?);
        }
    }

    if templates.has_template("section.html") {
        let mut ctx: BTreeMap<String, Value> = BTreeMap::new();
        ctx.insert("routing".into(), Value::from(routing));
        ctx.insert("slug".into(), Value::from(section.name.clone()));
        ctx.insert(
            "title".into(),
            Value::from(section.title.clone().unwrap_or_default()),
        );
        for (k, v) in field_ctx {
            ctx.insert(k, v);
        }
        ctx.insert("slot".into(), Value::from_safe_string(slot));
        return templates.render("section.html", &ctx);
    }

    Ok(slot)
}

/// Render all enabled sections of a SiteContent into a list of
/// `(slug, title, body_html)` rows for the layout.
pub fn render_site_sections(
    site: &SiteContent,
    templates: &TemplateEngine,
    routing: &str,
) -> Result<Vec<RenderedSection>> {
    let mut out = Vec::new();
    for section in &site.sections {
        if !section.enabled {
            continue;
        }
        let body = render_section(section, templates, routing)?;
        out.push(RenderedSection {
            slug: section.name.clone(),
            title: section
                .title
                .clone()
                .unwrap_or_else(|| section.name.clone()),
            description: section.meta.clone(),
            body,
        });
    }
    Ok(out)
}

#[derive(Debug, Clone)]
pub struct RenderedSection {
    pub slug: String,
    pub title: String,
    pub description: Option<String>,
    pub body: String,
}
