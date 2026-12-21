use crate::content::PageContent;
use crate::error::{Result, SsgError};
use crate::render::template::TemplateEngine;
use serde_json::json;
use std::fs;
use std::path::Path;

/// Emit sitemap.xml listing every page. Called only when `sitemap = true`.
pub fn generate_sitemap(pages: &[PageContent], base_url: &str, staging: &Path) -> Result<()> {
    let base = base_url.trim_end_matches('/');
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    for page in pages {
        let loc = if page.slug == "index" {
            format!("{}/", base)
        } else {
            format!("{}/{}", base, page.slug)
        };
        xml.push_str("  <url>\n    <loc>");
        xml.push_str(&xml_escape(&loc));
        xml.push_str("</loc>\n  </url>\n");
    }
    xml.push_str("</urlset>\n");
    fs::write(staging.join("sitemap.xml"), xml)?;
    Ok(())
}

/// Emit RSS 2.0 feed. Called only when `rss = true`.
pub fn generate_rss(
    pages: &[PageContent],
    site_title: &str,
    site_description: &str,
    base_url: &str,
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
        if page.slug == "index" {
            continue;
        }
        let link = format!("{}/{}", base, page.slug);
        rss.push_str("    <item>\n");
        rss.push_str(&format!(
            "      <title>{}</title>\n",
            xml_escape(&page.title)
        ));
        rss.push_str(&format!("      <link>{}</link>\n", xml_escape(&link)));
        rss.push_str(&format!("      <guid>{}</guid>\n", xml_escape(&link)));
        if let Some(desc) = &page.description {
            rss.push_str(&format!(
                "      <description>{}</description>\n",
                xml_escape(desc)
            ));
        }
        rss.push_str("    </item>\n");
    }
    rss.push_str("  </channel>\n</rss>\n");
    fs::write(staging.join("rss.xml"), rss)?;
    Ok(())
}

/// Emit a minimal JSON search index. Called only when `search_index = true`.
pub fn generate_search_index(pages: &[PageContent], staging: &Path) -> Result<()> {
    let mut entries = Vec::new();
    for page in pages {
        let url = if page.slug == "index" {
            "/".to_string()
        } else {
            format!("/{}/", page.slug)
        };
        let body_text = match &page.body {
            crate::content::BodyContent::Markdown(s) => strip_md(s),
            crate::content::BodyContent::HtmlFragment(s) => s.clone(),
        };
        entries.push(json!({
            "title": page.title,
            "description": page.description,
            "url": url,
            "tags": page.tags,
            "body": body_text,
        }));
    }
    let serialized = serde_json::to_string(&entries)
        .map_err(|e| SsgError::Config(format!("Search index serialize: {}", e)))?;
    fs::write(staging.join("search-index.json"), serialized)?;
    Ok(())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Extremely small Markdown stripper for the search index body: drops
/// headings, emphasis, links, and code fences. Not a full parser; only
/// used to produce a searchable plain-text blob.
fn strip_md(input: &str) -> String {
    let mut out = String::new();
    for line in input.lines() {
        let l = line.trim_start();
        if l.starts_with('#') {
            out.push_str(l.trim_start_matches('#').trim());
            out.push('\n');
            continue;
        }
        if l.starts_with("```") {
            continue;
        }
        let mut cleaned = line.to_string();
        for marker in ["**", "__", "*", "_", "`"] {
            cleaned = cleaned.replace(marker, "");
        }
        out.push_str(&cleaned);
        out.push('\n');
    }
    out.trim().to_string()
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
) -> Result<serde_json::Value> {
    let mut entries: Vec<serde_json::Value> = Vec::new();
    if !source_dir.is_dir() {
        return Ok(serde_json::Value::Array(entries));
    }

    let out_dir = staging_dir.join(kind);
    fs::create_dir_all(&out_dir)?;

    // Collect files in a deterministic order.
    let mut files: Vec<std::path::PathBuf> = walkdir::WalkDir::new(source_dir)
        .max_depth(1)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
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

            let body_html = match ext.as_str() {
                "html" | "htm" => crate::render::sanitize::sanitize_html(&content)?,
                "md" => {
                    let md = crate::render::markdown::render_markdown(&content)?;
                    crate::render::sanitize::sanitize_html(&md)?
                }
                "txt" => {
                    let body = render_plain_text(&content);
                    crate::render::sanitize::sanitize_html(&body)?
                }
                _ => continue,
            };

            let escaped_title = title
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            let body_html = format!(
                "<article class=\"blog-article prose\"><h1>{}</h1>{}</article>",
                escaped_title, body_html
            );

            let out_file = format!("{}.html", stem);
            let canonical = format!("{}/{}/{}", base_url.trim_end_matches('/'), kind, out_file);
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
                minijinja::Value::from_safe_string(body_html),
            );
            ctx.insert(
                "nav".into(),
                minijinja::Value::from(Vec::<minijinja::Value>::new()),
            );
            let html = templates.render("default.html", &ctx)?;
            fs::write(out_dir.join(&out_file), html)?;

            entries.push(json!({
                "title": title,
                "file": out_file,
                "date": date,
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
            fs::copy(&path, out_dir.join(&source_file))?;

            let title = stem.clone();
            let date = mtime_iso(&path).unwrap_or_default();
            let mut entry = json!({
                "title": title,
                "file": source_file,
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
