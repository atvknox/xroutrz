# Xroutrz

An XML-first static site generator written in Rust (v0.1.0, early-stage).

You write content as XML. A theme supplies a RELAX NG schema, a skeleton and HTML component templates. Xroutrz validates your XML against the schema, sanitizes anything that becomes raw HTML, renders it through the theme, and publishes the result to `dist/`.

> **Status:** early software. The security measures below are implemented and covered by the tests listed in [Tests](#tests), but the project has not had an independent security review. On 2026-12-20, `cargo clippy --all-targets -- -D warnings` and `cargo test` (40 tests) were clean, and `cargo audit` reported no advisories for the 166 locked crates (RustSec database of 1,663 advisories). Re-run these yourself; new advisories appear over time. A documented security model is not a verified one: the tests show that specific cases work, not that the whole implementation is secure. See [Known limitations](#known-limitations) before using it with untrusted authors.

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
- **Feature flags** in `xroutrz.toml` gate their outputs (see [Configuration](#configuration)). `syntax_highlight` is declared but not implemented, so setting it to `true` fails the build.
- **Publishing** is staged. A build writes to `.xroutrz-staging/`, and a non-empty staging directory is moved to `dist/` after the previous `dist/` is renamed to `dist.backup`. If the final rename fails, the backup is restored. A *failed* build never touches `dist/`. If the process is killed after `dist/` was moved to `dist.backup` but before the new build was moved into place, the next `build` (or `serve`) restores `dist/` from `dist.backup` automatically before doing anything else.

## Commands

    xroutrz init [path] [--theme <name>]     Create a new project from a theme (default path ".", default theme "default")
    xroutrz validate [--project <dir>]       Validate content against the active theme's schema
    xroutrz build [--project <dir>]          Build the site to dist/
    xroutrz serve [--project <dir>] [--port] Build, serve dist/, and rebuild when content, themes or schemas change (default port 8080)
    xroutrz clean [--project <dir>]          Remove dist/, .xroutrz-staging/ and any leftover dist.backup

`--project` defaults to the current directory. `serve` refuses to start when `dev_server = false`.

`init` copies `themes/<name>/` into the new project and generates `content/content.xml` from the theme's `content.skeleton.xml`. The theme directory is searched for next to the binary, in the working directory, and in `$XROUTRZ_THEMES_DIR` (the legacy `$SSG_THEMES_DIR` is also accepted).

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
    html_minify = true
    rss = false
    sitemap = false
    search_index = false
    syntax_highlight = false # not implemented; true fails the build
    asset_fingerprint = false
    dev_server = true

    [theme]
    name = "default"

- `routing` and `[content] model` are independent, and all four combinations are implemented. Automated tests do not yet check the rendered output of each combination (see [Tests](#tests)).
- `base_url` must start with `http://` or `https://` and must not contain `"`, `'`, `<`, `>`, `&` or whitespace. Anything else is rejected at load time.
- `author` appears in `<meta name="author">` and in the default theme's footer.
- `html_minify` applies to both content models. `sitemap` (`sitemap.xml`), `rss` (`rss.xml`) and `search_index` (`search-index.json`) are currently generated only by the `pages` model; with `model = "structured"` these three flags have no effect and no such files are produced. `markdown` is likewise only used by the `pages` model.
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
    version = "0.2.0"
    description = "..."
    content_schema = "content.rng"
    content_skeleton = "content.skeleton.xml"
    supported_sections = ["home", "about", ...]

Theme loading rejects a missing `theme.toml` and schema references that traverse outside the theme directory.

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

- `<section name="X">`: `X` must be in the theme's `supported_sections`. Unknown names are rejected with a readable error. Note that the schema is validated first, so a schema error can appear before the section-name error.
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

`<body>` holds `<markdown>` or `<html>`. Markdown is rendered and then sanitized; `<html>` fragments are sanitized. Slugs must be a single path segment (no `/`, `\`, `..` or NUL). This model uses the same XML safety limits and the same sanitizer as the structured model.

## What is marked safe

Values passed to minijinja with `from_safe_string` skip autoescaping. In this version they are:

| Value | Source |
|---|---|
| Page and section bodies, `content`, `slot`, `raw` | Output of the sanitizer or of engine-rendered templates |
| `canonical`, nav `url` | Built from the validated `base_url` and slug |
| `canonical` (pages model) | The page's `<meta><canonical>` if present. It is validated when the page is parsed: it must be empty, an `http(s)://` URL, or a root-relative path (`/about/`). Protocol-relative values starting with `//` are rejected, as is anything with quotes, `<`, `>`, `&`, backslash, whitespace or control characters. Anything else fails the build. Surrounding whitespace is trimmed. |

## Known limitations

- **Publish is not power-loss-safe.** Process crashes and failed renames are handled (see [Design](#design)). Power loss or a filesystem that does not make renames durable can still leave `dist/` or `dist.backup` in an inconsistent state. Deploy from a copy if downtime matters.
- **Themes are trusted input.** Sanitization applies to content, not to themes. A theme's layouts and component templates are not sandboxed. They control the generated HTML and can render values without escaping them (for example with the `safe` filter), and the theme's JavaScript and other assets are copied to `dist/` and run in visitors' browsers. Only use themes you have read or trust.
- **`canonical` is checked by character rules, not parsed as a URL.** The checks prevent breaking out of an HTML attribute and reject `javascript:`, `data:` and `//` values, but they do not verify that an absolute URL has a valid host. Parsing it with a URL library would be a reasonable hardening step; if added, validate the parsed scheme and host, not just that parsing succeeds.
- **No build isolation.** Xroutrz does not run builds in a sandbox. It reads and writes with the permissions of the user running it. Theme, asset and template loading have path-traversal checks, but treat those as defense in depth, not isolation. Do not run it against projects or themes from untrusted sources, and never with elevated privileges.
- **Stray theme files are published.** Everything in `themes/<name>/assets/` is copied verbatim into `dist/`, including leftover files such as `*.orig` and `*.bak-layout`. Delete them from the theme before deploying.
- **Sanitizer strictness.** `id` is allowed on every tag, which permits DOM clobbering by content authors. The post-sanitization string check scans plain text too, so content that merely mentions `onclick=` or `style=` (for example in a code sample) fails the build.
- **Dev server.** `xroutrz serve` checks the requested path against `dist/` before opening it, so a file swapped for a symlink between the check and the read could be served. This matters only for the local dev server; do not expose it publicly.
- **Fingerprinting** renames files but does not update references.
- **`syntax_highlight`** is not implemented and fails the build when enabled.
- **Escaping style.** minijinja emits `&#x27;` for `'` and `&#x2f;` for `/`. Browsers decode both identically. The engine does not override the escape function, because that would require manual escaping at every insertion point.
- **Inline elements.** Structured elements are text-only except for the container elements (`table`, `list`, `card-grid`, `home-grid`, `home-columns`, `empty-note`, `entry`). Use `<raw-html>` for inline markup such as `<code>`.

## Tests

    cargo test

There are three test files.

`tests/security_tests.rs` covers:

- XML well-formedness, DTD rejection, oversized input, excessive nesting
- Schema validation (valid and invalid pages)
- Sanitization of scripts, iframes, svg, forms, event handlers and `javascript:` URLs
- The markdown-to-sanitizer boundary and `rel` on links
- Slug path-traversal rejection and `base_url` injection rejection
- Pages-model `<canonical>` rejection of attribute-breaking and non-http(s) values, and acceptance of valid ones
- Minification (pre whitespace, attribute values, comments)
- Feature-flag defaults

`tests/publish_tests.rs` covers:

- Publishing replaces `dist/` and leaves no backup or staging directory
- An empty build is refused and the existing `dist/` is kept
- Restoring `dist/` from `dist.backup` after an interrupted publish, and not touching the backup when `dist/` exists
- `clean` removing `dist/`, staging and backup

`tests/structured_tests.rs` covers:

- Structured parsing and unknown-section rejection
- Empty-title rejection
- `enabled="false"` on sections and elements
- Field and slot rendering
- `raw-html` sanitization with nested elements
- Theme loading (missing `theme.toml`, schema path traversal)

**Not covered by tests:** restoring the backup when the final rename itself fails, routing-mode output, feature flags producing or omitting outputs, `syntax_highlight` failing the build, `init` and theme lookup, and the dev server's path check. Treat these as unverified until tests exist.
