# Xroutrz

A general-purpose, XML-first static site generator written in Rust.

## Design

- **XML authoring** validated against a RELAX NG schema before rendering. The schema is owned by the active theme. DTD declarations are rejected, external entities are never resolved, input size is capped at 10 MB, and nesting depth is capped at 64 levels.
- **Theme-driven structured content.** A theme declares its own content model, schema, and skeleton. The engine interprets and validates the user's `content.xml` against the theme's schema and renders it through the theme's component templates. The engine is generic: it knows nothing about any specific site's sections.
- **Two content models**, selected explicitly in `xroutrz.toml`:
  - `structured` — one `content/content.xml` validated against the active theme's `content.rng`, rendered through `themes/<name>/components/<tag>.html` per element. Recommended.
  - `pages` — one `content/*.xml` per page with `<markdown>` or `<html>` bodies, validated against the built-in `schemas/pages.rng`. Compatibility mode.
- **Two routing modes**, independent of the content model:
  - `spa` — every section rendered into one `index.html` with `<section id="view-<slug>">` wrappers and hash-anchor navigation. A theme that ships a hash router works unchanged.
  - `multi` — one HTML file per section (`dist/<slug>/index.html`).
- **Sanitization** via `ammonia` with a strict tag allowlist and per-tag attribute allowlist. Inline event handlers are stripped by ammonia's default attribute policy; URL schemes are limited to `http`, `https`, `mailto`; links receive `rel="noopener noreferrer"`. The sanitizer is the boundary — everything a component renders into HTML comes from sanitized content, and only sanitized or engine-constructed values are marked safe in the template context.
- **Templating** via `minijinja`, HTML-autoescaped by default. The engine marks `content` and `canonical` as safe (`from_safe_string`) after sanitization/validation; every other value goes through the autoescape.
- **Feature flags** in `xroutrz.toml` are enforced. Disabled features produce zero artifacts. Features that are declared but not implemented (`syntax_highlight`) fail the build loudly.
- **Transactional publish**: builds land in `.xroutrz-staging/`, are verified non-empty, then moved to `dist/` after the previous `dist/` is moved to `dist.backup`. On failure the backup is restored. This is durable against build failures and process crashes; it is not crash-durable against power loss mid-rename.

## Commands

    xroutrz init <path> [--theme <name>]   Create a new project from a theme
    xroutrz validate [--project]           Validate content against the active theme's schema
    xroutrz build [--project]              Build the site to dist/
    xroutrz serve [--port]                 Build, serve, and rebuild on change
    xroutrz clean [--project]              Remove dist/ and .xroutrz-staging/

`xroutrz init` copies the chosen theme from `themes/<name>/` in the repository (located relative to the binary, the working directory, or `$XROUTRZ_THEMES_DIR`) into the new project, and generates `content/content.xml` from the theme's `content.skeleton.xml`.

## Configuration (`xroutrz.toml`)

    title = "Your Site Title"
    description = "A short description"
    base_url = "https://example.com"
    author = "Your Name"

    routing = "spa"          # "spa" or "multi"

    [content]
    model = "structured"     # "structured" or "pages"

    [features]
    markdown = true
    html_minify = true
    rss = false
    sitemap = false
    search_index = false
    syntax_highlight = false
    asset_fingerprint = false
    dev_server = true

    [theme]
    name = "default"

- `routing` and `[content] model` are orthogonal. Any of the four combinations works.
- `base_url` must be an `http://` or `https://` URL with no HTML-breaking characters; the validator rejects anything else.
- `author` is used in `<meta name="author">` and the footer by the default theme.

## Theme directory layout

Each theme is self-describing. The engine reads the theme's own content model and schema; it never hardcodes site-specific sections.

    themes/<name>/
      theme.toml              # metadata + declared supported_sections
      content.rng             # RELAX NG schema for this theme's content.xml
      content.skeleton.xml    # skeleton content.xml that `xroutrz init` copies
      layouts/
        default.html          # page shell
      components/
        <tag>.html            # one template per element tag
      assets/                 # copied verbatim to dist/

`theme.toml` fields:

    name = "default"
    version = "0.2.0"
    description = "..."
    content_schema = "content.rng"
    content_skeleton = "content.skeleton.xml"
    supported_sections = ["home", "about", ...]

## Structured content model

`content/content.xml` root is `<site>`:

    <?xml version="1.0" encoding="UTF-8"?>
    <site lang="en">
      <title>Site title</title>
      <description>Optional site description</description>
      <section name="home" enabled="true">
        <title>Home</title>
        <meta>~/home</meta>
        ...
      </section>
      ...
    </site>

- `<section name="X">` — `X` must be in the theme's `supported_sections`. The engine rejects unknown sections with a clear error before schema validation runs.
- `<section>` / any element supports `enabled="false"` — the element (and its subtree) is skipped. Default is `true`.
- `<title>` inside `<section>` is the section title (used in the nav and the page header); `<meta>` is an optional per-section subtitle.
- Content elements inside a section are dispatched to `components/<tag>.html` in the active theme.

### Element vocabulary (default theme)

`entry`, `card-grid`, `home-grid`, `home-columns`, `feed-panel`, `paragraph`, `heading`, `list` (with `item`), `link`, `avatar`, `hero` (with `hero_title`, `hero_sub`), `media`, `table` (with `header`, `th`, `row`, `cell`), `empty-note`, `raw-html`.

The theme's `content.rng` is the authoritative definition of what is allowed. The engine's renderer walks the tree; a tag with a matching `components/<tag>.html` is rendered through that template; a tag with no component and no children is passed to the parent as a **field** (a template variable named after the tag).

### Field vs. component rule

- Child element has `components/<tag>.html` → rendered via that template, output goes into the parent's `slot`.
- Child element has no component template and no children of its own → its text becomes a parent template variable named after the tag. Example: `<entry><title>About</title><paragraph>...</paragraph></entry>` gives the `entry.html` template a `title` variable and a `slot` containing the rendered `<paragraph>`. The `entry.html` template uses `{{ title }}` and `{{ slot | safe }}`.
- Child element has no component template but does have children → build error. The theme declared the element in its schema but supplied no renderer.

The naming convention follows from the template engine: component-dispatched tags can use hyphens (`card-grid.html`, `feed-panel.html`, `home-grid.html`), but **field** tags must use underscores (`hero_title`, `hero_sub`, `href_label`) because minijinja variable names cannot contain hyphens.

### `<raw-html>`

The single escape hatch for inline markup the structured vocabulary cannot express. Its content is serialized to an HTML fragment string and passed through `sanitize_html` before being marked safe. Nested elements are preserved in document order (the parser keeps a `nodes: Vec<Node>` sequence so mixed content like `text <code>x</code> text` round-trips correctly). Disallowed tags and attributes are stripped by the sanitizer.

## Pages compatibility model

`[content] model = "pages"` uses `content/*.xml` per-page files, validated against the built-in `schemas/pages.rng`:

    <page layout="default.html" slug="about">
      <meta><title>About</title></meta>
      <body><markdown>## About</markdown></body>
    </page>

`<body>` contains `<markdown>` or `<html>`. `<html>` fragments allow arbitrary well-formed XML nested content; the sanitizer decides which tags survive. This model predates the structured model and is preserved for compatibility. It uses the same XML safety checks (DTD rejection, size/depth limits) and the same `sanitize_html` boundary.

## Known limitations

- `xroutrz serve` validates the requested path before opening it — a TOCTOU race if the file is replaced with a symlink between the check and the read. Relevant only for the local dev server.
- `asset_fingerprint` renames files (`style.css` → `style-<hash>.css`) but does not rewrite references inside templates or content. To use fingerprinted assets, reference the fingerprinted name explicitly.
- `syntax_highlight` is a declared flag but not implemented; setting it to `true` fails the build rather than silently ignoring the flag.
- Minijinja's default HTML autoescape emits `&#x27;` for `'` and `&#x2f;` for `/` in rendered text. Both decode to the same characters in every browser and do not affect CSS selectors or JS queries. The engine does not override the autoescape function because doing so requires manual escaping at every renderer insertion point, and a missed point is an XSS vulnerability.
- The structured model's `raw-html` and `pages` model's `<html>` fragments allow nested elements; the structured model's other elements are text-only (with the exception of `table`, `list`, `card-grid`, `home-grid`, `home-columns`, `empty-note`, `entry` which contain child elements). Inline elements (e.g. `<code>` inside `<paragraph>`) are not supported in the structured model except through `raw-html`.

## Tests

    cargo test

The test suite (`tests/security_tests.rs`) covers:
- XML well-formedness, DTD rejection, oversized input, excessive nesting
- RELAX NG schema validation (valid and invalid documents)
- HTML sanitization of scripts, iframes, svg, forms, inline event handlers, javascript: URLs, data: URLs
- Markdown rendering and the markdown→sanitize boundary
- Slug path-traversal rejection and `base_url` injection rejection
- Minification behavior (pre whitespace preservation, attribute preservation, comment removal)
- Feature flag defaults

Run `cargo test` after `cargo build --release`; both should be clean.
