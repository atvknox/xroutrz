use crate::config::RoutingMode;
use crate::content::PageContent;
use crate::error::{Result, SsgError};
use crate::render::template::TemplateEngine;
use serde_json::json;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

/// Normalized content consumed by sitemap, RSS and search-index generation.
/// `body` is plain text, not rendered HTML or Markdown source.
#[derive(Debug, Clone)]
pub struct FeaturePage {
    pub slug: String,
    pub is_home: bool,
    pub title: String,
    pub description: Option<String>,
    pub canonical: Option<String>,
    pub tags: Vec<String>,
    pub body: String,
}

/// Internal metadata for generated documents that are not part of a page's
/// public FeaturePage API. This keeps existing downstream struct literals and
/// generator function signatures source-compatible.
#[derive(Debug, Default, Clone)]
pub(crate) struct GeneratedFeaturePages {
    pub pages: Vec<FeaturePage>,
    pub standalone_urls: HashSet<String>,
    pub rss_excluded_urls: HashSet<String>,
}

impl GeneratedFeaturePages {
    pub(crate) fn push_standalone(&mut self, page: FeaturePage) {
        if let Some(url) = page.canonical.as_ref().filter(|url| !url.is_empty()) {
            self.standalone_urls.insert(url.clone());
        }
        self.pages.push(page);
    }

    pub(crate) fn push_rss_excluded(&mut self, page: FeaturePage) {
        if let Some(url) = page.canonical.as_ref().filter(|url| !url.is_empty()) {
            self.standalone_urls.insert(url.clone());
            self.rss_excluded_urls.insert(url.clone());
        }
        self.pages.push(page);
    }
}

impl FeaturePage {
    pub fn from_rendered_section(
        slug: &str,
        title: &str,
        description: Option<&str>,
        rendered_html: &str,
    ) -> Self {
        Self {
            slug: slug.to_string(),
            is_home: slug == "home",
            title: title.to_string(),
            description: description.map(str::to_string),
            canonical: None,
            tags: Vec::new(),
            body: strip_html(rendered_html),
        }
    }

    pub fn from_blog_article(
        slug: &str,
        title: &str,
        canonical: &str,
        rendered_html: &str,
    ) -> Self {
        let excerpt: String = strip_html(rendered_html).chars().take(220).collect();
        Self {
            slug: slug.to_string(),
            is_home: false,
            title: title.to_string(),
            description: if excerpt.is_empty() {
                None
            } else {
                Some(excerpt)
            },
            canonical: Some(canonical.to_string()),
            tags: vec!["blog".to_string()],
            body: strip_html(rendered_html),
        }
    }

    pub fn from_standalone_document(
        slug: &str,
        title: &str,
        canonical: &str,
        rendered_html: &str,
    ) -> Self {
        Self {
            slug: slug.to_string(),
            is_home: false,
            title: title.to_string(),
            description: None,
            canonical: Some(canonical.to_string()),
            tags: Vec::new(),
            body: strip_html(rendered_html),
        }
    }

    pub fn from_media_asset(slug: &str, title: &str, canonical: &str, media_type: &str) -> Self {
        Self {
            slug: slug.to_string(),
            is_home: false,
            title: title.to_string(),
            description: Some(media_type.to_string()),
            canonical: Some(canonical.to_string()),
            tags: vec!["media".to_string(), media_type.to_string()],
            body: String::new(),
        }
    }

    pub fn from_page(page: &PageContent, sanitized_html: &str) -> Self {
        Self {
            slug: page.slug.clone(),
            is_home: page.slug == "index",
            title: page.title.clone(),
            description: page.description.clone(),
            canonical: page.canonical.clone(),
            tags: page.tags.clone(),
            body: strip_html(sanitized_html),
        }
    }
}

fn resolve_root_relative(base_url: &str, path: &str) -> String {
    match url::Url::parse(base_url).and_then(|base| base.join(path)) {
        Ok(absolute) => absolute.to_string(),
        Err(_) => format!("{}{}", base_url.trim_end_matches('/'), path),
    }
}

fn page_url(
    base_url: &str,
    slug: &str,
    is_home: bool,
    routing: RoutingMode,
    canonical: Option<&str>,
) -> String {
    if let Some(canonical) = canonical.filter(|value| !value.is_empty()) {
        if canonical.starts_with('/') {
            return resolve_root_relative(base_url, canonical);
        }
        return canonical.to_string();
    }
    let base = base_url.trim_end_matches('/');
    match routing {
        RoutingMode::Spa => {
            if is_home {
                format!("{}/", base)
            } else {
                format!("{}/#{}", base, slug)
            }
        }
        RoutingMode::Multi => {
            if is_home {
                format!("{}/", base)
            } else {
                format!("{}/{}/", base, slug)
            }
        }
    }
}

fn page_path(slug: &str, is_home: bool, routing: RoutingMode) -> String {
    match routing {
        RoutingMode::Spa => {
            if is_home {
                "/".to_string()
            } else {
                format!("/#{}", slug)
            }
        }
        RoutingMode::Multi => {
            if is_home {
                "/".to_string()
            } else {
                format!("/{}/", slug)
            }
        }
    }
}

/// Emit sitemap.xml. An SPA has one crawlable document, while multi-page
/// output has one URL for each generated page. Per-page canonicals win.
pub fn generate_sitemap(
    pages: &[FeaturePage],
    base_url: &str,
    routing: RoutingMode,
    staging: &Path,
) -> Result<()> {
    generate_sitemap_with_standalone_urls(pages, &HashSet::new(), base_url, routing, staging)
}

pub(crate) fn generate_sitemap_with_standalone_urls(
    pages: &[FeaturePage],
    standalone_urls: &HashSet<String>,
    base_url: &str,
    routing: RoutingMode,
    staging: &Path,
) -> Result<()> {
    let base = base_url.trim_end_matches('/');
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    let mut emitted = HashSet::new();
    if routing == RoutingMode::Spa {
        let home_canonical = pages
            .iter()
            .find(|page| page.is_home)
            .and_then(|page| page.canonical.as_deref())
            .filter(|value| !value.is_empty());
        let loc = home_canonical
            .map(|value| {
                if value.starts_with('/') {
                    resolve_root_relative(base_url, value)
                } else {
                    value.to_string()
                }
            })
            .unwrap_or_else(|| format!("{}/", base));
        xml.push_str("  <url>\n    <loc>");
        xml.push_str(&xml_escape(&loc));
        xml.push_str("</loc>\n  </url>\n");
        for page in pages {
            let article_url = page_url(
                base_url,
                &page.slug,
                page.is_home,
                routing,
                page.canonical.as_deref(),
            );
            if standalone_urls.contains(&article_url) && emitted.insert(article_url.clone()) {
                xml.push_str("  <url>\n    <loc>");
                xml.push_str(&xml_escape(&article_url));
                xml.push_str("</loc>\n  </url>\n");
            }
        }
    } else {
        for page in pages {
            let loc = page_url(
                base_url,
                &page.slug,
                page.is_home,
                routing,
                page.canonical.as_deref(),
            );
            if emitted.insert(loc.clone()) {
                xml.push_str("  <url>\n    <loc>");
                xml.push_str(&xml_escape(&loc));
                xml.push_str("</loc>\n  </url>\n");
            }
        }
    }
    xml.push_str("</urlset>\n");
    fs::write(staging.join("sitemap.xml"), xml)?;
    Ok(())
}

/// Emit RSS 2.0. In SPA mode each item links to its section anchor; in
/// multi-page mode it links to the page URL. Empty canonical values are ignored.
pub fn generate_rss(
    pages: &[FeaturePage],
    site_title: &str,
    site_description: &str,
    base_url: &str,
    routing: RoutingMode,
    staging: &Path,
) -> Result<()> {
    generate_rss_with_exclusions(
        pages,
        &HashSet::new(),
        site_title,
        site_description,
        base_url,
        routing,
        staging,
    )
}

pub(crate) fn generate_rss_with_exclusions(
    pages: &[FeaturePage],
    excluded_urls: &HashSet<String>,
    site_title: &str,
    site_description: &str,
    base_url: &str,
    routing: RoutingMode,
    staging: &Path,
) -> Result<()> {
    let base = base_url.trim_end_matches('/');
    let mut rss = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <rss version=\"2.0\">\n  <channel>\n",
    );
    rss.push_str(&format!("    <title>{}</title>\n", xml_escape(site_title)));
    rss.push_str(&format!("    <link>{}/</link>\n", xml_escape(base)));
    rss.push_str(&format!(
        "    <description>{}</description>\n",
        xml_escape(site_description)
    ));

    for page in pages {
        if page.is_home {
            continue;
        }
        let link = page_url(
            base_url,
            &page.slug,
            page.is_home,
            routing,
            page.canonical.as_deref(),
        );
        if excluded_urls.contains(&link) {
            continue;
        }
        rss.push_str("    <item>\n");
        rss.push_str(&format!(
            "      <title>{}</title>\n",
            xml_escape(&page.title)
        ));
        rss.push_str(&format!("      <link>{}</link>\n", xml_escape(&link)));
        rss.push_str(&format!("      <guid>{}</guid>\n", xml_escape(&link)));
        if let Some(desc) = page
            .description
            .as_deref()
            .filter(|value| !value.is_empty())
        {
            rss.push_str(&format!(
                "      <description>{}</description>\n",
                xml_escape(desc)
            ));
        } else if !page.body.is_empty() {
            rss.push_str(&format!(
                "      <description>{}</description>\n",
                xml_escape(&page.body)
            ));
        }
        rss.push_str("    </item>\n");
    }
    rss.push_str("  </channel>\n</rss>\n");
    fs::write(staging.join("rss.xml"), rss)?;
    Ok(())
}

/// Emit a minimal JSON search index using root-relative paths. This legacy
/// entry point is kept for callers that do not provide a deployment prefix.
pub fn generate_search_index(
    pages: &[FeaturePage],
    routing: RoutingMode,
    staging: &Path,
) -> Result<()> {
    generate_search_index_with_base_url(pages, routing, "", staging)
}

/// Emit the search index with the configured base URL path prefix applied to
/// generated section links. Standalone documents retain their canonical URLs.
pub(crate) fn generate_search_index_with_base_url(
    pages: &[FeaturePage],
    routing: RoutingMode,
    base_url: &str,
    staging: &Path,
) -> Result<()> {
    let site_root = url::Url::parse(base_url)
        .map(|url| url.path().trim_end_matches('/').to_string())
        .unwrap_or_default();

    let entries: Vec<_> = pages
        .iter()
        .map(|page| {
            let url = page
                .canonical
                .as_deref()
                .filter(|value| !value.is_empty())
                .map(|value| {
                    if value.starts_with('/') && !base_url.is_empty() {
                        resolve_root_relative(base_url, value)
                    } else {
                        value.to_string()
                    }
                })
                .unwrap_or_else(|| {
                    let path = page_path(&page.slug, page.is_home, routing);
                    if site_root.is_empty() {
                        path
                    } else if path == "/" {
                        format!("{}/", site_root)
                    } else if let Some(fragment) = path.strip_prefix("/#") {
                        format!("{}/#{}", site_root, fragment)
                    } else {
                        format!("{}{}", site_root, path)
                    }
                });
            json!({
                "title": page.title,
                "description": page.description,
                "url": url,
                "tags": page.tags,
                "body": page.body,
            })
        })
        .collect();
    let serialized = serde_json::to_string(&entries)
        .map_err(|e| SsgError::Config(format!("Search index serialize: {}", e)))?;
    fs::write(staging.join("search-index.json"), serialized)?;
    Ok(())
}

fn strip_leading_article_heading(input: &str) -> &str {
    let trimmed = input.trim_start();

    if !trimmed.starts_with('<') {
        return input;
    }

    let Some(open_end) = trimmed.find('>') else {
        return input;
    };

    let tag_name = trimmed[1..open_end]
        .split(|ch: char| ch.is_ascii_whitespace() || ch == '/')
        .next()
        .unwrap_or_default();

    if !tag_name.eq_ignore_ascii_case("h1") {
        return input;
    }

    let body = &trimmed[open_end + 1..];
    let Some(close_start) = body
        .as_bytes()
        .windows(5)
        .position(|window| window.eq_ignore_ascii_case(b"</h1>"))
    else {
        return input;
    };

    &body[close_start + 5..]
}

fn strip_html(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut in_tag = false;
    let mut tag = String::new();
    for ch in input.chars() {
        match ch {
            '<' if !in_tag => {
                in_tag = true;
                tag.clear();
            }
            '>' if in_tag => {
                in_tag = false;
                let name = tag
                    .trim_start_matches('/')
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .trim_end_matches('/');
                if (tag.starts_with('/')
                    && matches!(
                        name,
                        "p" | "div"
                            | "section"
                            | "article"
                            | "li"
                            | "ul"
                            | "ol"
                            | "h1"
                            | "h2"
                            | "h3"
                            | "h4"
                            | "h5"
                            | "h6"
                            | "blockquote"
                            | "pre"
                            | "tr"
                            | "table"
                    ))
                    || matches!(name, "br" | "hr")
                {
                    output.push(' ');
                }
            }
            _ if in_tag => tag.push(ch),
            _ => output.push(ch),
        }
    }
    output
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&#X27;", "'")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn xml_escape(s: &str) -> String {
    let mut escaped = String::with_capacity(s.len());
    for ch in s.chars().filter(|ch| {
        matches!(*ch, '\u{9}' | '\u{A}' | '\u{D}')
            || ('\u{20}'..='\u{D7FF}').contains(ch)
            || ('\u{E000}'..='\u{FFFD}').contains(ch)
            || ('\u{10000}'..='\u{10FFFF}').contains(ch)
    }) {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

// ---------------------------------------------------------------------------
// Blog / media manifests
// ---------------------------------------------------------------------------

/// Build a manifest and render the source files for an extra layout such as
/// blogs or media.
///
/// For `kind == "blogs"`:
/// - `.html` / `.htm` sources are passed through the sanitizer and wrapped
///   in the theme's default layout as a themed HTML page at
///   `staging/blogs/<stem>.html`.
/// - `.md` sources are rendered through pulldown-cmark, sanitized, then
///   wrapped in the default layout.
/// - `.txt` sources are HTML-escaped, wrapped in `<pre>`, sanitized, then
///   wrapped in the default layout.
/// - The raw source is not copied to dist — only the rendered HTML.
/// - The manifest entry's `file` is `<stem>.html` — the rendered name.
///
/// For `kind == "media"`:
/// - image and video files are copied to `staging/media/<file>` as-is.
/// - the manifest entry's `file` is the source filename.
///
/// Each entry carries `title`, `file`, `date`. The title comes from the
/// source: HTML `<title>` or `<h1>`, Markdown `# Heading`, TXT first line,
/// filename stem as fallback. The date comes from an explicit source date
/// (`<time datetime="...">` in HTML, a `date:` line in Markdown or TXT) or
/// the file's modification time as YYYY-MM-DD.
#[allow(clippy::too_many_arguments)]
pub fn build_manifest(
    source_dir: &Path,
    kind: &str,
    staging_dir: &Path,
    site_title: &str,
    site_description: &str,
    author: &str,
    base_url: &str,
    templates: &TemplateEngine,
    markdown_enabled: bool,
    syntax_highlight: bool,
    html_minify: bool,
) -> Result<serde_json::Value> {
    let mut ignored_feature_pages = GeneratedFeaturePages::default();
    build_manifest_with_features(
        source_dir,
        kind,
        staging_dir,
        site_title,
        site_description,
        author,
        base_url,
        templates,
        markdown_enabled,
        syntax_highlight,
        html_minify,
        &mut ignored_feature_pages,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_manifest_with_features(
    source_dir: &Path,
    kind: &str,
    staging_dir: &Path,
    site_title: &str,
    site_description: &str,
    author: &str,
    base_url: &str,
    templates: &TemplateEngine,
    markdown_enabled: bool,
    syntax_highlight: bool,
    html_minify: bool,
    feature_pages: &mut GeneratedFeaturePages,
) -> Result<serde_json::Value> {
    crate::content::validate_route_slug(kind).map_err(|_| {
        SsgError::Config(format!(
            "Invalid generated collection name '{}': use only ASCII letters, digits, '-' or '_'",
            kind
        ))
    })?;

    let mut entries: Vec<serde_json::Value> = Vec::new();
    if !source_dir.is_dir() {
        return Ok(serde_json::Value::Array(entries));
    }

    let out_dir = staging_dir.join(kind);
    fs::create_dir_all(&out_dir)?;

    // Generated blog pages all use `.html`, regardless of source extension.
    // Reject colliding stems instead of letting a later file silently replace
    // an earlier rendered article (including on case-insensitive filesystems).
    let mut generated_blog_files = HashSet::new();
    let mut generated_media_files = HashSet::new();

    // Collect files in a deterministic order.
    let mut files: Vec<std::path::PathBuf> = walkdir::WalkDir::new(source_dir)
        .follow_links(false)
        .max_depth(1)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .collect();
    files.sort();

    for path in files {
        if path.file_name().and_then(|s| s.to_str()) == Some("manifest.json") {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let source_file = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();

        if kind == "blogs" {
            let text_ext = matches!(ext.as_str(), "html" | "htm" | "md" | "txt");
            if !text_ext {
                continue;
            }
            let content = fs::read_to_string(&path).map_err(|e| {
                SsgError::Config(format!("Cannot read blog source {}: {}", path.display(), e))
            })?;
            let title = extract_title(&content, &ext).unwrap_or_else(|| stem.clone());
            let date = extract_date(&content, &ext)
                .or_else(|| mtime_iso(&path))
                .unwrap_or_default();

            if matches!(ext.as_str(), "md") && !markdown_enabled {
                return Err(SsgError::FeatureDisabled(format!(
                    "markdown is disabled but blog source '{}' is a Markdown file",
                    path.display()
                )));
            }

            let body_html = match ext.as_str() {
                "html" | "htm" => crate::render::sanitize::sanitize_html(&content)?,
                "md" => {
                    let md = crate::render::markdown::render_markdown_with_highlighting(
                        &content,
                        syntax_highlight,
                    )?;
                    crate::render::sanitize::sanitize_html(&md)?
                }
                "txt" => {
                    let body = render_plain_text(&content);
                    crate::render::sanitize::sanitize_html(&body)?
                }
                _ => continue,
            };

            let out_file = format!("{}.html", stem);
            if !generated_blog_files.insert(out_file.to_lowercase()) {
                return Err(SsgError::Config(format!(
                    "Multiple blog sources generate '{}.html'; keep only one source file for each article name",
                    stem
                )));
            }
            let canonical = public_file_url(base_url, &[kind, &out_file])?;
            let url_path = public_file_path(base_url, &[kind, &out_file])?;
            let plain_body = strip_html(strip_leading_article_heading(&body_html));
            let excerpt: String = plain_body.chars().take(220).collect();

            // Article markup is a theme concern. Older themes without the
            // optional component receive a small semantic fallback with no
            // default-theme classes or JavaScript conventions.
            let mut article_ctx: std::collections::HashMap<String, minijinja::Value> =
                std::collections::HashMap::new();
            article_ctx.insert(
                "article_title".into(),
                minijinja::Value::from(title.clone()),
            );
            article_ctx.insert(
                "article_body".into(),
                minijinja::Value::from_safe_string(body_html.clone()),
            );
            article_ctx.insert("article_date".into(), minijinja::Value::from(date.clone()));
            article_ctx.insert(
                "article_file".into(),
                minijinja::Value::from(out_file.clone()),
            );
            article_ctx.insert(
                "article_url".into(),
                minijinja::Value::from(canonical.clone()),
            );
            let site_root = url::Url::parse(base_url)
                .map(|url| url.path().trim_end_matches('/').to_string())
                .unwrap_or_default();
            article_ctx.insert(
                "back_url".into(),
                minijinja::Value::from(format!("{}/blogs/", site_root)),
            );

            let article_html = if let Some(rendered) =
                templates.render_optional_component("blog-article.html", &article_ctx)?
            {
                rendered
            } else {
                // Backwards-compatible fallback for themes predating the
                // optional blog-article component. Keep it semantic and
                // deliberately free of theme-specific classes or behavior.
                let escaped_title = title
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;")
                    .replace('\"', "&quot;")
                    .replace('\'', "&#39;");
                format!(
                    "<nav aria-label=\"Article navigation\"><a href=\"{}\">Back to blog index</a></nav><article><h1>{}</h1>{}</article>",
                    format!("{}/blogs/", site_root)
                        .replace('&', "&amp;")
                        .replace('\"', "&quot;"),
                    escaped_title,
                    body_html
                )
            };

            feature_pages.push_standalone(FeaturePage::from_blog_article(
                &format!("{}/{}", kind, out_file),
                &title,
                &canonical,
                &body_html,
            ));
            let mut ctx: std::collections::HashMap<String, minijinja::Value> =
                std::collections::HashMap::new();
            ctx.insert("page_title".into(), minijinja::Value::from(title.clone()));
            ctx.insert(
                "site_title".into(),
                minijinja::Value::from(site_title.to_string()),
            );
            ctx.insert(
                "site_description".into(),
                minijinja::Value::from(site_description.to_string()),
            );
            ctx.insert("author".into(), minijinja::Value::from(author.to_string()));
            ctx.insert(
                "canonical".into(),
                minijinja::Value::from_safe_string(canonical),
            );
            ctx.insert("routing".into(), minijinja::Value::from("multi"));
            ctx.insert(
                "content".into(),
                minijinja::Value::from_safe_string(article_html),
            );
            ctx.insert(
                "nav".into(),
                minijinja::Value::from(Vec::<minijinja::Value>::new()),
            );
            let html = templates.render("default.html", &ctx)?;
            let final_html = if html_minify {
                crate::minify_html(&html)?
            } else {
                crate::render::format::format_html(&html)
            };
            fs::write(out_dir.join(&out_file), final_html)?;

            entries.push(json!({
                "title": title,
                "file": out_file,
                "url_path": url_path,
                "date": date,
                "excerpt": excerpt,
                "kind": kind,
            }));
        } else if kind == "media" {
            let media_ext = matches!(
                ext.as_str(),
                "jpg" | "jpeg" | "png" | "gif" | "webp" | "mp4" | "webm" | "mov" | "svg"
            );
            if !media_ext {
                continue;
            }
            if !generated_media_files.insert(source_file.to_lowercase()) {
                return Err(SsgError::Config(format!(
                    "Multiple media sources collide at '{}'; use unique filenames that differ beyond letter case",
                    source_file
                )));
            }
            let media_output = out_dir.join(&source_file);
            if fs::symlink_metadata(&media_output).is_ok() {
                return Err(SsgError::Config(format!(
                    "Media output '{}' already exists; refusing to overwrite generated content",
                    media_output.display()
                )));
            }
            fs::copy(&path, media_output)?;

            let title = stem.clone();
            let date = mtime_iso(&path).unwrap_or_default();
            let media_type = if matches!(ext.as_str(), "mp4" | "webm" | "mov") {
                "video"
            } else {
                "image"
            };
            let media_url = public_file_url(base_url, &[kind, &source_file])?;
            let media_url_path = public_file_path(base_url, &[kind, &source_file])?;
            feature_pages.push_rss_excluded(FeaturePage::from_media_asset(
                &format!("{}/{}", kind, source_file),
                &title,
                &media_url,
                media_type,
            ));
            let mut entry = json!({
                "title": title,
                "file": source_file,
                "url_path": media_url_path,
                "date": date,
                "kind": kind,
            });
            if matches!(ext.as_str(), "mp4" | "webm" | "mov") {
                entry["type"] = json!("video");
            }
            entries.push(entry);
        }
    }

    entries.sort_by(|a, b| {
        let da = a.get("date").and_then(|v| v.as_str()).unwrap_or("");
        let db = b.get("date").and_then(|v| v.as_str()).unwrap_or("");
        db.cmp(da)
    });

    Ok(serde_json::Value::Array(entries))
}

fn public_file_url(base_url: &str, segments: &[&str]) -> Result<String> {
    let mut url = url::Url::parse(base_url)
        .map_err(|error| SsgError::Config(format!("Invalid base_url: {}", error)))?;
    {
        let mut path = url.path_segments_mut().map_err(|_| {
            SsgError::Config("base_url cannot be used as a hierarchical URL".into())
        })?;
        path.pop_if_empty();
        for segment in segments {
            path.push(segment);
        }
    }
    Ok(url.to_string())
}

/// Return the percent-encoded path corresponding to a generated public file
/// URL. Templates use this root-relative form with `site_url`, so it works in
/// local previews and under a configured base URL path prefix.
fn public_file_path(base_url: &str, segments: &[&str]) -> Result<String> {
    let url = public_file_url(base_url, segments)?;
    url::Url::parse(&url)
        .map(|parsed| parsed.path().to_string())
        .map_err(|error| SsgError::Config(format!("Invalid generated file URL: {}", error)))
}

fn extract_title(content: &str, ext: &str) -> Option<String> {
    match ext {
        "html" | "htm" => {
            for tag in ["title", "h1"] {
                let open = format!("<{}>", tag);
                let close = format!("</{}>", tag);
                if let Some(start) = content.find(&open) {
                    let after = &content[start + open.len()..];
                    if let Some(end) = after.find(&close) {
                        let title = after[..end].trim();
                        if !title.is_empty() {
                            return Some(title.to_string());
                        }
                    }
                }
            }
            None
        }
        "md" => content.lines().find_map(|l| {
            l.trim_start()
                .strip_prefix("# ")
                .map(|s| s.trim().to_string())
        }),
        "txt" => content
            .lines()
            .find(|l| !l.trim().is_empty())
            .map(|l| l.trim().to_string()),
        _ => None,
    }
}

fn extract_date(content: &str, ext: &str) -> Option<String> {
    match ext {
        "html" | "htm" => {
            // <time datetime="YYYY-MM-DD">
            let needle_dt = "datetime=\"";
            if let Some(start) = content.find(needle_dt) {
                let after = &content[start + needle_dt.len()..];
                if let Some(end) = after.find('"') {
                    let d = after[..end].trim();
                    if is_iso_date(d) {
                        return Some(d.to_string());
                    }
                }
            }
            // <meta name="date" content="YYYY-MM-DD">
            let needle_meta = "name=\"date\"";
            if let Some(start) = content.find(needle_meta) {
                let after = &content[start..];
                let needle_content = "content=\"";
                if let Some(cstart) = after.find(needle_content) {
                    let after2 = &after[cstart + needle_content.len()..];
                    if let Some(end) = after2.find('"') {
                        let d = after2[..end].trim();
                        if is_iso_date(d) {
                            return Some(d.to_string());
                        }
                    }
                }
            }
            None
        }
        "md" | "txt" => {
            for line in content.lines().take(5) {
                let l = line.trim();
                if let Some(rest) = l.strip_prefix("date:") {
                    let d = rest.trim();
                    if is_iso_date(d) {
                        return Some(d.to_string());
                    }
                }
            }
            None
        }
        _ => None,
    }
}

fn is_iso_date(s: &str) -> bool {
    s.len() == 10
        && s.as_bytes()[4] == b'-'
        && s.as_bytes()[7] == b'-'
        && s.bytes()
            .enumerate()
            .all(|(i, b)| matches!(i, 4 | 7) || b.is_ascii_digit())
}

fn mtime_iso(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    let dur = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    let dt = time::OffsetDateTime::from_unix_timestamp(dur.as_secs() as i64).ok()?;
    Some(format!(
        "{:04}-{:02}-{:02}",
        dt.year(),
        u8::from(dt.month()),
        dt.day()
    ))
}
// Render plain-text blog content as paragraphs.
// The first non-empty line is treated as the article title.
fn render_plain_text(content: &str) -> String {
    let mut skipped_title = false;
    let mut paragraphs: Vec<String> = Vec::new();
    let mut current: Vec<String> = Vec::new();

    for line in content.lines() {
        if !skipped_title && !line.trim().is_empty() {
            skipped_title = true;
            continue;
        }

        if line.trim().is_empty() {
            if !current.is_empty() {
                paragraphs.push(current.join("<br>\n"));
                current.clear();
            }
            continue;
        }

        let escaped = line
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&#39;");

        current.push(escaped);
    }

    if !current.is_empty() {
        paragraphs.push(current.join("<br>\n"));
    }

    paragraphs
        .into_iter()
        .map(|paragraph| format!("<p>{}</p>", paragraph))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::{
        build_manifest, build_manifest_with_features, generate_rss, generate_rss_with_exclusions,
        generate_search_index, generate_search_index_with_base_url, generate_sitemap,
        generate_sitemap_with_standalone_urls, FeaturePage, GeneratedFeaturePages,
    };
    use crate::config::RoutingMode;
    use std::collections::HashSet;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir() -> PathBuf {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "xroutrz-feature-tests-{}-{}",
            std::process::id(),
            id
        ));
        fs::create_dir_all(&path).expect("create temp dir");
        path
    }

    fn sample_pages() -> Vec<FeaturePage> {
        vec![
            FeaturePage::from_rendered_section("home", "Home", None, "<p>Welcome</p>"),
            FeaturePage::from_rendered_section(
                "about",
                "About Me",
                Some("A short profile"),
                "<p>Hello <strong>world</strong>.</p>",
            ),
        ]
    }

    #[test]
    fn blog_articles_use_the_optional_theme_component_and_feed_search_metadata() {
        let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let theme =
            crate::theme::Theme::load(&project.join("themes/default")).expect("load default theme");
        let templates = crate::render::template::TemplateEngine::new(
            &theme.layouts,
            Some(&theme.components),
            &theme.meta,
        )
        .expect("create templates");
        let dir = temp_dir();
        let source = dir.join("source");
        let staging = dir.join("staging");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&staging).unwrap();
        fs::write(
            source.join("first.md"),
            "# First post\n\nA searchable **article** body.",
        )
        .unwrap();

        let mut pages = GeneratedFeaturePages::default();
        let manifest = build_manifest_with_features(
            &source,
            "blogs",
            &staging,
            "Example",
            "Description",
            "Author",
            "https://example.com/preview",
            &templates,
            true,
            false,
            false,
            &mut pages,
        )
        .expect("build blog manifest");
        let article =
            fs::read_to_string(staging.join("blogs/first.html")).expect("read generated article");

        assert!(article.contains("class=\"back-link\""));
        assert!(article.contains("href=\"/preview/blogs/\""));
        assert!(article.contains("First post"));
        assert_eq!(manifest[0]["excerpt"], "A searchable article body.");
        assert_eq!(manifest[0]["url_path"], "/preview/blogs/first.html");
        assert_eq!(pages.pages.len(), 1);
        assert!(pages
            .standalone_urls
            .contains("https://example.com/preview/blogs/first.html"));
        assert_eq!(
            pages.pages[0].canonical.as_deref(),
            Some("https://example.com/preview/blogs/first.html")
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn themes_without_article_components_get_semantic_compatibility_markup() {
        let dir = temp_dir();
        let layouts = dir.join("layouts");
        let source = dir.join("source");
        let staging = dir.join("staging");
        fs::create_dir_all(&layouts).unwrap();
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&staging).unwrap();
        fs::write(
            layouts.join("default.html"),
            "<main>{{ content | safe }}</main>",
        )
        .unwrap();
        fs::write(source.join("legacy.txt"), "Legacy title\n\nLegacy body").unwrap();

        let meta = crate::theme::ThemeMeta {
            name: "legacy".into(),
            version: String::new(),
            description: String::new(),
            content_schema: "content.rng".into(),
            content_skeleton: "content.skeleton.xml".into(),
            supported_sections: Vec::new(),
        };
        let templates = crate::render::template::TemplateEngine::new(&layouts, None, &meta)
            .expect("create legacy theme templates");
        let mut pages = GeneratedFeaturePages::default();
        build_manifest_with_features(
            &source,
            "blogs",
            &staging,
            "Example",
            "Description",
            "Author",
            "https://example.com",
            &templates,
            true,
            false,
            false,
            &mut pages,
        )
        .expect("build legacy blog manifest");

        let article =
            fs::read_to_string(staging.join("blogs/legacy.html")).expect("read fallback article");
        assert!(article.contains("Back to blog index"));
        assert!(article.contains("<article>"));
        assert!(article.contains("<h1>Legacy title</h1>"));
        assert!(!article.contains("blog-article prose"));
        assert_eq!(pages.pages.len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_invalid_collection_names_before_creating_output_paths() {
        let dir = temp_dir();
        let source = dir.join("source");
        let staging = dir.join("staging");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&staging).unwrap();
        let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let theme = crate::theme::Theme::load(&project.join("themes/default")).unwrap();
        let templates = crate::render::template::TemplateEngine::new(
            &theme.layouts,
            Some(&theme.components),
            &theme.meta,
        )
        .unwrap();
        let result = build_manifest(
            &source,
            "../outside",
            &staging,
            "Example",
            "Description",
            "Author",
            "https://example.com",
            &templates,
            true,
            false,
            false,
        );
        assert!(result.is_err());
        assert!(!dir.join("outside").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_blog_sources_that_would_overwrite_the_same_generated_article() {
        let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let theme = crate::theme::Theme::load(&project.join("themes/default")).unwrap();
        let templates = crate::render::template::TemplateEngine::new(
            &theme.layouts,
            Some(&theme.components),
            &theme.meta,
        )
        .unwrap();
        let dir = temp_dir();
        let source = dir.join("source");
        let staging = dir.join("staging");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&staging).unwrap();
        fs::write(source.join("same.md"), "# Markdown version").unwrap();
        fs::write(source.join("same.html"), "<h1>HTML version</h1>").unwrap();

        let mut pages = GeneratedFeaturePages::default();
        let result = build_manifest_with_features(
            &source,
            "blogs",
            &staging,
            "Example",
            "Description",
            "Author",
            "https://example.com",
            &templates,
            true,
            false,
            false,
            &mut pages,
        );
        assert!(result.is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_media_sources_that_collide_on_case_insensitive_filesystems() {
        let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let theme = crate::theme::Theme::load(&project.join("themes/default")).unwrap();
        let templates = crate::render::template::TemplateEngine::new(
            &theme.layouts,
            Some(&theme.components),
            &theme.meta,
        )
        .unwrap();
        let dir = temp_dir();
        let source = dir.join("source");
        let staging = dir.join("staging");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&staging).unwrap();
        fs::write(source.join("photo.png"), b"one").unwrap();
        // Case-insensitive filesystems cannot represent both paths. Skip the
        // collision test there; the implementation still compares names
        // case-insensitively for cross-platform output consistency.
        if std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(source.join("PHOTO.PNG"))
            .is_err()
        {
            fs::remove_dir_all(dir).unwrap();
            return;
        }
        fs::write(source.join("PHOTO.PNG"), b"two").unwrap();

        let mut pages = GeneratedFeaturePages::default();
        let result = build_manifest_with_features(
            &source,
            "media",
            &staging,
            "Example",
            "Description",
            "Author",
            "https://example.com",
            &templates,
            true,
            false,
            false,
            &mut pages,
        );
        assert!(result.is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn public_build_manifest_signature_remains_compatible() {
        let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let theme =
            crate::theme::Theme::load(&project.join("themes/default")).expect("load default theme");
        let templates = crate::render::template::TemplateEngine::new(
            &theme.layouts,
            Some(&theme.components),
            &theme.meta,
        )
        .expect("create templates");
        let dir = temp_dir();
        let source = dir.join("source");
        let staging = dir.join("staging");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&staging).unwrap();
        fs::write(source.join("legacy.txt"), "Legacy title\n\nBody").unwrap();

        let manifest = build_manifest(
            &source,
            "blogs",
            &staging,
            "Example",
            "Description",
            "Author",
            "https://example.com",
            &templates,
            true,
            false,
            false,
        )
        .expect("build manifest using the public API");

        assert_eq!(manifest[0]["file"], "legacy.html");
        assert!(staging.join("blogs/legacy.html").is_file());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn media_assets_are_in_sitemap_and_search_but_not_rss() {
        let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let theme =
            crate::theme::Theme::load(&project.join("themes/default")).expect("load default theme");
        let templates = crate::render::template::TemplateEngine::new(
            &theme.layouts,
            Some(&theme.components),
            &theme.meta,
        )
        .expect("create templates");
        let dir = temp_dir();
        let source = dir.join("source");
        let staging = dir.join("staging");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&staging).unwrap();
        fs::write(source.join("sample image.png"), b"not a real image").unwrap();

        let mut pages = GeneratedFeaturePages::default();
        let manifest = build_manifest_with_features(
            &source,
            "media",
            &staging,
            "Example",
            "Description",
            "Author",
            "https://example.com/preview",
            &templates,
            true,
            false,
            false,
            &mut pages,
        )
        .expect("build media manifest");

        assert_eq!(manifest[0]["url_path"], "/preview/media/sample%20image.png");
        assert_eq!(pages.pages.len(), 1);
        let media_url = "https://example.com/preview/media/sample%20image.png";
        assert!(pages.standalone_urls.contains(media_url));
        assert!(pages.rss_excluded_urls.contains(media_url));
        assert_eq!(pages.pages[0].canonical.as_deref(), Some(media_url));

        generate_sitemap_with_standalone_urls(
            &pages.pages,
            &pages.standalone_urls,
            "https://example.com/preview",
            RoutingMode::Spa,
            &dir,
        )
        .expect("generate sitemap");
        generate_rss_with_exclusions(
            &pages.pages,
            &pages.rss_excluded_urls,
            "Example",
            "Description",
            "https://example.com/preview",
            RoutingMode::Spa,
            &dir,
        )
        .expect("generate RSS");
        generate_search_index_with_base_url(
            &pages.pages,
            RoutingMode::Spa,
            "https://example.com/preview",
            &dir,
        )
        .expect("generate search index");

        let sitemap = fs::read_to_string(dir.join("sitemap.xml")).unwrap();
        let rss = fs::read_to_string(dir.join("rss.xml")).unwrap();
        let search: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.join("search-index.json")).unwrap())
                .unwrap();
        assert!(sitemap.contains("https://example.com/preview/media/sample%20image.png"));
        assert!(!rss.contains("sample%20image.png"));
        assert!(search.as_array().unwrap().iter().any(|entry| {
            entry["title"] == "sample image"
                && entry["url"] == "https://example.com/preview/media/sample%20image.png"
        }));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn multi_sitemap_uses_real_trailing_slash_routes() {
        let dir = temp_dir();
        generate_sitemap(
            &sample_pages(),
            "https://example.com",
            RoutingMode::Multi,
            &dir,
        )
        .expect("generate sitemap");
        let xml = fs::read_to_string(dir.join("sitemap.xml")).expect("read sitemap");
        assert!(xml.contains("https://example.com/"));
        assert!(xml.contains("https://example.com/about/"));
        assert!(!xml.contains("https://example.com/about</loc>"));
        fs::remove_dir_all(dir).expect("remove temp dir");
    }

    #[test]
    fn spa_sitemap_is_single_document_and_feed_links_to_sections() {
        let dir = temp_dir();
        let pages = sample_pages();
        generate_sitemap(&pages, "https://example.com", RoutingMode::Spa, &dir)
            .expect("generate sitemap");
        generate_rss(
            &pages,
            "Site",
            "Description",
            "https://example.com",
            RoutingMode::Spa,
            &dir,
        )
        .expect("generate rss");
        let sitemap = fs::read_to_string(dir.join("sitemap.xml")).expect("read sitemap");
        let rss = fs::read_to_string(dir.join("rss.xml")).expect("read rss");
        assert_eq!(sitemap.matches("<url>").count(), 1);
        assert!(rss.contains("https://example.com/#about"));
        assert!(rss.contains("A short profile"));
        fs::remove_dir_all(dir).expect("remove temp dir");
    }

    #[test]
    fn root_relative_canonical_uses_origin_when_base_url_has_path() {
        let dir = temp_dir();
        let mut pages = sample_pages();
        pages[1].canonical = Some("/profile/".into());
        generate_sitemap(
            &pages,
            "https://example.com/site/",
            RoutingMode::Multi,
            &dir,
        )
        .expect("generate sitemap");
        let sitemap = fs::read_to_string(dir.join("sitemap.xml")).expect("read sitemap");
        assert!(sitemap.contains("https://example.com/profile/"));
        assert!(!sitemap.contains("/site/profile/"));
        fs::remove_dir_all(dir).expect("remove temp dir");
    }

    #[test]
    fn page_search_text_comes_from_rendered_html() {
        let page = crate::content::PageContent {
            slug: "about".into(),
            title: "About".into(),
            description: None,
            canonical: None,
            layout: None,
            body: crate::content::BodyContent::HtmlFragment(
                "<script>should not be indexed</script>".into(),
            ),
            tags: Vec::new(),
        };
        let feature = FeaturePage::from_page(&page, "<p>Visible &amp; searchable</p>");
        assert_eq!(feature.body, "Visible & searchable");
    }

    #[test]
    fn xml_escape_removes_xml_10_forbidden_control_characters() {
        assert_eq!(super::xml_escape("a\u{1}b & c"), "ab &amp; c");
    }

    #[test]
    fn standalone_blog_articles_are_included_in_spa_sitemap_rss_and_search() {
        let dir = temp_dir();
        let mut pages = sample_pages();
        let article = FeaturePage::from_blog_article(
            "blogs/first-post.html",
            "First post",
            "https://example.com/blogs/first-post.html",
            "A searchable article body",
        );
        let mut standalone_urls = HashSet::new();
        standalone_urls.insert("https://example.com/blogs/first-post.html".to_string());
        pages.push(article);

        generate_sitemap_with_standalone_urls(
            &pages,
            &standalone_urls,
            "https://example.com",
            RoutingMode::Spa,
            &dir,
        )
        .expect("generate sitemap");
        generate_rss(
            &pages,
            "Site",
            "Description",
            "https://example.com",
            RoutingMode::Spa,
            &dir,
        )
        .expect("generate rss");
        generate_search_index(&pages, RoutingMode::Spa, &dir).expect("generate search index");

        let sitemap = fs::read_to_string(dir.join("sitemap.xml")).expect("read sitemap");
        let rss = fs::read_to_string(dir.join("rss.xml")).expect("read rss");
        let index: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(dir.join("search-index.json")).expect("read search index"),
        )
        .expect("valid search index");

        assert!(sitemap.contains("https://example.com/blogs/first-post.html"));
        assert!(rss.contains("https://example.com/blogs/first-post.html"));
        assert!(index.as_array().unwrap().iter().any(|entry| {
            entry["title"] == "First post"
                && entry["url"] == "https://example.com/blogs/first-post.html"
                && entry["body"]
                    .as_str()
                    .unwrap_or("")
                    .contains("searchable article body")
        }));
        fs::remove_dir_all(dir).expect("remove temp dir");
    }

    #[test]
    fn search_index_section_links_include_base_url_path_prefix() {
        let dir = temp_dir();
        generate_search_index_with_base_url(
            &sample_pages(),
            RoutingMode::Spa,
            "https://example.com/preview",
            &dir,
        )
        .expect("generate prefixed search index");
        let data: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(dir.join("search-index.json")).expect("read search index"),
        )
        .expect("valid JSON");
        let entries = data.as_array().expect("array index");
        assert_eq!(entries[0]["url"], "/preview/");
        assert_eq!(entries[1]["url"], "/preview/#about");
        fs::remove_dir_all(dir).expect("remove temp dir");
    }

    #[test]
    fn search_index_contains_plain_text_and_spa_anchors() {
        let dir = temp_dir();
        generate_search_index(&sample_pages(), RoutingMode::Spa, &dir)
            .expect("generate search index");
        let data: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(dir.join("search-index.json")).expect("read search index"),
        )
        .expect("valid JSON");
        let entries = data.as_array().expect("array index");
        assert_eq!(entries[1]["url"], "/#about");
        assert_eq!(entries[1]["body"], "Hello world.");
        fs::remove_dir_all(dir).expect("remove temp dir");
    }
}
