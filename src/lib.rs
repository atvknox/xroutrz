use include_dir::{include_dir, Dir};
pub mod asset;
mod asset_fingerprint;
pub mod cli;
pub mod config;
pub mod content;
pub mod error;
pub mod features;
pub mod import;
pub mod publish;
pub mod render;
pub mod theme;
pub mod validate;

use clap::Parser;
use cli::{Cli, Commands};
use config::{load_config, ContentModel, RoutingMode, SiteConfig};
use content::{parse_xml_page, BodyContent};
use error::{Result, SsgError};
use publish::Publisher;
use render::{sanitize::sanitize_html, template::TemplateEngine};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use theme::Theme;

/// Entry point invoked by the binary. Returns the process exit code.
pub fn run() -> i32 {
    let cli = Cli::parse();

    let result = match cli.command {
        Commands::Init { path, theme } => cmd_init(&path, &theme),
        Commands::Import { source, theme } => import::cmd_import(&source, &theme),
        Commands::Build { project } => cmd_build(&project),
        Commands::Validate { project } => cmd_validate(&project),
        Commands::Serve { project, port } => cmd_serve(&project, port),
        Commands::Clean { project } => cmd_clean(&project),
        Commands::Verify { project } => cmd_verify(&project),
    };

    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("Error: {}", e);
            1
        }
    }
}

// ---------------------------------------------------------------------------
// init
// ---------------------------------------------------------------------------

pub fn cmd_init(path: &Path, theme_name: &str) -> Result<()> {
    let themes_src = locate_themes_dir()?;
    let theme_src = resolve_theme_dir(path, theme_name)?;
    if !theme_src.is_dir() {
        let available = list_themes(&themes_src).unwrap_or_else(|_| "(none)".to_string());
        return Err(SsgError::Config(format!(
            "Theme '{}' not found. Available themes: {}",
            theme_name, available
        )));
    }

    let theme = Theme::load(&theme_src)?;

    if path.exists()
        && path
            .read_dir()
            .map(|mut d| d.next().is_some())
            .unwrap_or(false)
    {
        return Err(SsgError::Config(format!(
            "Destination '{}' already exists and is not empty",
            path.display()
        )));
    }
    fs::create_dir_all(path)?;
    fs::create_dir_all(path.join("content"))?;
    fs::create_dir_all(path.join("content/blogs"))?;
    fs::create_dir_all(path.join("content/media"))?;
    fs::create_dir_all(path.join("static"))?;
    fs::create_dir_all(path.join("schemas"))?;

    // Built-in per-page schema, used by the compatibility model.
    let pages_schema = include_str!("../schemas/pages.rng");
    fs::write(path.join("schemas/pages.rng"), pages_schema)?;

    // Generate content/content.xml from the theme's skeleton.
    let skeleton = fs::read_to_string(&theme.content_skeleton).map_err(|e| {
        SsgError::Config(format!(
            "Cannot read theme skeleton {}: {}",
            theme.content_skeleton.display(),
            e
        ))
    })?;
    fs::write(path.join("content/content.xml"), skeleton)?;

    let config = format!(
        r#"title = "{title}"
description = "{desc}"
base_url = "https://example.com"
author = "Your Name"

routing = "multi"

[content]
model = "structured"

[features]
markdown = true
html_minify = false
rss = false
sitemap = false
search_index = false
syntax_highlight = false
asset_fingerprint = false
dev_server = true

[theme]
name = "{name}"
"#,
        title = "Your Site Title",
        desc = "A short description of your site",
        name = theme_name,
    );
    fs::write(path.join("xroutrz.toml"), config)?;

    println!(
        "Initialized project at {} with theme '{}'.",
        path.display(),
        theme_name
    );
    println!("Edit content/content.xml to fill in your site, then run:");
    println!("    xroutrz build");
    Ok(())
}

/// Find the repository's `themes/` directory. Checks, in order:
///   1. `<exe_dir>/themes/`
///   2. `<exe_dir>/../themes/`
///   3. `<cwd>/themes/` (run from the Xroutrz source tree)
fn resolve_theme_dir(project: &std::path::Path, theme_name: &str) -> Result<std::path::PathBuf> {
    let name = std::path::Path::new(theme_name);

    if !matches!(
        name.components().next(),
        Some(std::path::Component::Normal(_))
    ) || name.components().count() != 1
    {
        return Err(SsgError::Config(format!(
            "Invalid theme name: {}",
            theme_name
        )));
    }

    // Prefer a theme explicitly supplied by the website project.
    let local = project.join("themes").join(name);
    if local.is_dir() {
        return Ok(local);
    }

    // Otherwise use the shared Xroutrz themes directory.
    let shared = locate_themes_dir()?;
    let shared_theme = shared.join(name);

    if shared_theme.is_dir() {
        return Ok(shared_theme);
    }

    Err(SsgError::Config(format!(
        "Theme '{}' was not found. Checked '{}' and '{}'.",
        theme_name,
        local.display(),
        shared_theme.display()
    )))
}

static EMBEDDED_THEMES: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/themes");

fn locate_themes_dir() -> Result<PathBuf> {
    match locate_external_themes_dir() {
        Ok(path) => Ok(path),
        Err(_) => embedded_themes_dir(),
    }
}

fn embedded_themes_dir() -> Result<PathBuf> {
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);

    let root = cache
        .join("xroutrz")
        .join(env!("CARGO_PKG_VERSION"))
        .join("themes");

    if !root.join("default").join("theme.toml").is_file() {
        fs::create_dir_all(&root)?;
        EMBEDDED_THEMES
            .extract(&root)
            .map_err(|e| SsgError::Config(format!("Cannot extract embedded themes: {}", e)))?;
    }

    Ok(root)
}

fn locate_external_themes_dir() -> Result<PathBuf> {
    // 1. Walk up from the executable location. This catches:
    //    - <install>/xroutrz + <install>/themes/
    //    - <repo>/target/release/xroutrz + <repo>/themes/  (dev build)
    //    - <repo>/target/debug/xroutrz + <repo>/themes/
    if let Ok(exe) = std::env::current_exe() {
        let mut cur: Option<PathBuf> = exe.parent().map(|p| p.to_path_buf());
        for _ in 0..8 {
            match cur {
                Some(d) => {
                    let candidate = d.join("themes");
                    if candidate.is_dir() {
                        return Ok(candidate);
                    }
                    cur = d.parent().map(|p| p.to_path_buf());
                }
                None => break,
            }
        }
    }
    // 2. Current working directory's themes/.
    if let Ok(cwd) = std::env::current_dir() {
        let t = cwd.join("themes");
        if t.is_dir() {
            return Ok(t);
        }
    }
    // 3. Optional override: XROUTRZ_THEMES_DIR (or legacy SSG_THEMES_DIR) environment variable. Useful when
    //    the binary is installed somewhere the walk-up does not reach.
    if let Ok(var) =
        std::env::var("XROUTRZ_THEMES_DIR").or_else(|_| std::env::var("SSG_THEMES_DIR"))
    {
        let p = PathBuf::from(var);
        if p.is_dir() {
            return Ok(p);
        }
    }
    Err(SsgError::Config(
        "Cannot locate a themes/ directory. Tried walking up from the binary, \
         the current directory, and $XROUTRZ_THEMES_DIR (or legacy SSG_THEMES_DIR). \
         Place themes/ next to the binary, run from the Xroutrz source tree, \
         or set the environment variable."
            .into(),
    ))
}

fn list_themes(dir: &Path) -> Result<String> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.path().is_dir() {
            if let Some(name) = entry.file_name().to_str() {
                names.push(name.to_string());
            }
        }
    }
    names.sort();
    Ok(names.join(", "))
}

// ---------------------------------------------------------------------------
// build
// ---------------------------------------------------------------------------

fn copy_static_tree(src: &Path, dst: &Path, format_assets: bool) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let source = entry.path();
        if asset::should_skip_asset_path(&source)
            || (file_type.is_dir()
                && source
                    .file_name()
                    .map(asset::should_skip_asset_directory)
                    .unwrap_or(false))
        {
            continue;
        }
        let target = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_static_tree(&source, &target, format_assets)?;
        } else if file_type.is_file() {
            if fs::symlink_metadata(&target).is_ok() {
                return Err(SsgError::Config(format!(
                    "Static file {} conflicts with an existing generated file",
                    target.display()
                )));
            }
            if format_assets && render::format::is_format_asset(&source) {
                let source_data = fs::read(&source)?;
                if let Some(formatted) = render::format::format_asset_bytes(&source, &source_data) {
                    fs::write(&target, formatted)?;
                } else {
                    fs::copy(&source, &target)?;
                }
            } else {
                fs::copy(&source, &target)?;
            }
        }
    }
    Ok(())
}

pub fn cmd_build(project: &Path) -> Result<()> {
    cmd_build_inner(project)
}

fn cmd_build_inner(project: &Path) -> Result<()> {
    let config = load_config(project)?;

    // Ensure the standard content and static source directories exist.
    fs::create_dir_all(project.join("content/blogs"))?;
    fs::create_dir_all(project.join("content/media"))?;
    fs::create_dir_all(project.join("static"))?;

    let theme_name = config.theme.name.as_deref().unwrap_or("default");
    let theme_path = resolve_theme_dir(project, theme_name)?;
    let theme = Theme::load(&theme_path)?;

    let publisher = Publisher::new(project)?;
    let staging = publisher.staging_path().to_path_buf();

    let site_root = site_root_from_base_url(&config.base_url);
    let templates = TemplateEngine::new_with_rss_and_site_root(
        &theme.layouts,
        Some(&theme.components),
        &theme.meta,
        config.features.rss,
        &site_root,
    )?;

    // Extra layouts and standalone blog documents are rendered before the
    // page/section feature indexes so those documents can be included in RSS,
    // sitemap and search-index output in both routing modes.
    let mut extra_feature_pages = features::GeneratedFeaturePages::default();
    render_extra_layouts(
        project,
        &theme,
        &config,
        &templates,
        &staging,
        &mut extra_feature_pages,
    )?;

    match config.content.model {
        ContentModel::Structured => {
            build_structured(
                project,
                &config,
                &theme,
                &templates,
                &staging,
                &mut extra_feature_pages,
            )?;
        }
        ContentModel::Pages => {
            build_pages(
                project,
                &config,
                &theme,
                &templates,
                &staging,
                &mut extra_feature_pages,
            )?;
        }
    }

    // Copy theme assets, recursing into subdirectories. The relative path
    // under the assets/ directory is preserved under dist/. So
    // `themes/default/content/blogs/manifest.json` becomes
    // `dist/blogs/manifest.json` — which is what the /blogs/ index page
    // expects and what the feed-panel links resolve to.
    let asset_pipeline = asset::AssetPipeline::new(false, config.features.format_assets);
    if theme.assets.exists() {
        // Collect files in a deterministic order so build output is diffable.
        let mut asset_files: Vec<std::path::PathBuf> = walkdir::WalkDir::new(&theme.assets)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| {
                !asset::should_skip_asset_path(entry.path())
                    && !(entry.file_type().is_dir()
                        && asset::should_skip_asset_directory(entry.file_name()))
            })
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_file())
            .map(|e| e.into_path())
            .collect();
        asset_files.sort();

        for path in &asset_files {
            // The collection renderer owns its generated manifest. Other
            // resources under assets/blogs/ or assets/media/ (including
            // article images) are still copied as normal theme assets.
            let rel = match path.strip_prefix(&theme.assets) {
                Ok(r) => r.to_path_buf(),
                Err(_) => continue,
            };
            let first_component = rel.components().next().and_then(|c| c.as_os_str().to_str());
            let second_component = rel.components().nth(1).and_then(|c| c.as_os_str().to_str());
            // The collection renderer owns only its generated manifest. Other
            // theme resources under assets/blogs/ or assets/media/ (for
            // example article images) remain ordinary publishable assets.
            let generated_manifest = first_component
                .filter(|name| matches!(*name, "blogs" | "media"))
                .map(|name| {
                    second_component == Some("manifest.json")
                        && rel.components().count() == 2
                        && theme.layouts.join(format!("{}.html", name)).is_file()
                })
                .unwrap_or(false);
            if generated_manifest {
                continue;
            }
            if asset::should_skip_asset_path(path) {
                continue;
            }

            let dest = staging.join(&rel);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            asset_pipeline.process_asset_to(path, &theme.assets, &dest)?;
            println!("Copied asset: {}", rel.display());
        }
    }

    let static_dir = project.join("static");
    if static_dir.is_dir() {
        copy_static_tree(&static_dir, &staging, config.features.format_assets)?;
        println!("Copied static files from static/");
    }

    // Fingerprint the completed output before generating its integrity
    // manifest, so the manifest covers the final published bytes.
    if config.features.asset_fingerprint {
        asset_fingerprint::fingerprint_output_tree(&staging, &config.base_url)?;
    }

    write_integrity_manifest(&staging)?;
    publisher.publish()?;

    // Warn about references to files that do not exist in dist/. This is a
    // warning, not an error; the build succeeds either way.
    warn_missing_assets(
        &project.join("dist"),
        &site_root_from_base_url(&config.base_url),
    )?;

    Ok(())
}

/// Write a SHA-256 inventory for every regular file in the completed staging
/// tree. The manifest intentionally excludes itself; it is an integrity
/// inventory, not a signed authenticity statement.
fn write_integrity_manifest(root: &Path) -> Result<()> {
    use serde_json::{Map, Value};
    use sha2::{Digest, Sha256};

    let mut files = Map::new();
    let mut paths: Vec<PathBuf> = walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .map(|entry| {
            entry.map_err(|error| {
                SsgError::Config(format!("Cannot inventory build output: {}", error))
            })
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| entry.into_path())
        .collect();
    paths.sort();

    for path in paths {
        let relative = path.strip_prefix(root).map_err(|_| {
            SsgError::PathTraversal("Integrity inventory path escaped staging".into())
        })?;
        if relative == Path::new("integrity.json") {
            continue;
        }
        let bytes = fs::read(&path)?;
        let digest = hex::encode(Sha256::digest(&bytes));
        let key = relative.to_string_lossy().replace('\\', "/");
        files.insert(
            key,
            serde_json::json!({
                "sha256": digest,
                "size": bytes.len()
            }),
        );
    }

    let manifest = Value::Object(files);
    fs::write(
        root.join("integrity.json"),
        serde_json::to_vec_pretty(&manifest).map_err(|error| {
            SsgError::Config(format!("Cannot serialize integrity manifest: {}", error))
        })?,
    )?;
    Ok(())
}

/// Verify the published files against `dist/integrity.json`.
pub fn cmd_verify(project: &Path) -> Result<()> {
    use sha2::{Digest, Sha256};
    use std::path::Component;

    let root = project.join("dist");
    if !fs::symlink_metadata(&root)?.file_type().is_dir() {
        return Err(SsgError::Config("dist/ must be a real directory".into()));
    }
    let manifest_path = root.join("integrity.json");
    if !fs::symlink_metadata(&manifest_path)?.file_type().is_file() {
        return Err(SsgError::Config(
            "dist/integrity.json must be a regular file".into(),
        ));
    }
    let manifest: serde_json::Map<String, serde_json::Value> =
        serde_json::from_slice(&fs::read(&manifest_path).map_err(|error| {
            SsgError::Config(format!(
                "Cannot read {}: {}",
                manifest_path.display(),
                error
            ))
        })?)
        .map_err(|error| SsgError::Config(format!("Invalid integrity manifest: {}", error)))?;

    let mut failures = Vec::new();
    let mut expected_paths = std::collections::HashSet::new();
    for (relative, metadata) in &manifest {
        expected_paths.insert(relative.replace('\\', "/"));
        let rel = Path::new(relative);
        if rel.as_os_str().is_empty()
            || rel
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(SsgError::PathTraversal(format!(
                "Unsafe path in integrity manifest: {}",
                relative
            )));
        }
        let path = root.join(rel);
        match fs::symlink_metadata(&path) {
            Ok(value) if value.file_type().is_file() => {}
            _ => {
                failures.push(format!("missing or non-regular: {}", relative));
                continue;
            }
        }
        let expected = metadata.get("sha256").and_then(|value| value.as_str());
        let Some(expected) = expected.filter(|value| {
            value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
        }) else {
            failures.push(format!("invalid SHA-256 entry: {}", relative));
            continue;
        };
        let Some(expected_size) = metadata.get("size").and_then(|value| value.as_u64()) else {
            failures.push(format!("invalid size entry: {}", relative));
            continue;
        };
        let bytes = fs::read(&path)?;
        let actual = hex::encode(Sha256::digest(&bytes));
        if actual != expected {
            failures.push(format!("hash mismatch: {}", relative));
            continue;
        }
        if expected_size != bytes.len() as u64 {
            failures.push(format!("size mismatch: {}", relative));
        }
    }

    for entry in walkdir::WalkDir::new(&root).follow_links(false) {
        let entry = entry.map_err(|error| {
            SsgError::Config(format!("Cannot scan published output: {}", error))
        })?;
        if entry.depth() == 0 {
            continue;
        }
        if entry.file_type().is_symlink() {
            failures.push(format!("symbolic link: {}", entry.path().display()));
            continue;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let relative = entry
            .path()
            .strip_prefix(&root)
            .map_err(|_| SsgError::PathTraversal("Published path escaped dist/".into()))?
            .to_string_lossy()
            .replace('\\', "/");
        if relative != "integrity.json" && !expected_paths.contains(&relative) {
            failures.push(format!("unlisted file: {}", relative));
        }
    }

    if failures.is_empty() {
        println!("Integrity verification passed ({} files).", manifest.len());
        Ok(())
    } else {
        for failure in &failures {
            eprintln!("  {}", failure);
        }
        Err(SsgError::Config(format!(
            "Integrity verification failed for {} of {} files",
            failures.len(),
            manifest.len()
        )))
    }
}

/// Extra theme layouts become generated routes (for example `/blogs/` and
/// `/media/`). Content pages/sections must not claim the same route, or the
/// later layout render would silently replace the content output.
fn validate_extra_layout_route_collisions<'a>(
    content_slugs: impl IntoIterator<Item = &'a str>,
    theme: &Theme,
) -> Result<()> {
    let mut reserved = HashSet::new();
    if theme.layouts.is_dir() {
        for entry in fs::read_dir(&theme.layouts)? {
            let path = entry?.path();
            if path.extension().and_then(|value| value.to_str()) != Some("html") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|value| value.to_str()) else {
                continue;
            };
            if stem == "default" {
                continue;
            }
            content::validate_route_slug(stem).map_err(|_| {
                SsgError::Config(format!(
                    "Theme layout '{}' has an invalid route name; use only ASCII letters, digits, '-' or '_'",
                    path.display()
                ))
            })?;
            if !reserved.insert(stem.to_ascii_lowercase()) {
                return Err(SsgError::Config(format!(
                    "Theme contains multiple layouts that resolve to the same route as '{}'",
                    stem
                )));
            }
        }
    }

    for slug in content_slugs {
        if reserved.contains(&slug.to_ascii_lowercase()) {
            return Err(SsgError::SchemaValidation(format!(
                "Content route '{}' conflicts with a generated theme layout route",
                slug
            )));
        }
    }
    Ok(())
}

fn build_structured(
    project: &Path,
    config: &SiteConfig,
    theme: &Theme,
    templates: &TemplateEngine,
    staging: &Path,
    extra_feature_pages: &mut features::GeneratedFeaturePages,
) -> Result<()> {
    let site_root = site_root_from_base_url(&config.base_url);
    let content_path = project.join("content").join("content.xml");
    let xml = fs::read_to_string(&content_path)
        .map_err(|e| SsgError::Config(format!("Cannot read {}: {}", content_path.display(), e)))?;
    let schema = theme.schema_text()?;

    let site = content::parse_site_xml(&xml, &schema, &theme.meta.supported_sections)?;
    validate_extra_layout_route_collisions(
        site.sections.iter().map(|section| section.name.as_str()),
        theme,
    )?;

    let routing = match &config.routing {
        RoutingMode::Multi => "multi",
        RoutingMode::Spa => "spa",
    };
    let rendered = render::component::render_site_sections(&site, templates, routing)?;
    if rendered.is_empty() {
        return Err(SsgError::Config(
            "content.xml produced no enabled sections".into(),
        ));
    }

    let extra_sections = if matches!(&config.routing, RoutingMode::Spa) {
        render_extra_layout_sections(
            project,
            theme,
            config,
            templates,
            staging,
            extra_feature_pages,
        )?
    } else {
        Vec::new()
    };

    match config.routing {
        RoutingMode::Multi => {
            for section in &rendered {
                let mut ctx: BTreeMap<String, minijinja::Value> = BTreeMap::new();
                ctx.insert(
                    "page_title".into(),
                    minijinja::Value::from(if section.slug == "home" {
                        String::new()
                    } else {
                        section.title.clone()
                    }),
                );
                ctx.insert(
                    "site_title".into(),
                    minijinja::Value::from(site.title.clone()),
                );
                ctx.insert(
                    "site_description".into(),
                    minijinja::Value::from(site.description.clone().unwrap_or_default()),
                );
                ctx.insert(
                    "author".into(),
                    minijinja::Value::from(config.author.clone()),
                );
                ctx.insert(
                    "lang".into(),
                    minijinja::Value::from(site.lang.clone().unwrap_or_else(|| "en".into())),
                );
                ctx.insert(
                    "canonical".into(),
                    minijinja::Value::from_safe_string(if section.slug == "home" {
                        format!("{}/", config.base_url.trim_end_matches('/'))
                    } else {
                        format!(
                            "{}/{}/",
                            config.base_url.trim_end_matches('/'),
                            section.slug
                        )
                    }),
                );
                ctx.insert("routing".into(), minijinja::Value::from("multi"));
                ctx.insert(
                    "content".into(),
                    minijinja::Value::from_safe_string(section.body.clone()),
                );
                ctx.insert(
                    "nav".into(),
                    minijinja::Value::from(make_nav(
                        &rendered,
                        &section.slug,
                        RoutingMode::Multi,
                        &site_root,
                    )),
                );

                let html = templates.render("default.html", &ctx)?;
                let final_html = if config.features.html_minify {
                    minify_html(&html)?
                } else {
                    render::format::format_html(&html)
                };
                let output_path = if section.slug == "home" {
                    staging.join("index.html")
                } else {
                    staging.join(&section.slug).join("index.html")
                };
                if let Some(parent) = output_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(&output_path, final_html)?;
            }
        }
        RoutingMode::Spa => {
            let mut ctx: BTreeMap<String, minijinja::Value> = BTreeMap::new();
            ctx.insert("page_title".into(), minijinja::Value::from(String::new()));
            ctx.insert(
                "site_title".into(),
                minijinja::Value::from(site.title.clone()),
            );
            ctx.insert(
                "site_description".into(),
                minijinja::Value::from(site.description.clone().unwrap_or_default()),
            );
            ctx.insert(
                "author".into(),
                minijinja::Value::from(config.author.clone()),
            );
            ctx.insert(
                "lang".into(),
                minijinja::Value::from(site.lang.clone().unwrap_or_else(|| "en".into())),
            );
            ctx.insert(
                "canonical".into(),
                minijinja::Value::from_safe_string(format!(
                    "{}/",
                    config.base_url.trim_end_matches('/')
                )),
            );
            ctx.insert("routing".into(), minijinja::Value::from("spa"));

            let mut sections: Vec<minijinja::Value> = rendered
                .iter()
                .map(|s| {
                    let mut m: BTreeMap<String, minijinja::Value> = BTreeMap::new();
                    m.insert("slug".into(), minijinja::Value::from(s.slug.clone()));
                    m.insert("title".into(), minijinja::Value::from(s.title.clone()));
                    m.insert(
                        "body".into(),
                        minijinja::Value::from_safe_string(s.body.clone()),
                    );
                    m.insert("active".into(), minijinja::Value::from(s.slug == "home"));
                    minijinja::Value::from_serialize(&m)
                })
                .collect();

            for (slug, body) in &extra_sections {
                let mut m: BTreeMap<String, minijinja::Value> = BTreeMap::new();
                m.insert("slug".into(), minijinja::Value::from(slug.clone()));
                m.insert("title".into(), minijinja::Value::from(slug.clone()));
                m.insert(
                    "body".into(),
                    minijinja::Value::from_safe_string(body.clone()),
                );
                m.insert("active".into(), minijinja::Value::from(false));
                sections.push(minijinja::Value::from_serialize(&m));
            }

            ctx.insert("sections".into(), minijinja::Value::from(sections));

            // Blogs and media are reached through the homepage feed panels
            // (which link to #blogs / #media in SPA mode), not the topbar.
            // The topbar nav contains only the content.xml sections.
            let nav = make_nav(&rendered, "home", RoutingMode::Spa, &site_root);
            ctx.insert("nav".into(), minijinja::Value::from(nav));

            let html = templates.render("default.html", &ctx)?;
            let final_html = if config.features.html_minify {
                minify_html(&html)?
            } else {
                render::format::format_html(&html)
            };
            fs::write(staging.join("index.html"), final_html)?;
        }
    }

    if config.features.sitemap || config.features.rss || config.features.search_index {
        let mut feature_pages: Vec<features::FeaturePage> = rendered
            .iter()
            .map(|section| {
                features::FeaturePage::from_rendered_section(
                    &section.slug,
                    &section.title,
                    section.description.as_deref(),
                    &section.body,
                )
            })
            .collect();
        for (slug, body) in &extra_sections {
            feature_pages.push(features::FeaturePage::from_rendered_section(
                slug, slug, None, body,
            ));
        }
        feature_pages.extend(extra_feature_pages.pages.iter().cloned());
        if config.features.sitemap {
            features::generate_sitemap_with_standalone_urls(
                &feature_pages,
                &extra_feature_pages.standalone_urls,
                &config.base_url,
                config.routing,
                staging,
            )?;
            println!("Generated sitemap.xml");
        }
        if config.features.rss {
            features::generate_rss_with_exclusions(
                &feature_pages,
                &extra_feature_pages.rss_excluded_urls,
                &site.title,
                site.description.as_deref().unwrap_or(""),
                &config.base_url,
                config.routing,
                staging,
            )?;
            println!("Generated rss.xml");
        }
        if config.features.search_index {
            features::generate_search_index_with_base_url(
                &feature_pages,
                config.routing,
                &config.base_url,
                staging,
            )?;
            println!("Generated search-index.json");
        }
    }

    println!(
        "Built {} section(s) (structured content) to dist/",
        rendered.len() + extra_sections.len()
    );
    Ok(())
}

fn site_root_from_base_url(base_url: &str) -> String {
    url::Url::parse(base_url)
        .map(|parsed| parsed.path().trim_end_matches('/').to_string())
        .unwrap_or_default()
}

fn make_nav(
    rendered: &[render::component::RenderedSection],
    active_slug: &str,
    routing: RoutingMode,
    site_root: &str,
) -> Vec<minijinja::Value> {
    rendered
        .iter()
        .map(|s| {
            let url = match routing {
                RoutingMode::Spa => format!("#{}", s.slug),
                RoutingMode::Multi => {
                    if s.slug == "home" {
                        format!("{}/", site_root)
                    } else {
                        format!("{}/{}/", site_root, s.slug)
                    }
                }
            };
            let mut m: BTreeMap<String, minijinja::Value> = BTreeMap::new();
            m.insert("slug".into(), minijinja::Value::from(s.slug.clone()));
            m.insert("title".into(), minijinja::Value::from(s.title.clone()));
            m.insert("url".into(), minijinja::Value::from_safe_string(url));
            m.insert(
                "active".into(),
                minijinja::Value::from(s.slug == active_slug),
            );
            minijinja::Value::from_serialize(&m)
        })
        .collect()
}

fn build_pages(
    project: &Path,
    config: &SiteConfig,
    theme: &Theme,
    templates: &TemplateEngine,
    staging: &Path,
    extra_feature_pages: &mut features::GeneratedFeaturePages,
) -> Result<()> {
    let schema_path = project.join("schemas/pages.rng");
    let schema = fs::read_to_string(&schema_path)
        .map_err(|e| SsgError::Config(format!("Cannot read schema: {}", e)))?;

    let content_dir = project.join("content");
    let mut pages = Vec::new();
    for entry in walkdir::WalkDir::new(&content_dir)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) == Some("xml") {
            if path.file_name().and_then(|s| s.to_str()) == Some("content.xml") {
                continue;
            }
            let xml = fs::read_to_string(path)?;
            let page = parse_xml_page(&xml, &schema)?;
            pages.push(page);
        }
    }

    if pages.is_empty() {
        return Err(SsgError::Config("No content files found".into()));
    }
    pages.sort_by(|a, b| a.slug.cmp(&b.slug));
    content::validate_unique_page_slugs(&pages)?;
    validate_extra_layout_route_collisions(pages.iter().map(|page| page.slug.as_str()), theme)?;

    if !config.features.markdown
        && pages
            .iter()
            .any(|p| matches!(p.body, BodyContent::Markdown(_)))
    {
        return Err(SsgError::FeatureDisabled(
            "markdown is disabled but at least one page uses <markdown>".into(),
        ));
    }

    let site_root = site_root_from_base_url(&config.base_url);

    let extra_sections = if matches!(&config.routing, RoutingMode::Spa) {
        render_extra_layout_sections(
            project,
            theme,
            config,
            templates,
            staging,
            extra_feature_pages,
        )?
    } else {
        Vec::new()
    };

    let mut rendered_bodies: HashMap<String, String> = HashMap::new();
    for page in &pages {
        let body_html = match &page.body {
            BodyContent::Markdown(md) => render::markdown::render_markdown_with_highlighting(
                md,
                config.features.syntax_highlight,
            )?,
            BodyContent::HtmlFragment(html) => html.clone(),
        };
        let safe_html = sanitize_html(&body_html)?;
        rendered_bodies.insert(page.slug.clone(), safe_html);
    }

    match config.routing {
        RoutingMode::Multi => {
            for page in &pages {
                let body = rendered_bodies.get(&page.slug).cloned().unwrap_or_default();
                let ctx =
                    build_page_context(page, &body, config, &pages, RoutingMode::Multi, &site_root);
                let layout_name = page.layout.as_deref().unwrap_or("default.html");
                let html = templates.render(layout_name, &ctx)?;
                let final_html = if config.features.html_minify {
                    minify_html(&html)?
                } else {
                    render::format::format_html(&html)
                };
                let output_path = if page.slug == "index" {
                    staging.join("index.html")
                } else {
                    staging.join(&page.slug).join("index.html")
                };
                if let Some(parent) = output_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(&output_path, final_html)?;
            }
        }
        RoutingMode::Spa => {
            let mut sections: Vec<minijinja::Value> = Vec::new();
            let mut nav: Vec<minijinja::Value> = Vec::new();
            for page in &pages {
                let body = rendered_bodies.get(&page.slug).cloned().unwrap_or_default();
                let mut m: BTreeMap<String, minijinja::Value> = BTreeMap::new();
                m.insert("slug".into(), minijinja::Value::from(page.slug.clone()));
                m.insert("title".into(), minijinja::Value::from(page.title.clone()));
                m.insert("body".into(), minijinja::Value::from_safe_string(body));
                sections.push(minijinja::Value::from_serialize(&m));

                let mut n: BTreeMap<String, minijinja::Value> = BTreeMap::new();
                n.insert("slug".into(), minijinja::Value::from(page.slug.clone()));
                n.insert("title".into(), minijinja::Value::from(page.title.clone()));
                n.insert(
                    "url".into(),
                    minijinja::Value::from(format!("#{}", page.slug)),
                );
                nav.push(minijinja::Value::from_serialize(&n));
            }

            for (slug, body) in &extra_sections {
                let mut section: BTreeMap<String, minijinja::Value> = BTreeMap::new();
                section.insert("slug".into(), minijinja::Value::from(slug.clone()));
                section.insert("title".into(), minijinja::Value::from(slug.clone()));
                section.insert(
                    "body".into(),
                    minijinja::Value::from_safe_string(body.clone()),
                );
                section.insert("active".into(), minijinja::Value::from(false));
                sections.push(minijinja::Value::from_serialize(&section));

                let mut item: BTreeMap<String, minijinja::Value> = BTreeMap::new();
                item.insert("slug".into(), minijinja::Value::from(slug.clone()));
                item.insert("title".into(), minijinja::Value::from(slug.clone()));
                item.insert("url".into(), minijinja::Value::from(format!("#{}", slug)));
                item.insert("active".into(), minijinja::Value::from(false));
                nav.push(minijinja::Value::from_serialize(&item));
            }

            let index_page = pages
                .iter()
                .find(|p| p.slug == "index")
                .or_else(|| pages.first());

            let mut ctx: HashMap<String, minijinja::Value> = HashMap::new();
            ctx.insert("title".into(), minijinja::Value::from(config.title.clone()));
            ctx.insert(
                "description".into(),
                minijinja::Value::from(config.description.clone()),
            );
            ctx.insert(
                "site_title".into(),
                minijinja::Value::from(config.title.clone()),
            );
            ctx.insert(
                "site_description".into(),
                minijinja::Value::from(config.description.clone()),
            );
            ctx.insert(
                "author".into(),
                minijinja::Value::from(config.author.clone()),
            );
            ctx.insert(
                "canonical".into(),
                minijinja::Value::from_safe_string(format!(
                    "{}/",
                    config.base_url.trim_end_matches('/')
                )),
            );
            ctx.insert("routing".into(), minijinja::Value::from("spa"));
            ctx.insert("sections".into(), minijinja::Value::from(sections));
            ctx.insert("nav".into(), minijinja::Value::from(nav));

            let layout_name = index_page
                .and_then(|p| p.layout.as_deref())
                .unwrap_or("default.html");
            let html = templates.render(layout_name, &ctx)?;
            let final_html = if config.features.html_minify {
                minify_html(&html)?
            } else {
                render::format::format_html(&html)
            };
            fs::write(staging.join("index.html"), final_html)?;
        }
    }

    if config.features.sitemap || config.features.rss || config.features.search_index {
        let mut feature_pages: Vec<features::FeaturePage> = pages
            .iter()
            .map(|page| {
                let body = rendered_bodies
                    .get(&page.slug)
                    .map(String::as_str)
                    .unwrap_or_default();
                features::FeaturePage::from_page(page, body)
            })
            .collect();
        // In SPA mode, extra layouts (such as blogs and media) are rendered
        // into the single document too, so expose their visible sections in
        // the RSS feed and search index as well.
        for (slug, body) in &extra_sections {
            feature_pages.push(features::FeaturePage::from_rendered_section(
                slug, slug, None, body,
            ));
        }
        feature_pages.extend(extra_feature_pages.pages.iter().cloned());
        if config.features.sitemap {
            features::generate_sitemap_with_standalone_urls(
                &feature_pages,
                &extra_feature_pages.standalone_urls,
                &config.base_url,
                config.routing,
                staging,
            )?;
            println!("Generated sitemap.xml");
        }
        if config.features.rss {
            features::generate_rss_with_exclusions(
                &feature_pages,
                &extra_feature_pages.rss_excluded_urls,
                &config.title,
                &config.description,
                &config.base_url,
                config.routing,
                staging,
            )?;
            println!("Generated rss.xml");
        }
        if config.features.search_index {
            features::generate_search_index_with_base_url(
                &feature_pages,
                config.routing,
                &config.base_url,
                staging,
            )?;
            println!("Generated search-index.json");
        }
    }

    println!("Built {} page(s) (pages model) to dist/", pages.len());
    Ok(())
}

fn build_page_context(
    page: &content::PageContent,
    safe_html: &str,
    config: &SiteConfig,
    all_pages: &[content::PageContent],
    routing: RoutingMode,
    site_root: &str,
) -> HashMap<String, minijinja::Value> {
    let mut ctx: HashMap<String, minijinja::Value> = HashMap::new();
    ctx.insert("title".into(), minijinja::Value::from(page.title.clone()));
    ctx.insert(
        "description".into(),
        minijinja::Value::from(page.description.clone().unwrap_or_default()),
    );
    ctx.insert(
        "content".into(),
        minijinja::Value::from_safe_string(safe_html.to_string()),
    );
    ctx.insert("slug".into(), minijinja::Value::from(page.slug.clone()));

    let canonical_url = page
        .canonical
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(|value| {
            if value.starts_with('/') {
                url::Url::parse(&config.base_url)
                    .and_then(|base| base.join(value))
                    .map(|url| url.to_string())
                    .unwrap_or_else(|_| value.to_string())
            } else {
                value.to_string()
            }
        })
        .unwrap_or_else(|| {
            let suffix = if page.slug == "index" {
                String::new()
            } else {
                format!("{}/", page.slug)
            };
            format!("{}/{}", config.base_url.trim_end_matches('/'), suffix)
        });
    ctx.insert(
        "canonical".into(),
        minijinja::Value::from_safe_string(canonical_url),
    );
    ctx.insert("tags".into(), minijinja::Value::from(page.tags.clone()));
    ctx.insert(
        "site_title".into(),
        minijinja::Value::from(config.title.clone()),
    );
    ctx.insert(
        "site_description".into(),
        minijinja::Value::from(config.description.clone()),
    );
    ctx.insert(
        "author".into(),
        minijinja::Value::from(config.author.clone()),
    );
    ctx.insert("routing".into(), minijinja::Value::from(routing.as_str()));

    let nav: Vec<minijinja::Value> = all_pages
        .iter()
        .map(|p| {
            let url = match routing {
                RoutingMode::Spa => format!("#{}", p.slug),
                RoutingMode::Multi => {
                    if p.slug == "index" {
                        format!("{}/", site_root)
                    } else {
                        format!("{}/{}/", site_root, p.slug)
                    }
                }
            };
            let mut m: BTreeMap<String, minijinja::Value> = BTreeMap::new();
            m.insert("slug".into(), minijinja::Value::from(p.slug.clone()));
            m.insert("title".into(), minijinja::Value::from(p.title.clone()));
            m.insert("url".into(), minijinja::Value::from_safe_string(url));
            minijinja::Value::from_serialize(&m)
        })
        .collect();
    ctx.insert("nav".into(), minijinja::Value::from(nav));

    ctx
}

// ---------------------------------------------------------------------------
// validate
// ---------------------------------------------------------------------------

pub fn cmd_validate(project: &Path) -> Result<()> {
    let config = load_config(project)?;

    let theme_name = config.theme.name.as_deref().unwrap_or("default");
    let theme_path = resolve_theme_dir(project, theme_name)?;
    let theme = Theme::load(&theme_path)?;

    match config.content.model {
        ContentModel::Structured => {
            let content_path = project.join("content").join("content.xml");
            let xml = fs::read_to_string(&content_path).map_err(|e| {
                SsgError::Config(format!("Cannot read {}: {}", content_path.display(), e))
            })?;
            let schema = theme.schema_text()?;
            let site = content::parse_site_xml(&xml, &schema, &theme.meta.supported_sections)?;
            validate_extra_layout_route_collisions(
                site.sections.iter().map(|section| section.name.as_str()),
                &theme,
            )?;
            println!("Validated content/content.xml successfully");
            Ok(())
        }
        ContentModel::Pages => {
            let schema_path = project.join("schemas/pages.rng");
            let schema = fs::read_to_string(&schema_path)
                .map_err(|e| SsgError::Config(format!("Cannot read schema: {}", e)))?;
            let content_dir = project.join("content");
            let mut pages = Vec::new();
            let mut errors = Vec::new();
            for entry in walkdir::WalkDir::new(&content_dir)
                .into_iter()
                .filter_map(|e| e.ok())
            {
                if !entry.file_type().is_file() {
                    continue;
                }
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) == Some("xml") {
                    if path.file_name().and_then(|s| s.to_str()) == Some("content.xml") {
                        continue;
                    }
                    let xml = fs::read_to_string(path)?;
                    match parse_xml_page(&xml, &schema) {
                        Ok(page) => pages.push(page),
                        Err(e) => errors.push(format!("{}: {}", path.display(), e)),
                    }
                }
            }
            if errors.is_empty() {
                if let Err(error) = content::validate_unique_page_slugs(&pages) {
                    errors.push(error.to_string());
                }
            }
            if errors.is_empty() {
                if let Err(error) = validate_extra_layout_route_collisions(
                    pages.iter().map(|page| page.slug.as_str()),
                    &theme,
                ) {
                    errors.push(error.to_string());
                }
            }
            if errors.is_empty() {
                println!("Validated {} content files successfully", pages.len());
                Ok(())
            } else {
                for err in &errors {
                    eprintln!("Validation error: {}", err);
                }
                Err(SsgError::SchemaValidation(format!(
                    "{} validation errors",
                    errors.len()
                )))
            }
        }
    }
}

// ---------------------------------------------------------------------------
// serve
// ---------------------------------------------------------------------------

pub fn cmd_serve(project: &Path, port: u16) -> Result<()> {
    let config = load_config(project)?;

    if !config.features.dev_server {
        return Err(SsgError::FeatureDisabled(
            "dev_server is disabled in xroutrz.toml".into(),
        ));
    }

    println!("Starting development server on port {}", port);
    println!("Press Ctrl+C to stop");

    cmd_build(project)?;

    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if event.is_ok() {
            let _ = tx.send(());
        }
    })
    .map_err(|e| SsgError::Config(format!("Watcher error: {}", e)))?;

    use notify::Watcher;
    let project_abs = project
        .canonicalize()
        .map_err(|e| SsgError::Config(format!("Cannot canonicalize project: {}", e)))?;
    for sub in ["content", "themes", "schemas", "static"] {
        let p = project_abs.join(sub);
        if p.exists() {
            watcher
                .watch(&p, notify::RecursiveMode::Recursive)
                .map_err(|e| SsgError::Config(format!("Watch {}: {}", p.display(), e)))?;
        }
    }

    let project_owned = project_abs.clone();
    std::thread::spawn(move || {
        while rx.recv().is_ok() {
            std::thread::sleep(std::time::Duration::from_millis(250));
            while rx.try_recv().is_ok() {}
            println!("Change detected; rebuilding...");
            match cmd_build(&project_owned) {
                Ok(()) => println!("Rebuild OK"),
                Err(e) => eprintln!("Rebuild failed: {}", e),
            }
        }
    });

    let server = tiny_http::Server::http(format!("127.0.0.1:{}", port))
        .map_err(|e| SsgError::Config(format!("Cannot start server: {}", e)))?;

    let dist_dir = project.join("dist");
    let site_root = site_root_from_base_url(&config.base_url);

    for request in server.incoming_requests() {
        let raw_request_path = request.url().split(['?', '#']).next().unwrap_or_default();
        let mounted_request_path = match strip_site_root_prefix(raw_request_path, &site_root) {
            Some(path) => path,
            None => {
                let response =
                    tiny_http::Response::from_string("404 Not Found").with_status_code(404);
                let _ = request.respond(response);
                continue;
            }
        };
        let decoded_request_path = match percent_decode_url_path(mounted_request_path) {
            Some(path) => path,
            None => {
                let response =
                    tiny_http::Response::from_string("400 Bad Request").with_status_code(400);
                let _ = request.respond(response);
                continue;
            }
        };
        let request_path = decoded_request_path.trim_start_matches('/');
        let mut file_path = if request_path.is_empty() {
            dist_dir.join("index.html")
        } else {
            dist_dir.join(request_path)
        };
        // Directory index: /about/ and /about both resolve to
        // dist/about/index.html. The nav links use trailing slashes.
        if file_path.is_dir() {
            file_path = file_path.join("index.html");
        }

        let canonical_dist = match dist_dir.canonicalize() {
            Ok(path) => path,
            Err(_) => {
                let response =
                    tiny_http::Response::from_string("404 Not Found").with_status_code(404);
                let _ = request.respond(response);
                continue;
            }
        };
        let canonical_file = match file_path.canonicalize() {
            Ok(path) => path,
            Err(_) => {
                let response =
                    tiny_http::Response::from_string("404 Not Found").with_status_code(404);
                let _ = request.respond(response);
                continue;
            }
        };

        if !canonical_file.starts_with(&canonical_dist) {
            let response = tiny_http::Response::from_string("403 Forbidden").with_status_code(403);
            let _ = request.respond(response);
            continue;
        }
        if !canonical_file.is_file() {
            let response = tiny_http::Response::from_string("404 Not Found").with_status_code(404);
            let _ = request.respond(response);
            continue;
        }

        // Read the canonicalized path that was checked above, not the original
        // request path. This prevents a simple symlink swap at the original
        // path from redirecting the subsequent read outside dist/.
        match fs::read(&canonical_file) {
            Ok(data) => {
                let mime = mime_guess::from_path(&canonical_file).first_or_octet_stream();
                let content_type = mime.as_ref();
                let header =
                    tiny_http::Header::from_bytes(&b"Content-Type"[..], content_type.as_bytes())
                        .unwrap_or_else(|_| {
                            tiny_http::Header::from_bytes(
                                &b"Content-Type"[..],
                                &b"application/octet-stream"[..],
                            )
                            .unwrap()
                        });
                let response = tiny_http::Response::from_data(data).with_header(header);
                let _ = request.respond(response);
            }
            Err(_) => {
                let response =
                    tiny_http::Response::from_string("404 Not Found").with_status_code(404);
                let _ = request.respond(response);
            }
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// clean
// ---------------------------------------------------------------------------

pub fn cmd_clean(project: &Path) -> Result<()> {
    let dist = project.join("dist");
    let staging = project.join(".xroutrz-staging");
    let legacy_staging = project.join(".ssg-staging");
    let backup = project.join("dist.backup");

    if dist.exists() {
        fs::remove_dir_all(&dist)?;
        println!("Removed dist/");
    }

    for path in [&staging, &legacy_staging, &backup] {
        if path.exists() {
            fs::remove_dir_all(path)?;
            println!("Removed {}", path.file_name().unwrap().to_string_lossy());
        }
    }

    Ok(())
}

// Remove the configured deployment prefix before mapping a request to dist/.
// Compare the still-percent-encoded path so URL path segments remain distinct.
fn strip_site_root_prefix<'a>(request_path: &'a str, site_root: &str) -> Option<&'a str> {
    if site_root.is_empty() {
        return Some(request_path);
    }
    if request_path == site_root {
        return Some("/");
    }
    request_path
        .strip_prefix(site_root)
        .filter(|suffix| suffix.starts_with('/'))
}

// Decode the URL path used by the local server and missing-asset checker.
// Encoded separators are decoded and then subjected to the same canonical
// containment check as literal path separators.
fn percent_decode_url_path(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return None;
            }
            let high = (bytes[index + 1] as char).to_digit(16)? as u8;
            let low = (bytes[index + 2] as char).to_digit(16)? as u8;
            decoded.push((high << 4) | low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }

    let path = String::from_utf8(decoded).ok()?;
    if path.chars().any(|ch| ch.is_control() || ch == '\\') {
        return None;
    }
    Some(path)
}

// ---------------------------------------------------------------------------
// missing asset warning
// ---------------------------------------------------------------------------

fn has_uri_scheme(value: &str) -> bool {
    let Some((scheme, _)) = value.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    matches!(chars.next(), Some(first) if first.is_ascii_alphabetic())
        && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.'))
}

/// Scan every HTML file in `dist/` for relative `src=` and `href=` references
/// and warn when the target does not exist in `dist/`. This is a warning,
/// not an error — the referenced file might be supplied at runtime by a
/// script, or the reference might be a broken link the developer wants to
/// know about. Either way, silence is worse than a diagnostic.
/// Decode the HTML entities minijinja's autoescape produces. The attribute
/// values in the rendered HTML use `&#x27;`, `&#x2f;`, `&amp;`, `&quot;` for
/// characters that minijinja escapes. When the scanner reads the attribute
/// value and tries to resolve it as a filesystem path, it needs the decoded
/// form (the browser decodes entities before using the URL).
fn decode_html_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&#x2f;", "/")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn warn_missing_assets(dist_dir: &Path, site_root: &str) -> Result<()> {
    if !dist_dir.is_dir() {
        return Ok(());
    }

    let mut missing: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();

    for entry in walkdir::WalkDir::new(dist_dir)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        let path = entry.path();

        if path.extension().and_then(|s| s.to_str()) != Some("html") {
            continue;
        }

        let html = match fs::read_to_string(path) {
            Ok(h) => h,
            Err(_) => continue,
        };

        for attr in ["src", "href"] {
            let needle = format!("{}=\"", attr);
            let mut start = 0;

            while let Some(pos) = html[start..].find(&needle) {
                let val_start = start + pos + needle.len();

                let val_end = match html[val_start..].find('"') {
                    Some(p) => val_start + p,
                    None => break,
                };

                let val = decode_html_entities(&html[val_start..val_end]);
                start = val_end + 1;

                if val.is_empty()
                    || val.starts_with('#')
                    || val.starts_with("//")
                    || has_uri_scheme(&val)
                {
                    continue;
                }

                if attr == "href" {
                    let url_path = val.split(['?', '#']).next().unwrap_or("");
                    let last_component = url_path
                        .trim_end_matches('/')
                        .rsplit('/')
                        .next()
                        .unwrap_or("");

                    // Extensionless href values are treated as routes.
                    if !last_component.contains('.') {
                        continue;
                    }
                }

                let raw_path = val.split(['?', '#']).next().unwrap_or("");
                if raw_path.is_empty() {
                    continue;
                }
                let Some(mut url_path) = percent_decode_url_path(raw_path) else {
                    continue;
                };

                if !site_root.is_empty() {
                    if let Some(suffix) = url_path.strip_prefix(site_root) {
                        if suffix.is_empty() {
                            url_path = "/".to_string();
                        } else if suffix.starts_with('/') {
                            url_path = suffix.to_string();
                        }
                    }
                }

                let target = if let Some(stripped) = url_path.strip_prefix('/') {
                    dist_dir.join(stripped)
                } else {
                    path.parent().unwrap_or(dist_dir).join(&url_path)
                };

                if !target.exists() {
                    missing.insert(val);
                }
            }
        }
    }

    for name in &missing {
        eprintln!("warning: referenced asset '{}' not found in dist/", name);
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// minify
// ---------------------------------------------------------------------------

/// Generate the same site navigation for extra layouts that the main
/// layouts receive, respecting the configured routing mode.
fn make_extra_layout_nav(
    project: &Path,
    theme: &Theme,
    config: &SiteConfig,
    templates: &TemplateEngine,
) -> Result<Vec<minijinja::Value>> {
    let mut entries: Vec<(String, String)> = Vec::new();

    match &config.content.model {
        ContentModel::Structured => {
            let content_path = project.join("content").join("content.xml");
            let xml = fs::read_to_string(&content_path).map_err(|e| {
                SsgError::Config(format!("Cannot read {}: {}", content_path.display(), e))
            })?;

            let schema = theme.schema_text()?;
            let site = content::parse_site_xml(&xml, &schema, &theme.meta.supported_sections)?;

            let routing = config.routing.as_str();
            let rendered = render::component::render_site_sections(&site, templates, routing)?;

            entries.extend(
                rendered
                    .iter()
                    .map(|section| (section.slug.clone(), section.title.clone())),
            );
        }

        ContentModel::Pages => {
            let schema_path = project.join("schemas/pages.rng");
            let schema = fs::read_to_string(&schema_path)
                .map_err(|e| SsgError::Config(format!("Cannot read schema: {}", e)))?;

            let content_dir = project.join("content");
            let mut pages = Vec::new();

            for entry in walkdir::WalkDir::new(&content_dir)
                .into_iter()
                .filter_map(|e| e.ok())
            {
                if !entry.file_type().is_file() {
                    continue;
                }
                let path = entry.path();

                if path.extension().and_then(|s| s.to_str()) != Some("xml")
                    || path.file_name().and_then(|s| s.to_str()) == Some("content.xml")
                {
                    continue;
                }

                let xml = fs::read_to_string(path)?;
                pages.push(parse_xml_page(&xml, &schema)?);
            }

            pages.sort_by(|a, b| a.slug.cmp(&b.slug));

            entries.extend(
                pages
                    .iter()
                    .map(|page| (page.slug.clone(), page.title.clone())),
            );
        }
    }

    let site_root = site_root_from_base_url(&config.base_url);
    let nav = entries
        .into_iter()
        .map(|(slug, title)| {
            let url = match config.routing {
                RoutingMode::Spa => format!("{}/#{}", site_root, slug),
                RoutingMode::Multi => {
                    if slug == "home" || slug == "index" {
                        format!("{}/", site_root)
                    } else {
                        format!("{}/{}/", site_root, slug)
                    }
                }
            };

            let mut item: BTreeMap<String, minijinja::Value> = BTreeMap::new();
            item.insert("slug".into(), minijinja::Value::from(slug));
            item.insert("title".into(), minijinja::Value::from(title));
            item.insert("url".into(), minijinja::Value::from_safe_string(url));
            item.insert("active".into(), minijinja::Value::from(false));

            minijinja::Value::from_serialize(&item)
        })
        .collect();

    Ok(nav)
}

/// Render every layout in the theme directory whose stem is not `default`
/// as an index page at `dist/<stem>/<stem>.html`.
fn render_extra_layouts(
    project: &Path,
    theme: &Theme,
    config: &SiteConfig,
    templates: &TemplateEngine,
    staging: &Path,
    feature_pages: &mut features::GeneratedFeaturePages,
) -> Result<()> {
    // SPA builds render extra layouts as sections inside the main shell.
    // Their manifests and media assets are generated by
    // render_extra_layout_sections() during the SPA build path.
    if matches!(&config.routing, RoutingMode::Spa) {
        return Ok(());
    }

    let layout_dir = &theme.layouts;

    if !layout_dir.is_dir() {
        return Ok(());
    }

    let nav = make_extra_layout_nav(project, theme, config, templates)?;

    for entry in fs::read_dir(layout_dir)? {
        let entry = entry?;
        let path = entry.path();

        if path.extension().and_then(|s| s.to_str()) != Some("html") {
            continue;
        }

        let stem = match path.file_stem().and_then(|s| s.to_str()) {
            Some(s) => s.to_string(),
            None => continue,
        };

        if stem == "default" {
            continue;
        }

        let source_dir = project.join("content").join(&stem);
        let manifest = features::build_manifest_with_features(
            &source_dir,
            &stem,
            staging,
            &config.title,
            &config.description,
            &config.author,
            &config.base_url,
            templates,
            config.features.markdown,
            config.features.syntax_highlight,
            config.features.html_minify,
            feature_pages,
        )?;

        let mut ctx: HashMap<String, minijinja::Value> = HashMap::new();

        ctx.insert(
            "site_title".into(),
            minijinja::Value::from(config.title.clone()),
        );
        ctx.insert(
            "site_description".into(),
            minijinja::Value::from(config.description.clone()),
        );
        ctx.insert(
            "author".into(),
            minijinja::Value::from(config.author.clone()),
        );
        ctx.insert("lang".into(), minijinja::Value::from("en"));
        ctx.insert(
            "canonical".into(),
            minijinja::Value::from_safe_string(format!(
                "{}/{}/",
                config.base_url.trim_end_matches('/'),
                stem
            )),
        );
        ctx.insert(
            "routing".into(),
            minijinja::Value::from(config.routing.as_str()),
        );
        ctx.insert("nav".into(), minijinja::Value::from(nav.clone()));
        ctx.insert(
            "manifest".into(),
            minijinja::Value::from_serialize(&manifest),
        );

        let layout_name = format!("{}.html", stem);
        let html = templates.render(&layout_name, &ctx)?;
        let canonical = format!("{}/{}/", config.base_url.trim_end_matches('/'), stem);
        feature_pages.push_standalone(features::FeaturePage::from_standalone_document(
            &stem, &stem, &canonical, &html,
        ));

        let final_html = if config.features.html_minify {
            minify_html(&html)?
        } else {
            render::format::format_html(&html)
        };

        let out_dir = staging.join(&stem);
        fs::create_dir_all(&out_dir)?;
        fs::write(out_dir.join("index.html"), final_html)?;

        let manifest_text = serde_json::to_string_pretty(&manifest)
            .map_err(|e| SsgError::Config(format!("manifest serialize: {}", e)))?;

        fs::write(out_dir.join("manifest.json"), manifest_text)?;
    }

    Ok(())
}

/// Render extra layouts as content sections for the SPA shell.
/// The theme layout remains responsible for its markup; only its <main>
/// element is inserted into the shared default.html document.
fn render_extra_layout_sections(
    project: &Path,
    theme: &Theme,
    config: &SiteConfig,
    templates: &TemplateEngine,
    staging: &Path,
    feature_pages: &mut features::GeneratedFeaturePages,
) -> Result<Vec<(String, String)>> {
    let layout_dir = &theme.layouts;
    if !layout_dir.is_dir() {
        return Ok(Vec::new());
    }

    let nav = make_extra_layout_nav(project, theme, config, templates)?;
    let mut sections = Vec::new();

    for entry in fs::read_dir(layout_dir)? {
        let path = entry?.path();
        if path.extension().and_then(|s| s.to_str()) != Some("html") {
            continue;
        }

        let stem = match path.file_stem().and_then(|s| s.to_str()) {
            Some("default") | None => continue,
            Some(stem) => stem.to_string(),
        };

        let source_dir = project.join("content").join(&stem);
        let manifest = features::build_manifest_with_features(
            &source_dir,
            &stem,
            staging,
            &config.title,
            &config.description,
            &config.author,
            &config.base_url,
            templates,
            config.features.markdown,
            config.features.syntax_highlight,
            config.features.html_minify,
            feature_pages,
        )?;

        let mut ctx: HashMap<String, minijinja::Value> = HashMap::new();
        ctx.insert(
            "site_title".into(),
            minijinja::Value::from(config.title.clone()),
        );
        ctx.insert(
            "site_description".into(),
            minijinja::Value::from(config.description.clone()),
        );
        ctx.insert(
            "author".into(),
            minijinja::Value::from(config.author.clone()),
        );
        ctx.insert("lang".into(), minijinja::Value::from("en"));
        ctx.insert(
            "canonical".into(),
            minijinja::Value::from_safe_string(format!(
                "{}/#{}",
                config.base_url.trim_end_matches('/'),
                stem
            )),
        );
        ctx.insert("routing".into(), minijinja::Value::from("spa"));
        ctx.insert("nav".into(), minijinja::Value::from(nav.clone()));
        ctx.insert(
            "manifest".into(),
            minijinja::Value::from_serialize(&manifest),
        );

        let layout_name = format!("{}.html", stem);
        let html = templates.render(&layout_name, &ctx)?;
        let fragment = extract_main_fragment(&html).ok_or_else(|| {
            SsgError::Config(format!(
                "SPA extra layout '{}' must contain a <main>...</main> element",
                layout_name
            ))
        })?;

        let out_dir = staging.join(&stem);
        fs::create_dir_all(&out_dir)?;
        let manifest_text = serde_json::to_string_pretty(&manifest)
            .map_err(|e| SsgError::Config(format!("manifest serialize: {}", e)))?;
        fs::write(out_dir.join("manifest.json"), manifest_text)?;

        sections.push((stem, fragment));
    }

    Ok(sections)
}

fn extract_main_fragment(html: &str) -> Option<String> {
    let main_start = html.find("<main")?;
    let open_end = html[main_start..].find('>')? + main_start + 1;
    let close_start = html[open_end..].find("</main>")? + open_end;

    let mut fragment = html[open_end..close_start].to_string();

    if let Some(aux_start) = html.find("<!-- Media lightbox -->") {
        let auxiliary = &html[aux_start..];
        let aux_end = auxiliary.find("</script>")? + "</script>".len();
        fragment.push_str(&auxiliary[..aux_end]);
    }

    Some(fragment)
}

pub fn minify_html(html: &str) -> Result<String> {
    use html_minifier::HTMLMinifier;

    let mut minifier = HTMLMinifier::new();
    minifier
        .digest(html)
        .map_err(|e| SsgError::Config(format!("HTML minify error: {}", e)))?;

    let result = minifier.get_html().to_vec();

    String::from_utf8(result)
        .map_err(|e| SsgError::Config(format!("Invalid UTF-8 after minify: {}", e)))
}

#[cfg(test)]
mod route_collision_tests {
    use super::validate_extra_layout_route_collisions;
    use crate::theme::{Theme, ThemeMeta};
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

    fn test_theme() -> (PathBuf, Theme) {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "xroutrz-route-collision-tests-{}-{}",
            std::process::id(),
            id
        ));
        let layouts = root.join("layouts");
        fs::create_dir_all(&layouts).expect("create layouts directory");
        fs::write(layouts.join("blogs.html"), "").expect("create blogs layout");

        let theme = Theme {
            root: root.clone(),
            meta: ThemeMeta {
                name: "test".into(),
                version: "0".into(),
                description: String::new(),
                content_schema: "content.rng".into(),
                content_skeleton: "content.skeleton.xml".into(),
                supported_sections: Vec::new(),
            },
            layouts,
            components: root.join("components"),
            assets: root.join("assets"),
            content_schema: root.join("content.rng"),
            content_skeleton: root.join("content.skeleton.xml"),
        };
        (root, theme)
    }

    #[test]
    fn content_cannot_shadow_an_extra_layout_route() {
        let (root, theme) = test_theme();
        assert!(validate_extra_layout_route_collisions(["about"], &theme).is_ok());
        assert!(validate_extra_layout_route_collisions(["blogs"], &theme).is_err());
        fs::remove_dir_all(root).expect("remove temporary theme");
    }
}

#[cfg(test)]
mod serve_path_tests {
    use super::{percent_decode_url_path, strip_site_root_prefix};

    #[test]
    fn development_server_mounts_under_base_url_path_prefix() {
        assert_eq!(strip_site_root_prefix("/preview", "/preview"), Some("/"));
        assert_eq!(strip_site_root_prefix("/preview/", "/preview"), Some("/"));
        assert_eq!(
            strip_site_root_prefix("/preview/media/a%20b.png", "/preview"),
            Some("/media/a%20b.png")
        );
        assert_eq!(strip_site_root_prefix("/preview-evil/", "/preview"), None);
        assert_eq!(strip_site_root_prefix("/about/", ""), Some("/about/"));
    }

    #[test]
    fn request_path_percent_decoding_rejects_malformed_and_control_paths() {
        assert_eq!(
            percent_decode_url_path("/image%20one.png"),
            Some("/image one.png".into())
        );
        assert_eq!(
            percent_decode_url_path("/%2e%2e/secret"),
            Some("/../secret".into())
        );
        assert_eq!(percent_decode_url_path("/%GG"), None);
        assert_eq!(percent_decode_url_path("/%5cetc"), None);
        assert_eq!(percent_decode_url_path("/%00"), None);
    }
}

#[cfg(test)]
mod integrity_tests {
    use super::{cmd_verify, write_integrity_manifest};
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

    fn temp_project() -> PathBuf {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "xroutrz-integrity-tests-{}-{}",
            std::process::id(),
            id
        ));
        fs::create_dir_all(root.join("dist")).expect("create dist");
        root
    }

    #[test]
    fn integrity_manifest_detects_modified_and_unlisted_files() {
        let project = temp_project();
        let dist = project.join("dist");
        fs::write(dist.join("index.html"), "original").expect("write page");
        write_integrity_manifest(&dist).expect("write manifest");
        assert!(cmd_verify(&project).is_ok());

        fs::write(dist.join("index.html"), "modified").expect("modify page");
        assert!(cmd_verify(&project).is_err());

        fs::write(dist.join("extra.js"), "unexpected").expect("write extra file");
        assert!(cmd_verify(&project).is_err());
        fs::remove_dir_all(project).expect("remove test project");
    }
}
