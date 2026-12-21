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
        let mut env = Environment::new();
        env.add_global(
            "generator",
            Value::from(format!("Xroutrz {}", env!("CARGO_PKG_VERSION"))),
        );
        env.add_global("theme", Value::from_serialize(theme));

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
