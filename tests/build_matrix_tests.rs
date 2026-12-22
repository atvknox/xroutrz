use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use walkdir::WalkDir;

static NEXT_PROJECT: AtomicUsize = AtomicUsize::new(0);

fn temporary_project() -> PathBuf {
    let id = NEXT_PROJECT.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "xroutrz-build-matrix-{}-{}",
        std::process::id(),
        id
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("create temporary project");
    path
}

fn copy_tree(source: &Path, destination: &Path) {
    for entry in WalkDir::new(source).follow_links(false).min_depth(1) {
        let entry = entry.expect("walk source theme");
        let relative = entry
            .path()
            .strip_prefix(source)
            .expect("relative theme path");
        let target = destination.join(relative);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target).expect("create theme directory");
        } else if entry.file_type().is_file() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).expect("create theme parent");
            }
            fs::copy(entry.path(), target).expect("copy theme file");
        }
    }
}

fn write_project(project: &Path, routing: &str, model: &str) {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    copy_tree(
        &manifest_dir.join("themes/default"),
        &project.join("themes/default"),
    );

    fs::create_dir_all(project.join("content/blogs")).unwrap();
    fs::create_dir_all(project.join("content/media")).unwrap();
    fs::create_dir_all(project.join("static")).unwrap();

    if model == "structured" {
        fs::write(
            project.join("content/content.xml"),
            r#"<?xml version="1.0" encoding="UTF-8"?>
<site lang="en">
  <title>Matrix site</title>
  <description>Build matrix test</description>
  <section name="home">
    <title>Home</title>
    <paragraph>Matrix home body.</paragraph>
  </section>
</site>
"#,
        )
        .unwrap();
    } else {
        fs::create_dir_all(project.join("schemas")).unwrap();
        fs::copy(
            manifest_dir.join("schemas/pages.rng"),
            project.join("schemas/pages.rng"),
        )
        .unwrap();
        fs::write(
            project.join("content/index.xml"),
            r#"<?xml version="1.0" encoding="UTF-8"?>
<page slug="index" layout="default.html">
  <meta><title>Home</title></meta>
  <body><markdown># Matrix home

Matrix home body.</markdown></body>
</page>
"#,
        )
        .unwrap();
    }

    fs::write(
        project.join("content/blogs/post one.md"),
        "# First post\n\nSearchable article body.",
    )
    .unwrap();
    fs::write(
        project.join("content/media/image one.png"),
        b"not a real PNG; the build pipeline treats media as opaque files",
    )
    .unwrap();

    fs::write(
        project.join("xroutrz.toml"),
        format!(
            r#"title = "Matrix site"
description = "Build matrix test"
base_url = "https://example.com/preview"
author = "Xroutrz tests"
routing = "{routing}"

[content]
model = "{model}"

[features]
markdown = true
html_minify = false
format_assets = false
rss = true
sitemap = true
search_index = true
syntax_highlight = false
asset_fingerprint = false
dev_server = false

[theme]
name = "default"
"#
        ),
    )
    .unwrap();
}

#[test]
fn all_content_models_and_routing_modes_build_with_subdirectory_urls() {
    for model in ["structured", "pages"] {
        for routing in ["multi", "spa"] {
            let project = temporary_project();
            write_project(&project, routing, model);

            xroutrz::cmd_build(&project).unwrap_or_else(|error| {
                panic!("build failed for content model {model} and routing {routing}: {error}")
            });

            let dist = project.join("dist");
            let article_path = dist.join("blogs/post one.html");
            assert!(
                article_path.is_file(),
                "article not generated for {model}/{routing}"
            );
            let article = fs::read_to_string(&article_path).unwrap();
            assert!(article.contains("class=\"back-link\""));
            assert!(article.contains("href=\"/preview/blogs/\""));

            let index = fs::read_to_string(dist.join("index.html")).unwrap();
            assert!(index.contains("/preview/style.css"));
            assert!(index.contains("/preview/script.js"));

            let blog_index = if routing == "multi" {
                fs::read_to_string(dist.join("blogs/index.html")).unwrap()
            } else {
                index.clone()
            };
            assert!(
                blog_index.contains("/preview/blogs/post%20one.html"),
                "blog link was not URL-encoded or base-prefixed for {model}/{routing}"
            );

            let media_index = if routing == "multi" {
                fs::read_to_string(dist.join("media/index.html")).unwrap()
            } else {
                index.clone()
            };
            assert!(
                media_index.contains("/preview/media/image%20one.png"),
                "media URL was not URL-encoded or base-prefixed for {model}/{routing}"
            );
            assert!(dist.join("media/image one.png").is_file());

            let sitemap = fs::read_to_string(dist.join("sitemap.xml")).unwrap();
            assert!(sitemap.contains("https://example.com/preview/blogs/post%20one.html"));
            assert!(sitemap.contains("https://example.com/preview/media/image%20one.png"));

            let rss = fs::read_to_string(dist.join("rss.xml")).unwrap();
            assert!(rss.contains("https://example.com/preview/blogs/post%20one.html"));
            assert!(!rss.contains("image%20one.png"));

            let search: serde_json::Value =
                serde_json::from_str(&fs::read_to_string(dist.join("search-index.json")).unwrap())
                    .unwrap();
            let entries = search.as_array().expect("search index is an array");
            assert!(entries.iter().any(|entry| {
                entry["url"] == "https://example.com/preview/blogs/post%20one.html"
            }));
            assert!(entries.iter().any(|entry| {
                entry["url"] == "https://example.com/preview/media/image%20one.png"
            }));

            fs::remove_dir_all(project).unwrap();
        }
    }
}
