use crate::error::{Result, SsgError};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Theme metadata, loaded from `theme.toml` inside the theme directory.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ThemeMeta {
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub description: String,
    /// File name (relative to the theme dir) of the RELAX NG schema that
    /// validates `content.xml` for this theme.
    #[serde(default = "default_schema")]
    pub content_schema: String,
    /// File name (relative to the theme dir) of the skeleton content.xml.
    #[serde(default = "default_skeleton")]
    pub content_skeleton: String,
    /// Top-level section names the theme knows how to render. Used by the
    /// renderer to reject unknown sections early with a clear message.
    #[serde(default)]
    pub supported_sections: Vec<String>,
}

fn default_schema() -> String {
    "content.rng".to_string()
}
fn default_skeleton() -> String {
    "content.skeleton.xml".to_string()
}

pub struct Theme {
    pub root: PathBuf,
    pub meta: ThemeMeta,
    pub layouts: PathBuf,
    pub components: PathBuf,
    pub assets: PathBuf,
    pub content_schema: PathBuf,
    pub content_skeleton: PathBuf,
}

impl Theme {
    pub fn load(theme_dir: &Path) -> Result<Self> {
        if !theme_dir.exists() {
            return Err(SsgError::Config(format!(
                "Theme directory does not exist: {}",
                theme_dir.display()
            )));
        }

        let canonical = theme_dir
            .canonicalize()
            .map_err(|e| SsgError::Config(format!("Cannot canonicalize theme: {}", e)))?;

        let meta_path = canonical.join("theme.toml");
        let meta_text = std::fs::read_to_string(&meta_path).map_err(|e| {
            SsgError::Config(format!(
                "Cannot read theme metadata {}: {}",
                meta_path.display(),
                e
            ))
        })?;
        let meta: ThemeMeta = toml::from_str(&meta_text)
            .map_err(|e| SsgError::Config(format!("Invalid theme.toml: {}", e)))?;

        // Validate declared files stay inside the theme directory.
        let content_schema = safe_join(&canonical, &meta.content_schema)?;
        let content_skeleton = safe_join(&canonical, &meta.content_skeleton)?;

        Ok(Theme {
            layouts: canonical.join("layouts"),
            components: canonical.join("components"),
            assets: canonical.join("assets"),
            content_schema,
            content_skeleton,
            meta,
            root: canonical,
        })
    }

    /// Read the schema text for this theme.
    pub fn schema_text(&self) -> Result<String> {
        std::fs::read_to_string(&self.content_schema).map_err(|e| {
            SsgError::Config(format!(
                "Cannot read theme schema {}: {}",
                self.content_schema.display(),
                e
            ))
        })
    }
}

/// Join a relative path onto a root and reject any result that escapes the root.
fn safe_join(root: &Path, rel: &str) -> Result<PathBuf> {
    if rel.contains("..") || rel.starts_with('/') {
        return Err(SsgError::PathTraversal(format!(
            "Theme file reference '{}' must be relative and must not contain '..'",
            rel
        )));
    }
    let joined = root.join(rel);
    let canonical_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let canonical_joined = joined
        .canonicalize()
        .map_err(|e| SsgError::Config(format!("Cannot resolve {}: {}", joined.display(), e)))?;
    if !canonical_joined.starts_with(&canonical_root) {
        return Err(SsgError::PathTraversal(format!(
            "Theme file '{}' resolves outside the theme directory",
            rel
        )));
    }
    Ok(canonical_joined)
}
