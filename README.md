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
- **Sanitization** with [`ammonia`](https://crates.io/crates/ammonia): a tag allowlist, a per-tag attribute allowlist plus a small set of generic attributes (`class`, `id`, `lang`, `title`, `role` and common `aria-*`), and URL schemes limited to `http`, `https` and `mailto`. Event-handler attributes, `style`, `script`, `iframe`, `object`, `embed`, `svg` and `form` are not allowed. Links get `rel="noopener noreferrer"`. After cleaning, a second check fails the build if forbidden strings (`<script`, `javascript:`, `onclick=`, `style=` and similar) remain anywhere in the output, including in plain text.
- **Templating** with [`minijinja`](https://crates.io/crates/minijinja), HTML-autoescaped by default. Plain values (titles, descriptions, author, attributes, field text) go through autoescaping. Values the engine marks as pre-escaped (`from_safe_string`) are listed under [What is marked safe](#what-is-marked-safe).
- **Feature flags** in `xroutrz.toml` gate their outputs (see [Configuration](#configuration)). `syntax_highlight` adds escaped token spans to fenced Markdown code blocks; it is a lightweight lexer, not a full compiler-aware highlighter.
- **Asset formatting.** With `format_assets` enabled, standalone CSS and JavaScript assets are formatted during the build. Eligible inline CSS and JavaScript in generated HTML are also formatted.
- **Publishing** is staged. A build writes to `.xroutrz-staging/`, and a non-empty staging directory is moved to `dist/` after the previous `dist/` is renamed to `dist.backup`. If the final rename fails, the backup is restored. A *failed* build never touches `dist/`. If the process is killed after `dist/` was moved to `dist.backup` but before the new build was moved into place, the next `build` (or `serve`) restores `dist/` from `dist.backup` automatically before doing anything else.

## Commands

    xroutrz init [path] [--theme <name>]     Create a new project from a theme (default path ".", default theme "default")
    xroutrz import <source> --theme <dir>   Import an existing static website as a theme
    xroutrz validate [--project <dir>]       Validate content against the active theme's schema
    xroutrz build [--project <dir>]          Build the site to dist/
    xroutrz serve [--project <dir>] [--port] Build, serve dist/, and rebuild when content, themes or schemas change (default port 8080)
    xroutrz clean [--project <dir>]          Remove dist/, .xroutrz-staging/ and any leftover dist.backup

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

- `routing` and `[content] model` are independent. The routing-aware metadata outputs have regression tests, but the full rendered HTML for all four combinations is not yet covered end-to-end.
- `base_url` must parse as an absolute HTTP(S) URL with a host. Credentials, query strings, fragments, whitespace, control characters and unsafe delimiters are rejected at load time.
- `author` appears in `<meta name="author">` and in the default theme's footer.
- `html_minify` applies to both content models and defaults to `false`. With minification disabled, Xroutrz formats structural HTML with four-space indentation while preserving tag markup, attributes, entities and inline text. Eligible inline CSS and JavaScript are formatted separately. Preformatted blocks, textareas, titles, SVG and MathML contents are preserved. If embedded formatting fails, the original content is retained. Set `html_minify = true` to minify output instead.
- `format_assets` defaults to `true` and formats standalone CSS and JavaScript assets copied from theme assets and `static/`. Supported extensions are `.css`, `.js`, `.mjs` and `.cjs`. Set it to `false` to copy these assets unchanged. This setting does not disable formatting of eligible inline CSS and JavaScript in generated HTML. If asset formatting fails, the original asset is copied unchanged.
- The built-in default theme emits Xroutrz generator/version, theme/version, canonical and Open Graph metadata. `sitemap` (`sitemap.xml`), `rss` (`rss.xml`) and `search_index` (`search-index.json`) work with both content models. In `multi` routing, the sitemap lists each page; in `spa` routing, it lists the single HTML document. RSS and search-index entries link to section anchors in SPA mode. These outputs are generated at the page/section level; individual blog articles and media files are not separate entries.
- `markdown` is used by the `pages` model and Markdown blog entries; setting it to `false` rejects either kind of Markdown source.
- `asset_fingerprint` renames copied assets to `name-<8-char sha256>.ext`. It does not rewrite references to them in templates or content, so reference the fingerprinted name yourself.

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

Theme layouts can use the `generator` global (`Xroutrz <version>`), the `theme.name` and `theme.version` metadata, and the `rss_enabled` boolean. The built-in default theme publishes these values as generator/theme metadata and includes an RSS alternate link only when RSS generation is enabled.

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
- The theme's `content.rng` is the authoritative list of allowed elements. The default theme's vocabulary includes `entry`, `card-grid`, `home-grid`, `home-columns`, `feed-panel`, `paragraph`, `heading`, `list`/`item`, `link`, `avatar`, `hero`, `media`, `table`, `empty-note` and `raw-html`.

### Field vs. component rule

- A child with a `components/<tag>.html` template is rendered through it, and its output goes into the parent's `slot`.
- A child with no template and no children of its own becomes a **field**: its text is a variable named after the tag in the parent's template.
- A child with no template that has children is a **build error**.

Component tags may contain hyphens (`card-grid`). Field tags must use underscores (`hero_title`), because minijinja variable names cannot contain hyphens.

A component template normally uses `{{ title }}` for a field and `{{ slot | safe }}` for rendered children.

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
| Page and section bodies, `content`, `slot`, `raw` | Output of the sanitizer or of engine-rendered templates |
| `canonical`, nav `url` | Built from the validated `base_url` and slug |
| `canonical` (pages model) | The page's `<meta><canonical>` if present. It is validated when parsed: it must be empty, a valid absolute HTTP(S) URL with a host and no credentials, or a root-relative path (`/about/`). Protocol-relative values and unsafe characters are rejected. Surrounding whitespace is trimmed. |

## Known limitations

- **Publish is not power-loss-safe.** Process crashes and failed renames are handled (see [Design](#design)). Power loss or a filesystem that does not make renames durable can still leave `dist/` or `dist.backup` in an inconsistent state. Deploy from a copy if downtime matters.
- **Themes are trusted input.** Sanitization applies to content, not to themes. A theme's layouts and component templates are not sandboxed. They control the generated HTML and can render values without escaping them (for example with the `safe` filter), and the theme's JavaScript and other assets are copied to `dist/` and run in visitors' browsers. Only use themes you have read or trust.
- **`base_url` and absolute page canonicals are parsed as URLs.** Only absolute HTTP(S) URLs with a host are accepted; credentials are rejected. `base_url` also rejects query strings and fragments. Page canonicals may be valid absolute HTTP(S) URLs or root-relative paths. A `base_url` path prefix is used in generated canonical/feed URLs, but the built-in theme templates still use root-relative asset and navigation paths; subdirectory deployment is therefore not fully supported.
- **No build isolation.** Xroutrz does not run builds in a sandbox. It reads and writes with the permissions of the user running it. Theme, asset and template loading have path-traversal checks, but treat those as defense in depth, not isolation. Do not run it against projects or themes from untrusted sources, and never with elevated privileges.
- **Unexpected theme assets can be published.** Files under `themes/<name>/assets/` are generally copied into `dist/`. Common editor backups (`*.orig`, `*.bak`, `*.bak-*`, `*~`, `*.swp`, `*.tmp`) are skipped, but other unintended files are not; review the assets directory before deploying.
- **Sanitizer strictness.** `id` is allowed on every tag, which permits DOM clobbering by content authors. The post-sanitization string check scans plain text too, so content that merely mentions `onclick=` or `style=` (for example in a code sample) fails the build.
- **Dev server.** `xroutrz serve` checks the requested path against `dist/` before opening it, so a file swapped for a symlink between the check and the read could be served. This matters only for the local dev server; do not expose it publicly.
- **Fingerprinting** renames files but does not update references.
- **Syntax highlighting is intentionally lightweight.** It recognizes common token categories in fenced code blocks (keywords, strings, numbers, comments, literals and type-like identifiers). It is not language-complete and does not replace a compiler-aware highlighter.
- **Search-index scope.** The search index is generated at build time from rendered page/section HTML. Client-side content loaded later (for example, feed previews initially showing `Loading...`) is not resolved by the generator. Individual blog articles and media files are not indexed as separate entries.
- **Escaping style.** minijinja emits `&#x27;` for `'` and `&#x2f;` for `/`. Browsers decode both identically. The engine does not override the escape function, because that would require manual escaping at every insertion point.
- **Inline elements.** Structured elements are text-only except for the container elements (`table`, `list`, `card-grid`, `home-grid`, `home-columns`, `empty-note`, `entry`). Use `<raw-html>` for inline markup such as `<code>`.

## Tests

Run the unit and integration tests with:

    cargo test

The source includes regression tests for:

- HTTP(S) `base_url` validation and rejection of malformed, credential-bearing or unsafe URLs
- Markdown code-block highlighting, optional behavior and HTML escaping
- URL-safe slugs and duplicate page/section rejection (case-insensitive)
- Sitemap routing, RSS links and plain-text search-index output
- Website import path and copy behavior

Run `cargo clippy --all-targets -- -D warnings` as an additional static check. Tests should be rerun with the toolchain and dependency versions used for release builds.
