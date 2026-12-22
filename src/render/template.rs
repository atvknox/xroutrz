use crate::error::{Result, SsgError};
use crate::theme::ThemeMeta;
use minijinja::{AutoEscape, Environment, Value};
use serde::Serialize;
use std::path::Path;

// Template names are virtual paths relative to a registered theme directory.
// Reject absolute paths, parent traversal, Windows drive syntax, backslashes,
// and control characters before consulting the filesystem.
fn safe_template_name(name: &str) -> bool {
    if name.is_empty()
        || name.contains('\\')
        || name.contains(':')
        || name.chars().any(char::is_control)
    {
        return false;
    }

    let path = Path::new(name);
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_)))
}

pub struct TemplateEngine {
    env: Environment<'static>,
    layouts_dir: std::path::PathBuf,
    components_dir: Option<std::path::PathBuf>,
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
        Self::new_with_rss_and_site_root(layouts_dir, components_dir, theme, rss_enabled, "")
    }

    /// Create a template engine with a root path for sites deployed below
    /// the domain root. Themes can use `site_root` directly or the `site_url`
    /// filter for local URLs.
    pub fn new_with_rss_and_site_root(
        layouts_dir: &Path,
        components_dir: Option<&Path>,
        theme: &ThemeMeta,
        rss_enabled: bool,
        site_root: &str,
    ) -> Result<Self> {
        let mut env = Environment::new();
        // Content values are untrusted data. HTML/XML templates autoescape by
        // default; only engine-created SafeString values bypass this behavior.
        env.set_auto_escape_callback(|name| {
            let name = name.to_ascii_lowercase();
            if [".html", ".htm", ".xml", ".html.j2", ".htm.j2", ".xml.j2"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
            {
                AutoEscape::Html
            } else {
                AutoEscape::None
            }
        });
        env.add_global(
            "generator",
            Value::from(format!("Xroutrz {}", env!("CARGO_PKG_VERSION"))),
        );
        env.add_global("theme", Value::from_serialize(theme));
        env.add_global("rss_enabled", Value::from(rss_enabled));
        let normalized_site_root = site_root.trim_end_matches('/').to_string();
        env.add_global("site_root", Value::from(normalized_site_root.clone()));
        let filter_site_root = normalized_site_root.clone();
        env.add_filter("site_url", move |value: String| -> Value {
            let url = apply_site_root(&value, &filter_site_root);
            Value::from_safe_string(escape_html_attribute(&url))
        });

        let layouts = layouts_dir.to_path_buf();
        let components = components_dir.map(|p| p.to_path_buf());
        let loader_layouts = layouts.clone();
        let loader_components = components.clone();

        env.set_loader(move |name| {
            if !safe_template_name(name) {
                return Err(minijinja::Error::new(
                    minijinja::ErrorKind::InvalidOperation,
                    format!("Unsafe template name: '{}'", name),
                ));
            }

            // A namespaced lookup is used for feature templates that must come
            // from components/ rather than accidentally resolving a same-named
            // page layout first.
            let component_only = name.strip_prefix("@component/");
            let lookup_name = component_only.unwrap_or(name);
            let mut bases = Vec::new();
            if component_only.is_some() {
                if let Some(component_dir) = loader_components.as_ref() {
                    bases.push(component_dir);
                }
            } else {
                bases.push(&loader_layouts);
                if let Some(component_dir) = loader_components.as_ref() {
                    bases.push(component_dir);
                }
            }

            for base in bases {
                let path = base.join(lookup_name);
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

        Ok(TemplateEngine {
            env,
            layouts_dir: layouts,
            components_dir: components,
        })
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

    /// Render a theme component if the component file exists.
    ///
    /// Unlike `render`, this lookup is explicitly restricted to `components/`.
    /// A missing optional component returns `Ok(None)`; a present but invalid
    /// template returns an error instead of silently falling back.
    pub fn render_optional_component<S: Serialize>(
        &self,
        component_name: &str,
        context: &S,
    ) -> Result<Option<String>> {
        let relative = Path::new(component_name);
        if relative.as_os_str().is_empty()
            || relative.is_absolute()
            || relative
                .components()
                .any(|part| !matches!(part, std::path::Component::Normal(_)))
        {
            return Err(SsgError::Template(format!(
                "Invalid component template name '{}'",
                component_name
            )));
        }

        let Some(component_dir) = self.components_dir.as_ref() else {
            return Ok(None);
        };
        if !component_dir.join(relative).is_file() {
            return Ok(None);
        }

        let lookup = format!("@component/{}", component_name);
        self.render(&lookup, context).map(Some)
    }

    /// Check whether a template exists without rendering it. Used by the
    /// renderer to decide whether a theme declared a component.
    pub fn has_template(&self, template_name: &str) -> bool {
        let relative = Path::new(template_name);
        if relative.as_os_str().is_empty()
            || relative.is_absolute()
            || relative
                .components()
                .any(|part| !matches!(part, std::path::Component::Normal(_)))
        {
            return false;
        }

        std::iter::once(&self.layouts_dir)
            .chain(self.components_dir.iter())
            .any(|base| {
                let Ok(canonical_base) = base.canonicalize() else {
                    return false;
                };
                let Ok(canonical_path) = base.join(relative).canonicalize() else {
                    return false;
                };
                canonical_path.starts_with(&canonical_base) && canonical_path.is_file()
            })
    }
}

fn apply_site_root(value: &str, site_root: &str) -> String {
    if value.is_empty()
        || value.starts_with('#')
        || value.starts_with('?')
        || value.starts_with("//")
    {
        return value.to_string();
    }

    if has_uri_scheme(value) {
        return if is_allowed_external_url(value) {
            value.to_string()
        } else {
            "#".to_string()
        };
    }

    if site_root.is_empty()
        || value == site_root
        || value.strip_prefix(site_root).is_some_and(|suffix| {
            suffix.starts_with('/') || suffix.starts_with('?') || suffix.starts_with('#')
        })
    {
        return value.to_string();
    }

    if value.starts_with('/') {
        format!("{}{}", site_root, value)
    } else {
        // Browser-relative paths already resolve relative to the current
        // document. Do not silently convert them into root-relative paths.
        value.to_string()
    }
}

fn escape_html_attribute(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

fn has_uri_scheme(value: &str) -> bool {
    let Some((scheme, _)) = value.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    matches!(chars.next(), Some(first) if first.is_ascii_alphabetic())
        && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.'))
}

fn is_allowed_external_url(value: &str) -> bool {
    let Some((scheme, _)) = value.split_once(':') else {
        return false;
    };
    matches!(
        scheme.to_ascii_lowercase().as_str(),
        "http" | "https" | "mailto" | "tel" | "ftp"
    )
}

#[cfg(test)]
mod tests {
    use super::TemplateEngine;
    use crate::theme::Theme;
    use minijinja::Value;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    #[test]
    fn site_url_filter_supports_subdirectory_theme_deployments() {
        let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let theme = Theme::load(&project.join("themes/default")).expect("load default theme");
        let templates = TemplateEngine::new_with_rss_and_site_root(
            &theme.layouts,
            Some(&theme.components),
            &theme.meta,
            false,
            "/preview",
        )
        .expect("create template engine");

        let mut context = BTreeMap::new();
        context.insert("site_title", Value::from("Example"));
        context.insert("site_description", Value::from("Description"));
        context.insert("author", Value::from("Author"));
        context.insert("lang", Value::from("en"));
        context.insert(
            "canonical",
            Value::from_safe_string("https://example.com/preview/blogs/".to_string()),
        );
        context.insert("routing", Value::from("multi"));
        context.insert("nav", Value::from(Vec::<Value>::new()));
        context.insert("manifest", Value::from(Vec::<Value>::new()));

        let html = templates
            .render("blogs.html", &context)
            .expect("render blogs layout");
        assert!(html.contains("href=\"/preview/style.css\""));
        assert!(html.contains("href=\"/preview/\" data-back"));
    }

    #[test]
    fn site_url_filter_prefixes_only_root_relative_paths_and_blocks_unsafe_schemes() {
        assert_eq!(
            super::apply_site_root("/style.css", "/preview"),
            "/preview/style.css"
        );
        assert_eq!(
            super::apply_site_root("images/logo.svg", "/preview"),
            "images/logo.svg"
        );
        assert_eq!(super::apply_site_root("?v=1", "/preview"), "?v=1");
        assert_eq!(super::apply_site_root("/style.css", ""), "/style.css");
        assert_eq!(super::apply_site_root("javascript:alert(1)", ""), "#");
        assert_eq!(
            super::apply_site_root("data:text/html,evil", "/preview"),
            "#"
        );
    }

    #[test]
    fn site_url_filter_returns_attribute_escaped_urls_without_slash_entities() {
        assert_eq!(
            super::escape_html_attribute("/preview/a&b\"<c>"),
            "/preview/a&amp;b&quot;&lt;c&gt;"
        );
        assert_eq!(
            super::apply_site_root("/style.css", "/preview"),
            "/preview/style.css"
        );
    }

    #[test]
    fn site_url_filter_only_preserves_safe_external_schemes() {
        for value in [
            "https://example.com/path",
            "http://example.com/path",
            "mailto:hello@example.com",
            "tel:+15551234567",
            "ftp://example.com/file",
        ] {
            assert!(super::is_allowed_external_url(value), "{value}");
        }
        for value in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,<script>",
            "vbscript:msgbox(1)",
        ] {
            assert!(!super::is_allowed_external_url(value), "{value}");
        }
    }

    #[test]
    fn existing_but_invalid_component_is_not_mistaken_for_a_missing_template() {
        let root =
            std::env::temp_dir().join(format!("xroutrz-invalid-template-{}", std::process::id()));
        let layouts = root.join("layouts");
        let components = root.join("components");
        std::fs::create_dir_all(&layouts).unwrap();
        std::fs::create_dir_all(&components).unwrap();
        std::fs::write(components.join("paragraph.html"), "{% if broken %}").unwrap();
        let meta = crate::theme::ThemeMeta {
            name: "test".into(),
            version: String::new(),
            description: String::new(),
            content_schema: "content.rng".into(),
            content_skeleton: "content.skeleton.xml".into(),
            supported_sections: Vec::new(),
        };
        let templates = TemplateEngine::new(&layouts, Some(&components), &meta).unwrap();
        assert!(templates.has_template("paragraph.html"));
        assert!(templates
            .render("paragraph.html", &BTreeMap::<String, Value>::new())
            .is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn optional_component_lookup_uses_components_not_same_named_layout() {
        let root =
            std::env::temp_dir().join(format!("xroutrz-template-component-{}", std::process::id()));
        let layouts = root.join("layouts");
        let components = root.join("components");
        std::fs::create_dir_all(&layouts).unwrap();
        std::fs::create_dir_all(&components).unwrap();
        std::fs::write(layouts.join("blog-article.html"), "layout version").unwrap();
        std::fs::write(components.join("blog-article.html"), "component version").unwrap();
        let meta = crate::theme::ThemeMeta {
            name: "test".into(),
            version: String::new(),
            description: String::new(),
            content_schema: "content.rng".into(),
            content_skeleton: "content.skeleton.xml".into(),
            supported_sections: Vec::new(),
        };
        let templates = TemplateEngine::new(&layouts, Some(&components), &meta).unwrap();
        let rendered = templates
            .render_optional_component("blog-article.html", &BTreeMap::<String, Value>::new())
            .unwrap()
            .unwrap();
        assert_eq!(rendered, "component version");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn article_component_is_owned_by_the_theme() {
        let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let theme = Theme::load(&project.join("themes/default")).expect("load default theme");
        let templates = TemplateEngine::new(&theme.layouts, Some(&theme.components), &theme.meta)
            .expect("create template engine");
        let mut context = BTreeMap::new();
        context.insert("article_title", Value::from("Theme-owned title"));
        context.insert(
            "article_body",
            Value::from_safe_string("<p>Article body</p>".to_string()),
        );
        context.insert("article_date", Value::from("2026-12-22"));
        context.insert("back_url", Value::from("/blogs/"));

        let html = templates
            .render("blog-article.html", &context)
            .expect("render article component");
        assert!(html.contains("class=\"back-link\""));
        assert!(html.contains("Theme-owned title"));
        assert!(html.contains("<p>Article body</p>"));
    }

    #[test]
    fn default_theme_publishes_generator_canonical_and_rss_metadata() {
        let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let generator = format!("Xroutrz {}", env!("CARGO_PKG_VERSION"));

        for theme_name in ["default"] {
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
