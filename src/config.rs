use crate::error::{Result, SsgError};
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Deserialize)]
pub struct SiteConfig {
    pub title: String,
    pub description: String,
    pub base_url: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub features: Features,
    #[serde(default)]
    pub theme: ThemeConfig,
    #[serde(default)]
    pub routing: RoutingMode,
    #[serde(default)]
    pub content: ContentConfig,
}

/// Content-model selection. Independent of `routing` (spa/multi), which is
/// about how rendered pages are laid out on disk and navigated.
#[derive(Debug, Clone, Deserialize)]
pub struct ContentConfig {
    #[serde(default)]
    pub model: ContentModel,
}

impl Default for ContentConfig {
    fn default() -> Self {
        ContentConfig {
            model: ContentModel::Structured,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ContentModel {
    /// Single content/content.xml, validated against the active theme's
    /// content.rng, rendered through the theme's component templates.
    Structured,
    /// Compatibility: one content/*.xml per page with <markdown>/<html>
    /// fragments. Uses the built-in page schema.
    Pages,
}

impl Default for ContentModel {
    fn default() -> Self {
        ContentModel::Structured
    }
}

impl ContentModel {
    pub fn as_str(&self) -> &'static str {
        match self {
            ContentModel::Structured => "structured",
            ContentModel::Pages => "pages",
        }
    }
}

/// How the site is structured on disk and in the browser.
///
/// `Spa` renders every `<page>` into one `index.html`, wrapped in a section
/// with an id of `view-<slug>`, and emits navigation links as hash anchors
/// (`#about`). A theme that ships a hash router will work unchanged.
///
/// `Multi` renders one HTML file per `<page>` (`dist/about/index.html` for
/// `slug="about"`), and emits navigation links as real URLs (`/about/`).
/// No router is needed; each page works without JavaScript.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RoutingMode {
    Spa,
    Multi,
}

impl Default for RoutingMode {
    fn default() -> Self {
        RoutingMode::Multi
    }
}

impl RoutingMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            RoutingMode::Spa => "spa",
            RoutingMode::Multi => "multi",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Features {
    #[serde(default = "default_true")]
    pub markdown: bool,
    #[serde(default = "default_true")]
    pub html_minify: bool,
    #[serde(default)]
    pub rss: bool,
    #[serde(default)]
    pub sitemap: bool,
    #[serde(default)]
    pub search_index: bool,
    #[serde(default)]
    pub syntax_highlight: bool,
    #[serde(default)]
    pub asset_fingerprint: bool,
    #[serde(default = "default_true")]
    pub dev_server: bool,
}

fn default_true() -> bool {
    true
}

impl Default for Features {
    fn default() -> Self {
        Features {
            markdown: true,
            html_minify: true,
            rss: false,
            sitemap: false,
            search_index: false,
            syntax_highlight: false,
            asset_fingerprint: false,
            dev_server: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ThemeConfig {
    pub name: Option<String>,
}

pub fn load_config(project_root: &PathBuf) -> Result<SiteConfig> {
    let new_config = project_root.join("xroutrz.toml");
    let legacy_config = project_root.join("ssg.toml");
    let config_path = if new_config.is_file() {
        new_config
    } else {
        legacy_config
    };
    let content = std::fs::read_to_string(&config_path)
        .map_err(|e| SsgError::Config(format!("Cannot read {}: {}", config_path.display(), e)))?;
    let cfg: SiteConfig =
        toml::from_str(&content).map_err(|e| SsgError::Config(format!("Invalid TOML: {}", e)))?;
    validate_base_url(&cfg.base_url)?;
    Ok(cfg)
}

/// base_url is placed verbatim (via from_safe_string) into the canonical
/// <link> and into sitemap/RSS URLs. It must be a well-formed http(s) URL
/// with no characters that could break out of an HTML attribute or an XML
/// text node.
fn validate_base_url(url: &str) -> Result<()> {
    if url.is_empty() {
        return Err(SsgError::Config("base_url must not be empty".into()));
    }
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(SsgError::Config(format!(
            "base_url '{}' must start with http:// or https://",
            url
        )));
    }
    for bad in ['"', '\'', '<', '>', '&', ' ', '\n', '\r', '\t'] {
        if url.contains(bad) {
            return Err(SsgError::Config(format!(
                "base_url contains forbidden character {:?}",
                bad
            )));
        }
    }
    Ok(())
}
