use crate::error::{Result, SsgError};
use serde::Deserialize;
use std::path::Path;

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

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ContentModel {
    /// Single content/content.xml, validated against the active theme's
    /// content.rng, rendered through the theme's component templates.
    #[default]
    Structured,
    /// Compatibility: one content/*.xml per page with <markdown>/<html>
    /// fragments. Uses the built-in page schema.
    Pages,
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
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RoutingMode {
    Spa,
    #[default]
    Multi,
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
    #[serde(default)]
    pub html_minify: bool,
    #[serde(default = "default_true")]
    pub format_assets: bool,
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
            html_minify: false,
            format_assets: true,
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

pub fn load_config(project_root: &Path) -> Result<SiteConfig> {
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

/// `base_url` is inserted into canonical links and generated metadata, so
/// validate it as a real absolute HTTP(S) URL before it reaches templates or
/// XML output.
fn validate_base_url(url: &str) -> Result<()> {
    if url.is_empty() {
        return Err(SsgError::Config("base_url must not be empty".into()));
    }
    if url.chars().any(|c| {
        c.is_control() || c.is_whitespace() || matches!(c, '\'' | '"' | '<' | '>' | '&' | '\\')
    }) {
        return Err(SsgError::Config(
            "base_url contains whitespace, control characters, or unsafe URL characters".into(),
        ));
    }

    let parsed = url::Url::parse(url).map_err(|e| {
        SsgError::Config(format!(
            "base_url '{}' is not a valid absolute URL: {}",
            url, e
        ))
    })?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(SsgError::Config(
            "base_url must be an absolute http:// or https:// URL with a host".into(),
        ));
    }
    let authority = url
        .split_once("://")
        .map(|(_, remainder)| remainder.split('/').next().unwrap_or_default())
        .unwrap_or_default();
    if authority.contains('@') || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(SsgError::Config(
            "base_url must not contain credentials".into(),
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(SsgError::Config(
            "base_url must not contain a query string or fragment".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::validate_base_url;

    #[test]
    fn accepts_valid_http_and_https_base_urls() {
        assert!(validate_base_url("https://example.com").is_ok());
        assert!(validate_base_url("http://localhost:8080/site/").is_ok());
    }

    #[test]
    fn html_minification_is_disabled_by_default() {
        let features: super::Features = toml::from_str("markdown = true").unwrap();
        assert!(!features.html_minify);
        assert!(!super::Features::default().html_minify);
    }

    #[test]
    fn standalone_css_and_js_assets_are_formatted_by_default() {
        let features: super::Features = toml::from_str("markdown = true").unwrap();
        assert!(features.format_assets);
        assert!(super::Features::default().format_assets);
    }

    #[test]
    fn rejects_invalid_or_unsafe_base_urls() {
        for value in [
            "",
            "javascript:alert(1)",
            "https://",
            "https://user:pass@example.com",
            "https://@example.com",
            "https://example.com/a&b",
            "https://example.com/?q=x",
            "https://example.com/#fragment",
            "https://example.com/with space",
            "https://example.com/\\evil",
        ] {
            assert!(validate_base_url(value).is_err(), "accepted {value:?}");
        }
    }
}
