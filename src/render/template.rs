use crate::error::{Result, SsgError};
use crate::theme::ThemeMeta;
use minijinja::{Environment, Value};
use serde::Serialize;
use std::path::Path;

pub struct TemplateEngine {
    env: Environment<'static>,
}

impl TemplateEngine {
    pub fn new(
        layouts_dir: &Path,
        components_dir: Option<&Path>,
        theme: &ThemeMeta,
    ) -> Result<Self> {
        Self::new_with_rss(layouts_dir, components_dir, theme, false)
    }

    /// Create a template engine and expose whether the site publishes an RSS feed.
    pub fn new_with_rss(
        layouts_dir: &Path,
        components_dir: Option<&Path>,
        theme: &ThemeMeta,
        rss_enabled: bool,
    ) -> Result<Self> {
        let mut env = Environment::new();
        env.add_global(
            "generator",
            Value::from(format!("Xroutrz {}", env!("CARGO_PKG_VERSION"))),
        );
        env.add_global("theme", Value::from_serialize(theme));
        env.add_global("rss_enabled", Value::from(rss_enabled));

        let layouts = layouts_dir.to_path_buf();
        let components = components_dir.map(|p| p.to_path_buf());

        env.set_loader(move |name| {
            for base in std::iter::once(&layouts).chain(components.iter()) {
                let path = base.join(name);
                let canonical_base = match base.canonicalize() {
                    Ok(p) => p,
                    Err(_) => continue,
                };
                let canonical_path = match path.canonicalize() {
                    Ok(p) => p,
                    Err(_) => continue,
                };
                if !canonical_path.starts_with(&canonical_base) {
                    return Err(minijinja::Error::new(
                        minijinja::ErrorKind::InvalidOperation,
                        format!("Template '{}' resolves outside its directory", name),
                    ));
                }
                if canonical_path.is_file() {
                    return match std::fs::read_to_string(&canonical_path) {
                        Ok(source) => Ok(Some(source)),
                        Err(e) => Err(minijinja::Error::new(
                            minijinja::ErrorKind::InvalidOperation,
                            format!("Cannot read template '{}': {}", name, e),
                        )),
                    };
                }
            }
            Ok(None)
        });

        Ok(TemplateEngine { env })
    }

    /// Render a template with any serializable context. Both `HashMap<String, Value>`
    /// and `BTreeMap<String, Value>` work, as do plain serde structs.
    pub fn render<S: Serialize>(&self, template_name: &str, context: &S) -> Result<String> {
        let tmpl = self.env.get_template(template_name).map_err(|e| {
            SsgError::Template(format!("Template '{}' not found: {}", template_name, e))
        })?;

        let ctx = Value::from_serialize(context);
        tmpl.render(ctx)
            .map_err(|e| SsgError::Template(format!("Template render error: {}", e)))
    }

    /// Check whether a template exists without rendering it. Used by the
    /// renderer to decide whether a theme declared a component.
    pub fn has_template(&self, template_name: &str) -> bool {
        self.env.get_template(template_name).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::TemplateEngine;
    use crate::theme::Theme;
    use minijinja::Value;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    #[test]
    fn built_in_layouts_publish_generator_theme_canonical_and_rss_metadata() {
        let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let generator = format!("Xroutrz {}", env!("CARGO_PKG_VERSION"));

        for theme_name in ["default", "introduction"] {
            let theme =
                Theme::load(&project.join("themes").join(theme_name)).expect("load built-in theme");
            let templates = TemplateEngine::new_with_rss(
                &theme.layouts,
                Some(&theme.components),
                &theme.meta,
                true,
            )
            .expect("create template engine");

            let mut context = BTreeMap::new();
            context.insert("page_title", Value::from(""));
            context.insert("site_title", Value::from("Example Site"));
            context.insert("site_description", Value::from("Example description"));
            context.insert("author", Value::from("Example Author"));
            context.insert("lang", Value::from("en"));
            context.insert(
                "canonical",
                Value::from_safe_string("https://example.com/".to_string()),
            );
            context.insert("routing", Value::from("multi"));
            context.insert("nav", Value::from(Vec::<Value>::new()));
            context.insert("manifest", Value::from(Vec::<Value>::new()));
            context.insert(
                "content",
                Value::from_safe_string("<p>Example</p>".to_string()),
            );

            let templates_without_rss =
                TemplateEngine::new(&theme.layouts, Some(&theme.components), &theme.meta)
                    .expect("create template engine without RSS");

            for layout in ["default.html", "blogs.html", "media.html"] {
                let html = templates
                    .render(layout, &context)
                    .unwrap_or_else(|error| panic!("render {theme_name}/{layout}: {error}"));
                let html_without_rss = templates_without_rss
                    .render(layout, &context)
                    .unwrap_or_else(|error| {
                        panic!("render {theme_name}/{layout} without RSS: {error}")
                    });

                assert!(html.contains(&format!(
                    "<meta name=\"generator\" content=\"{generator}\">"
                )));
                assert!(!html_without_rss.contains("application/rss+xml"));
                assert!(html.contains(&format!(
                    "<meta name=\"xroutrz-theme\" content=\"{} {}\">",
                    theme.meta.name, theme.meta.version
                )));
                assert!(html.contains("<link rel=\"canonical\" href=\"https://example.com/\">"));
                assert!(html.contains("<meta property=\"og:site_name\" content=\"Example Site\">"));
                assert!(html.contains("<link rel=\"alternate\" type=\"application/rss+xml\""));
            }
        }
    }
}
