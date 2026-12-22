use crate::error::{Result, SsgError};
use std::fs;
use std::path::{Component, Path, PathBuf};
use walkdir::{DirEntry, WalkDir};

const CONTENT_SCHEMA: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<grammar xmlns="http://relaxng.org/ns/structure/1.0">
  <start>
    <element name="site">
      <optional>
        <attribute name="lang"><text/></attribute>
      </optional>
      <element name="title"><text/></element>
      <optional>
        <element name="description"><text/></element>
      </optional>
      <element name="section">
        <attribute name="name"><value>home</value></attribute>
        <optional>
          <attribute name="enabled"><text/></attribute>
        </optional>
        <element name="title"><text/></element>
      </element>
    </element>
  </start>
</grammar>
"#;

const CONTENT_SKELETON: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<site lang="en">
  <title>Imported website</title>
  <description>Imported static website</description>
  <section name="home">
    <title>Home</title>
  </section>
</site>
"#;

/// Import a static website into an Xroutrz theme directory.
///
/// The root index document becomes the default layout. Every other regular
/// file is copied into assets/ at the same relative path, so existing URLs
/// and references keep their original directory relationships.
pub fn cmd_import(source: &Path, destination: &Path) -> Result<()> {
    let source_root = source.canonicalize().map_err(|e| {
        SsgError::Config(format!(
            "Cannot access source directory '{}': {}",
            source.display(),
            e
        ))
    })?;

    if !source_root.is_dir() {
        return Err(SsgError::Config(format!(
            "Import source is not a directory: {}",
            source_root.display()
        )));
    }

    let destination_abs = if destination.is_absolute() {
        destination.to_path_buf()
    } else {
        std::env::current_dir()?.join(destination)
    };

    let destination_name = destination_abs
        .file_name()
        .ok_or_else(|| SsgError::Config("Theme destination must name a directory".into()))?;

    let destination_parent = destination_abs
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(destination_parent)?;
    let destination_parent = destination_parent.canonicalize()?;
    let destination_root = destination_parent.join(destination_name);

    if destination_root.exists()
        && (!destination_root.is_dir() || fs::read_dir(&destination_root)?.next().is_some())
    {
        return Err(SsgError::Config(format!(
            "Theme destination '{}' already exists and is not empty",
            destination_root.display()
        )));
    }

    let mut files: Vec<(PathBuf, PathBuf)> = Vec::new();
    let walker = WalkDir::new(&source_root)
        .follow_links(false)
        .into_iter()
        .filter_entry(is_ignored_directory);

    let mut skipped_symlinks = 0usize;
    for entry in walker {
        let entry =
            entry.map_err(|e| SsgError::Config(format!("Cannot scan website source: {}", e)))?;

        if entry.depth() == 0 || entry.file_type().is_dir() {
            continue;
        }

        if entry.file_type().is_symlink() {
            skipped_symlinks += 1;
            continue;
        }

        if !entry.file_type().is_file() || crate::asset::should_skip_asset_path(entry.path()) {
            continue;
        }

        let relative = entry
            .path()
            .strip_prefix(&source_root)
            .map_err(|_| {
                SsgError::PathTraversal(format!(
                    "Source path escaped import root: {}",
                    entry.path().display()
                ))
            })?
            .to_path_buf();

        if relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(SsgError::PathTraversal(format!(
                "Unsafe source path: {}",
                relative.display()
            )));
        }

        files.push((relative, entry.path().to_path_buf()));
    }

    files.sort_by(|a, b| a.0.cmp(&b.0));

    let index = files
        .iter()
        .position(|(relative, _)| is_root_index(relative))
        .ok_or_else(|| {
            SsgError::Config(
                "No root index.html or index.htm was found in the source directory".into(),
            )
        })?;

    let (index_relative, index_path) = files.remove(index);
    let index_html = fs::read_to_string(&index_path).map_err(|e| {
        SsgError::Config(format!(
            "Cannot read root page '{}': {}",
            index_path.display(),
            e
        ))
    })?;

    let theme_name = safe_theme_name(destination_name.to_string_lossy().as_ref());
    let staging = destination_parent.join(format!(
        ".{}.xroutrz-import-{}",
        theme_name,
        std::process::id()
    ));

    if staging.exists() {
        return Err(SsgError::Config(format!(
            "Temporary import directory already exists: {}",
            staging.display()
        )));
    }

    fs::create_dir_all(staging.join("layouts"))?;
    fs::create_dir_all(staging.join("assets"))?;

    let import_result = (|| -> Result<(usize, usize, usize)> {
        fs::write(
            staging.join("layouts/default.html"),
            escape_minijinja_openers(&index_html),
        )?;

        // Keep index.htm available at its original URL when it was used as
        // the source entry point. index.html is already emitted by the layout.
        if index_relative
            .file_name()
            .and_then(|name| name.to_str())
            .map(|name| name.eq_ignore_ascii_case("index.htm"))
            .unwrap_or(false)
        {
            fs::copy(&index_path, staging.join("assets/index.htm"))?;
        }

        let mut html_count = 0usize;
        let mut css_count = 0usize;
        let mut js_count = 0usize;

        for (relative, source_path) in &files {
            let target = staging.join("assets").join(relative);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(source_path, &target)?;

            match relative
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str()
            {
                "html" | "htm" => html_count += 1,
                "css" => css_count += 1,
                "js" | "mjs" => js_count += 1,
                _ => {}
            }
        }

        let metadata = format!(
            "name = {:?}\nversion = \"0.1.0\"\ndescription = \"Imported static website\"\n\
             content_schema = \"content.rng\"\ncontent_skeleton = \"content.skeleton.xml\"\n\
             supported_sections = [\"home\"]\n",
            theme_name
        );

        fs::write(staging.join("theme.toml"), metadata)?;
        fs::write(staging.join("content.rng"), CONTENT_SCHEMA)?;
        fs::write(staging.join("content.skeleton.xml"), CONTENT_SKELETON)?;

        Ok((html_count, css_count, js_count))
    })();

    let (html_count, css_count, js_count) = match import_result {
        Ok(counts) => counts,
        Err(error) => {
            let _ = fs::remove_dir_all(&staging);
            return Err(error);
        }
    };

    if destination_root.exists() {
        fs::remove_dir(&destination_root)?;
    }

    if let Err(error) = fs::rename(&staging, &destination_root) {
        let _ = fs::remove_dir_all(&staging);
        return Err(error.into());
    }

    println!(
        "Imported static website into {}",
        destination_root.display()
    );
    println!("  Entry page: layouts/default.html");
    println!("  Additional HTML files: {}", html_count);
    println!("  CSS files: {}", css_count);
    println!("  JavaScript files: {}", js_count);
    println!("  Other assets: preserved under assets/");
    if skipped_symlinks > 0 {
        println!("  Skipped symbolic links: {}", skipped_symlinks);
    }
    println!(
        "Use this theme with: xroutrz init <project> --theme {}",
        theme_name
    );

    Ok(())
}

fn is_root_index(path: &Path) -> bool {
    if path.components().count() != 1 {
        return false;
    }

    path.file_name()
        .and_then(|name| name.to_str())
        .map(|name| {
            name.eq_ignore_ascii_case("index.html") || name.eq_ignore_ascii_case("index.htm")
        })
        .unwrap_or(false)
}

fn is_ignored_directory(entry: &DirEntry) -> bool {
    if !entry.file_type().is_dir() {
        return true;
    }

    !matches!(
        entry.file_name().to_str(),
        Some(".git" | ".hg" | ".svn" | "node_modules" | "target" | ".xroutrz-staging")
    )
}

fn safe_theme_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();

    if cleaned.is_empty() {
        "imported".to_string()
    } else {
        cleaned
    }
}

/// Prevent MiniJinja from interpreting template-looking text in source HTML.
/// Each original opener is emitted as two literal characters via a tiny
/// expression followed by the second character, leaving the source output
/// unchanged while keeping the imported document out of template syntax.
fn escape_minijinja_openers(source: &str) -> String {
    let mut output = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '{' {
            if let Some(next @ ('{' | '%' | '#')) = chars.peek().copied() {
                output.push_str("{{ \"{\" }}");
                output.push(next);
                chars.next();
                continue;
            }
        }

        output.push(ch);
    }

    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::template::TemplateEngine;
    use crate::theme::Theme;
    use std::collections::BTreeMap;

    #[test]
    fn imported_layout_renders_source_template_delimiters_literally() {
        let root = std::env::temp_dir().join(format!("xroutrz-import-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let source = root.join("source");
        let theme_dir = root.join("themes/imported");
        fs::create_dir_all(&source).unwrap();

        let html = r#"<!doctype html><html><body>
{{ value }} {% if enabled %}yes{% endif %} {# source comment #}
</body></html>"#;
        fs::write(source.join("index.html"), html).unwrap();
        fs::write(source.join("about.html"), "<h1>About</h1>").unwrap();
        fs::create_dir_all(source.join("css")).unwrap();
        fs::write(source.join("css/site.css"), "body { color: red; }").unwrap();
        fs::create_dir_all(source.join("js")).unwrap();
        fs::write(source.join("js/site.js"), "window.site = true;").unwrap();

        cmd_import(&source, &theme_dir).unwrap();

        let theme = Theme::load(&theme_dir).unwrap();
        let templates =
            TemplateEngine::new(&theme.layouts, Some(&theme.components), &theme.meta).unwrap();
        let rendered = templates
            .render("default.html", &BTreeMap::<String, String>::new())
            .unwrap();

        assert_eq!(rendered, html);
        assert_eq!(
            fs::read_to_string(theme_dir.join("assets/about.html")).unwrap(),
            "<h1>About</h1>"
        );
        assert_eq!(
            fs::read_to_string(theme_dir.join("assets/css/site.css")).unwrap(),
            "body { color: red; }"
        );
        assert_eq!(
            fs::read_to_string(theme_dir.join("assets/js/site.js")).unwrap(),
            "window.site = true;"
        );

        let skeleton = fs::read_to_string(theme_dir.join("content.skeleton.xml")).unwrap();
        let schema = theme.schema_text().unwrap();
        crate::content::parse_site_xml(&skeleton, &schema, &theme.meta.supported_sections).unwrap();

        let _ = fs::remove_dir_all(&root);
    }
}
