# Xroutrz

An XML-first static site generator written in Rust (v0.1.0, early-stage).

You write content as XML. A theme supplies a RELAX NG schema, a skeleton and HTML component templates. Xroutrz validates your XML against the schema, sanitizes anything that becomes raw HTML, renders it through the theme, and publishes the result to `dist/`.

> **Status:** early software. The project has not had an independent security review. Treat the security measures and tests as defense in depth, not as proof that the generator is safe for untrusted themes or authors. Run the test and audit commands with the toolchain and dependency database used for your release. See [Known limitations](#known-limitations) before using it with untrusted authors.

## Design

- **XML authoring, schema-validated.** Content is validated against a RELAX NG schema before rendering. The schema belongs to the active theme (`structured` model) or is the built-in `schemas/pages.rng` (`pages` model).
- **Safe XML parsing.** DTDs are rejected, external entities are never resolved, input is capped at 10 MB, and element nesting is capped at 64 levels below the root element (so up to 65 levels in total, counting the root).
- **Theme-driven content model.** A theme declares its own schema, skeleton and component templates. The engine is generic and has no built-in knowledge of any site's sections.
- **Two content models**, chosen in `xroutrz.toml`:
  - `structured`: one `content/content.xml`, validated against the theme's `content.rng`, rendered through `themes/<name>/components/<tag>.html`. Recommended.
  - `pages`: one `content/*.xml` per page with a `<markdown>` or `<html>` body, validated against `schemas/pages.rng`. Kept for compatibility.
- **Two routing modes**, independent of the content model:
  - `spa`: all sections in one `index.html`, each wrapped in `<section id="view-<slug>">`.
  - `multi`: one HTML file per section (`dist/<slug>/index.html`).
- **Sanitization** with [`ammonia`](https://crates.io/crates/ammonia): a tag allowlist, a per-tag attribute allowlist plus a small set of generic attributes (`class`, `lang`, `title`, `role` and common `aria-*`), and URL schemes limited to `http`, `https` and `mailto`. Content-supplied `id` attributes are removed to avoid named-property DOM clobbering. Event-handler attributes, `style`, `script`, `iframe`, `object`, `embed`, `svg` and `form` are not allowed. Links get `rel="noopener noreferrer"`. Sanitization is parser/allowlist based; harmless strings such as `onclick=` in a code sample are not treated as executable markup.
- **Templating** with [`minijinja`](https://crates.io/crates/minijinja), HTML-autoescaped by default. Plain values (titles, descriptions, author, attributes, field text) go through autoescaping. Values the engine marks as pre-escaped (`from_safe_string`) are listed under [What is marked safe](#what-is-marked-safe).
- **Feature flags** in `xroutrz.toml` gate their outputs (see [Configuration](#configuration)). `syntax_highlight` adds escaped token spans to fenced Markdown code blocks; it is a lightweight lexer, not a full compiler-aware highlighter.
- **Asset formatting.** With `format_assets` enabled, standalone CSS and JavaScript assets are formatted during the build. Eligible inline CSS and JavaScript in generated HTML are also formatted.
- **Publishing** is staged. A build writes to `.xroutrz-staging/`, flushes staged files and directories where supported, then renames the previous `dist/` to `dist.backup` before moving the new tree into place. If the final rename fails, the backup is restored. If a process stops after the old `dist/` has been moved but before the new tree is installed, the next `build` (or `serve`) restores `dist/` from `dist.backup`. Directory syncing and rename durability vary by platform and filesystem; this improves crash recovery but is not a universal power-loss guarantee.

- **Template runtime restrictions.** Theme templates run in MiniJinja, not as native code. The template environment exposes no filesystem, process-execution, environment-variable, or network functions. Template loading is confined to the active theme's `layouts/` and `components/` roots; absolute paths, traversal, and symlinks resolving outside those roots are rejected. HTML/XML templates autoescape ordinary values. Engine-created safe strings are reserved for sanitized content or generated markup; trusted theme templates can also deliberately bypass escaping with MiniJinja's safe-value features.
- **Explicit trust boundaries.** Content is untrusted data and is schema-validated, sanitized where HTML is accepted, and autoescaped when inserted into templates. Theme templates and their assets are trusted project code: templates can deliberately use MiniJinja's safe-value features to emit markup, and theme JavaScript/CSS is published to the site. Xroutrz does not execute theme templates as operating-system programs.
- **Output integrity.** Every successful build writes `dist/integrity.json`, containing SHA-256 digests and byte sizes for generated files (excluding the manifest itself). Run `xroutrz verify` to check the published files against that inventory. When asset fingerprinting is enabled, generated HTML wraps the page in a boot shell that verifies protected local scripts and stylesheets against pinned SHA-256 digests before activating the page. The failure screen is the initial DOM state; app content is inert inside a `<template>` until verification passes. Stylesheet bytes are used directly after verification (injected as `<style>`), so no refetch occurs for CSS. Scripts are re-injected with `integrity` and `crossorigin` so the browser independently re-checks the second fetch; a post-activation refetch failure is caught by a capture-phase `error` listener and restores the failure screen. The failure screen is a plain page explaining that a protected file did not load, names the host it was served from (from `location.host` at runtime, not hardcoded), lists the possible causes, and locks page scrolling while visible. After successful activation the now-empty `<template>` element is removed from the document. The boot shell and the injected fallback handler are inline JavaScript and may be blocked by a strict Content Security Policy that does not permit them. Neither `xroutrz verify` nor browser SRI authenticates the HTML or the manifest themselves.

## Commands

    xroutrz init [path] [--theme <name>]     Create a new project from a theme (default path ".", default theme "default")
    xroutrz import <source> --theme <dir>   Import an existing static website as a theme
    xroutrz validate [--project <dir>]       Validate content against the active theme's schema
    xroutrz build [--project <dir>]          Build the site to dist/
    xroutrz serve [--project <dir>] [--port] Build, serve dist/, and rebuild when content, themes or schemas change (default port 8080)
    xroutrz clean [--project <dir>]          Remove dist/, .xroutrz-staging/ and any leftover dist.backup
    xroutrz verify [--project <dir>]         Verify dist/ against its SHA-256 integrity manifest

`--project` defaults to the current directory. `serve` refuses to start when `dev_server = false`.

`init` resolves the selected theme and generates `content/content.xml` from its `content.skeleton.xml`. It does not copy the theme into the project. Project-local `themes/<name>/` is checked first; shared themes are searched next to the binary, in the working directory, and in `$XROUTRZ_THEMES_DIR` (the legacy `$SSG_THEMES_DIR` is also accepted).

## Importing an existing website

Use `import` to adapt an existing static website into the directory structure
Xroutrz expects:

    xroutrz import ./existing-website --theme ./themes/mytheme

The root `index.html` (or `index.htm`) becomes `layouts/default.html`.
All other files are copied unchanged into `assets/`, preserving their relative
paths. This includes additional HTML pages, stylesheets, scripts, images, fonts
and other static files.

The importer deliberately does not turn HTML into XML components or rewrite
CSS/JavaScript. It escapes MiniJinja template-opening sequences in the imported
layout so source text such as `{{ ... }}` and `{% ... %}` is emitted literally.

HTML minification is disabled by default, so generated page source remains
readable. Set `html_minify = true` in the project configuration for smaller,
minified output. The generated theme has a minimal `content.rng` and
`content.skeleton.xml`
because the original page is preserved as a trusted layout rather than moved
through the content sanitizer. The initial import therefore preserves the
existing static site; it does not infer an editable XML content model.

Imported CSS and JavaScript files may be formatted during subsequent builds
when `format_assets = true`. Set it to `false` to copy those assets unchanged.

Directories commonly used for source-control metadata and dependencies
(`.git`, `.hg`, `.svn`, `node_modules`, `target` and `.xroutrz-staging`) are
not copied. Symbolic links are skipped.

## Configuration

`xroutrz.toml`:

    title = "Your Site Title"
    description = "A short description"
    base_url = "https://example.com"
    author = "Your Name"

    routing = "spa"          # "spa" or "multi"

    [content]
    model = "structured"     # "structured" or "pages"


    [features]
    markdown = true
    html_minify = false
    format_assets = true
    rss = false
    sitemap = false
    search_index = false
    syntax_highlight = false # highlight fenced Markdown code blocks
    asset_fingerprint = false
    dev_server = true

    [theme]
    name = "default"

- `routing` and `[content] model` are independent. An end-to-end regression test builds all four combinations (`structured`/`pages` × `spa`/`multi`), including subdirectory URLs, blog articles, media assets, RSS, sitemap and search-index output.
- `base_url` must parse as an absolute HTTP(S) URL with a host. Credentials, query strings, fragments, whitespace, control characters and unsafe delimiters are rejected at load time.
- `author` appears in `<meta name="author">` and in the default theme's footer.
- `html_minify` applies to both content models and defaults to `false`. With minification disabled, Xroutrz formats structural HTML with four-space indentation while preserving tag markup, attributes, entities and inline text. Eligible inline CSS and JavaScript are formatted separately. Preformatted blocks, textareas, titles, SVG and MathML contents are preserved. If embedded formatting fails, the original content is retained. Set `html_minify = true` to minify output instead.
- `format_assets` defaults to `true` and formats standalone CSS and JavaScript assets copied from theme assets and `static/`. Supported extensions are `.css`, `.js`, `.mjs` and `.cjs`. Set it to `false` to copy these assets unchanged. This setting does not disable formatting of eligible inline CSS and JavaScript in generated HTML. If asset formatting fails, the original asset is copied unchanged.
- The built-in default theme emits Xroutrz generator/version, theme/version, canonical and Open Graph metadata. `sitemap` (`sitemap.xml`), `rss` (`rss.xml`) and `search_index` (`search-index.json`) work with both content models. In `multi` routing, the sitemap lists generated pages, blog articles and media assets; in `spa` routing, it lists the SPA document plus standalone blog articles and media assets. RSS includes pages and blog articles but excludes individual media files. The search index includes pages, blog articles and media asset filenames/types. Client-side content loaded later (for example, feed previews) is not resolved by the generator.
- `markdown` is used by the `pages` model and Markdown blog entries; setting it to `false` rejects either kind of Markdown source.
- `asset_fingerprint` defaults to `false`. When enabled, Xroutrz computes full 64-character SHA-256 fingerprints for supported assets after formatting and copying. It writes `name.<64-hex-sha256>.ext` copies and rewrites recognized same-origin local references in generated HTML and CSS. CSS `url()` references and `@import` dependencies are processed recursively; cyclic import edges retain their original aliases. Same-origin absolute and scheme-relative URLs are supported, while external URLs and arbitrary JavaScript strings or imports are not rewritten. Original asset paths remain as compatibility aliases, and the generated media manifest is updated to use fingerprinted media filenames. For full HTML documents (with a `<body>`), protected local script and stylesheet references are moved out of the initial DOM into a pinned manifest in a boot shell, and the document is wrapped in a failure screen plus an inert `<template>` holding the app content. Fragment HTML inputs without a `<body>` keep the protected references in place with `integrity` and `crossorigin="anonymous"` attributes (legacy behavior). Images, fonts and other static assets receive fingerprinted filenames but are not protected by the shell. The boot shell requires a secure context (`crypto.subtle`) and JavaScript; with scripting disabled the app content stays in the inert `<template>` and a `<noscript>` message is shown.

## Theme layout

    themes/<name>/
      theme.toml              # metadata and supported_sections
      content.rng             # RELAX NG schema for content.xml
      content.skeleton.xml    # copied to content/content.xml by `init`
      layouts/                # page shells (default.html, ...)
      components/<tag>.html   # one template per element tag
      assets/                 # copied to dist/

`theme.toml`:

    name = "default"
    version = "0.3.0"
    description = "..."
    content_schema = "content.rng"
    content_skeleton = "content.skeleton.xml"
    supported_sections = ["home", "about", ...]

Theme loading rejects a missing `theme.toml` and schema references that traverse outside the theme directory.

Theme layouts can use the `generator` global (`Xroutrz <version>`), the `theme.name` and `theme.version` metadata, the `rss_enabled` boolean, and `site_root` (the path prefix from `base_url`). The `site_url` filter prefixes local root-relative URLs with that path. Browser-relative URLs, query-only references and fragments keep their normal URL-resolution behavior; protocol-relative URLs and the supported external schemes `http`, `https`, `mailto`, `tel` and `ftp` are preserved. It does not rewrite URLs inside raw HTML, imported documents, CSS or JavaScript; themes should apply it to their own generated asset/navigation URLs. The built-in default theme uses it for its links and assets.

Blog articles have an optional theme hook at `components/blog-article.html`. It receives `article_title`, `article_body`, `article_date`, `article_file`, `article_url` and `back_url`. `article_body` is sanitized HTML; all other values are ordinary data and remain subject to MiniJinja autoescaping. A theme can render any structure it wants. If the component is absent, Xroutrz emits a minimal semantic navigation link and `<article>` wrapper without default-theme classes or JavaScript hooks. If the component exists but cannot be rendered, the build fails instead of silently falling back.

## Structured content model

The root element is `<site>`:

    <?xml version="1.0" encoding="UTF-8"?>
    <site lang="en">
      <title>Site title</title>
      <description>Optional site description</description>
      <section name="home" enabled="true">
        <title>Home</title>
        <meta>~/home</meta>
        ...
      </section>
    </site>

- `<section name="X">`: `X` must be in the theme's `supported_sections` and must use only ASCII letters, digits, `-` or `_`. Section names are unique case-insensitively because they become URL slugs. They also cannot collide with an extra layout route such as `blogs.html` or `media.html`. Unknown names are rejected with a readable error. Note that the schema is validated first, so a schema error can appear before the section-name error.
- `enabled="false"` on a section or any element skips it and its subtree. The values `false`, `0` and `no` all disable; anything else (or no attribute) means enabled.
- `<title>` in a section is the section title (nav and header). `<meta>` is an optional subtitle.
- The theme's `content.rng` is the authoritative list of allowed elements. The default theme's vocabulary includes `entry`, `card-grid`, `home-grid`, `home-columns`, `feed-panel`, `paragraph`, `heading`, `list`/`item`, `link`, `avatar`, `hero`, `media`, `table`, `empty-note` and `raw-html`. Default-theme paragraphs support mixed inline text and nested `strong`, `em`, `code` and `link` components.

### Field vs. component rule

- A child with a `components/<tag>.html` template is rendered through it, and its output goes into the parent's `slot`.
- A child with no template and no children of its own becomes a **field**: its text is a variable named after the tag in the parent's template.
- A child with no template that has children is a **build error**.

Component tags may contain hyphens (`card-grid`). Field tags must use underscores (`hero_title`), because minijinja variable names cannot contain hyphens.

A component template normally uses `{{ title }}` for a field and `{{ slot | safe }}` for rendered children. Mixed inline text is escaped by the renderer before it is placed in `slot`; rendered child components are already template output.

### `<raw-html>`

The escape hatch for markup the vocabulary cannot express. Its content is serialized to an HTML fragment, passed through `sanitize_html`, then marked safe. Nested elements are preserved in order.

## Pages model

`[content] model = "pages"` uses one XML file per page:

    <page layout="default.html" slug="about">
      <meta><title>About</title></meta>
      <body><markdown>## About</markdown></body>
    </page>

`<body>` holds `<markdown>` or `<html>`. Markdown is rendered and then sanitized; `<html>` fragments are sanitized. Slugs must contain only ASCII letters, digits, `-` or `_`, and must be unique (case-insensitively). This model uses the same XML safety limits and the same sanitizer as the structured model.

## What is marked safe

Values passed to minijinja with `from_safe_string` skip autoescaping. In this version they are:

| Value | Source |
|---|---|
| Page and section bodies, `content`, `slot`, `raw`, `article_body` | Output of the sanitizer or of engine-rendered templates |
| `canonical`, nav `url` | Generated from the validated `base_url` and route/file path |
| URLs returned by `site_url` | The filter applies the configured site-root prefix, rejects unsafe URI schemes, and HTML-escapes attribute metacharacters before marking the result safe. |
| `canonical` (pages model) | The page's `<meta><canonical>` if present. It is validated when parsed: it must be empty, a valid absolute HTTP(S) URL with a host and no credentials, or a root-relative path (`/about/`). Protocol-relative values and unsafe characters are rejected. Surrounding whitespace is trimmed. |

## Known limitations

- **Power-loss durability is best-effort.** Xroutrz flushes staged files and, on Unix, attempts to sync directories before/after publication renames. Some platforms/filesystems do not support directory syncing or may not make rename durability guarantees. Process-crash recovery is supported; an abrupt power loss can still leave `dist/` or `dist.backup` in an unexpected state.
- **Theme templates are trusted code.** MiniJinja templates do not receive filesystem, process-execution, environment-variable, or network APIs, and their loader is confined to the theme template roots. However, templates control generated markup and can deliberately bypass autoescaping with safe-value features. Theme JavaScript and other assets are copied to `dist/` and execute in visitors' browsers. Review themes before using them.
- **No build isolation.** Builds run with the current user's filesystem permissions. Path checks are defense in depth, not an OS sandbox. Do not build untrusted projects/themes, and never run Xroutrz with elevated privileges.
- **Subdirectory deployment and custom themes.** The built-in default theme uses `site_url` for its root-relative links/assets, and `xroutrz serve` mounts the configured `base_url` path prefix. Custom themes must apply `site_url` to their own local URLs. URLs embedded in raw HTML, imported HTML/CSS/JavaScript, authored CSS or authored JavaScript are not rewritten automatically.
- **Asset filtering is conservative, not an allowlist.** Common source-control/dependency directories, editor backups, temporary files, and recognizable secret-key files are skipped. Other regular files under `themes/<name>/assets/` or `static/` can still be published; review those directories before deploying.
- **No-JS rendering.** When `asset_fingerprint` is enabled, the boot shell requires JavaScript. With scripting disabled, app content remains inside an inert `<template>` and is not rendered; the shell emits a `<noscript>` message stating that JavaScript is required. Sites that must render without JavaScript should leave `asset_fingerprint = false`.
- **Insecure-context behavior.** The boot shell's digest verification requires `crypto.subtle`, which is only available in secure contexts (`https://`, `http://localhost`, and some browser-specific local origins). On plain `http://` deployments the browser exposes no `crypto.subtle` and the shell refuses to activate, showing a "This site requires HTTPS" screen instead of the app. Use `https://` for any deployment with `asset_fingerprint = true`.
- **Fingerprinting coverage.** Asset fingerprinting rewrites recognized local references in generated HTML, CSS `url()` values and CSS `@import` dependencies. CSS imports are processed recursively; cyclic import edges retain their original aliases. Same-origin absolute and scheme-relative URLs are supported. External URLs and arbitrary JavaScript strings or imports are not rewritten. Original asset paths remain as compatibility aliases. `integrity.json` is a local build-output inventory, not a digital signature. Protected script and stylesheet references are verified by the boot shell before activation, and depend on trusting the HTML containing the pinned digests. The boot shell and the injected failure handler are inline JavaScript and may be blocked by a strict Content Security Policy that does not permit them. Script execution uses verify-then-refetch: the shell verifies the first fetch and injects the script with `integrity` so the browser verifies the second fetch. Exact-bytes script execution is not used because site JavaScript with document-relative `fetch()` calls would break under blob-URL execution. Template-embedded `<script src>` elements are removed at activation with a console warning, because they would bypass the shell's pinned-list verification; only scripts listed in the boot shell's pinned manifest (the fingerprinted local scripts referenced in the layout) are re-injected with `integrity`.
- **Dev-server filesystem race.** `xroutrz serve` binds to `127.0.0.1`, decodes and validates request paths, canonicalizes the requested file, checks that it remains inside `dist/`, and reads the canonicalized path. It is a local development server, not a hardened file server: a concurrent filesystem change to the canonical path between checking and opening can still race. Do not expose it to a network or use it to serve untrusted output.
- **Sanitizer scope.** Content-supplied `id` attributes are stripped to avoid DOM clobbering. The sanitizer uses parsed HTML allowlists and does not reject harmless text merely because it contains strings such as `onclick=` or `style=`. Themes remain trusted input and are not sanitized.
- **Syntax highlighting is intentionally lightweight.** It recognizes common token categories in fenced Markdown code blocks (keywords, strings, numbers, comments, literals and type-like identifiers). It is not language-complete and does not replace a compiler-aware highlighter.
- **Search-index scope.** Page/section HTML, individual blog articles and media assets are indexed at build time. Media entries contain filename/title and media type metadata, not image understanding or OCR. Client-side content loaded later (for example feed previews fetched by JavaScript) is not resolved by the generator.
- **Escaping style.** Ordinary MiniJinja output may emit numeric entities such as `&#x27;` for `'` and `&#x2f;` for `/`; browsers decode them identically. The `site_url` filter is a deliberate exception: it returns an HTML-attribute-escaped URL (escaping `&`, quotes, `<` and `>`) so URL paths remain readable while remaining safe in quoted attributes.
- **Structured inline vocabulary.** The default schema supports nested inline `strong`, `em`, `code` and `link` elements inside paragraphs. It is not a general HTML authoring language; use `<raw-html>` for other allowed markup. The active theme can define a different schema and component set.

## Tests

Run the unit and integration tests with:

    cargo test

The source includes regression tests for:

- HTTP(S) `base_url` validation and rejection of malformed, credential-bearing or unsafe URLs
- Markdown code-block highlighting, optional behavior and HTML escaping
- URL-safe slugs and duplicate page/section rejection (case-insensitive)
- Sitemap, RSS and search-index output for pages, blog articles and media assets
- Theme-owned optional blog-article templates and legacy semantic fallback
- End-to-end builds for both content models and both routing modes, including subdirectory URLs and generated feature indexes
- Subdirectory URL generation and development-server path mounting
- Sanitizer handling of DOM IDs and security-looking plain text
- Asset filtering, symbolic-link handling and publishing recovery
- SHA-256 asset fingerprint generation and compatibility alias preservation
- HTML/CSS reference rewriting, same-origin URL resolution, srcset handling and recursive CSS imports
- CSS import cycle handling and traversal rejection
- Boot shell wrapping, pinned-manifest generation, inert-template activation, fatal-screen copy and scroll lock, template removal after activation, `<noscript>` banner emission, and fragment-input compatibility (fragments without `<body>` keep legacy SRI attributes on tags)
- Integrity manifest verification, including modified and unlisted file detection
- Website import path and copy behavior

Run `cargo clippy --all-targets -- -D warnings` as an additional static check. Tests should be rerun with the toolchain and dependency versions used for release builds.
