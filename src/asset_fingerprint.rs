//! Post-copy asset fingerprinting and browser Subresource Integrity metadata.
//!
//! This pass runs after templates, theme assets, static files and generated
//! media have been written to the staging tree. Original paths are retained
//! as compatibility aliases; generated HTML and CSS are rewritten to use the
//! fingerprinted copies where the reference is understood.

use crate::error::{Result, SsgError};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use url::Url;

#[derive(Clone, Debug)]
struct Fingerprint {
    output: String,
    integrity: String,
}

struct CssFingerprintContext<'a> {
    root: &'a Path,
    css_paths: &'a HashMap<String, PathBuf>,
    fingerprints: &'a mut HashMap<String, Fingerprint>,
    active_css: HashSet<String>,
    warned_cycles: HashSet<String>,
    site_prefix: &'a str,
    base_url: &'a str,
}

/// Fingerprint publishable assets after every source has been copied and
/// formatted. Original paths are retained as compatibility aliases, which
/// keeps relative CSS imports and JavaScript module imports working unless a
/// template explicitly points at the fingerprinted URL.
pub fn fingerprint_output_tree(root: &Path, base_url: &str) -> Result<()> {
    let site_prefix = site_path_prefix(base_url);
    let mut files: Vec<PathBuf> = walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .map(|entry| {
            entry.map_err(|error| SsgError::Asset(format!("Cannot scan output assets: {}", error)))
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| entry.into_path())
        .collect();
    files.sort();
    files.retain(|path| !is_already_fingerprinted(path));

    let mut fingerprints: HashMap<String, Fingerprint> = HashMap::new();

    // Fingerprint non-CSS resources first. Stylesheets can then rewrite their
    // URL references to stable, content-addressed resource names.
    for path in &files {
        if !is_fingerprintable(path) || is_css(path) {
            continue;
        }
        let relative = relative_key(root, path)?;
        let bytes = fs::read(path)?;
        let digest = Sha256::digest(&bytes);
        let output = fingerprint_output_path(&relative, &hex::encode(digest));
        write_fingerprinted_copy(root, &output, &bytes)?;
        let _ = fingerprints.insert(
            relative,
            Fingerprint {
                output,
                integrity: format!("sha256-{}", base64_encode(&digest)),
            },
        );
    }

    // Build a lookup of original CSS aliases. Process imports recursively so
    // an importing stylesheet can refer to the final fingerprint of its
    // dependencies. Cyclic imports retain the original alias on the cycle edge.
    let mut css_paths = HashMap::new();
    let mut css_keys = Vec::new();
    for path in &files {
        if is_css(path) {
            let key = relative_key(root, path)?;
            css_keys.push(key.clone());
            let _ = css_paths.insert(key, path.clone());
        }
    }

    {
        let mut css_context = CssFingerprintContext {
            root,
            css_paths: &css_paths,
            fingerprints: &mut fingerprints,
            active_css: HashSet::new(),
            warned_cycles: HashSet::new(),
            site_prefix: &site_prefix,
            base_url,
        };

        for key in &css_keys {
            fingerprint_css_recursive(&mut css_context, key)?;
        }
    }

    rewrite_media_manifest(root, &fingerprints)?;

    // Rewrite generated HTML only after the complete asset map is available.
    for path in &files {
        if !is_html(path) {
            continue;
        }
        let relative = relative_key(root, path)?;
        let source = fs::read_to_string(path).map_err(|error| {
            SsgError::Asset(format!("Cannot read HTML {}: {}", path.display(), error))
        })?;
        let rewritten = rewrite_html(&source, &relative, &fingerprints, &site_prefix, base_url);
        let rewritten = inject_integrity_failure_fallback(&rewritten);
        fs::write(path, rewritten)?;
    }

    Ok(())
}

const INTEGRITY_FAILURE_FALLBACK: &str = r###"<script data-xroutrz-integrity-fallback>
(() => {
    'use strict';

    let displayed = false;

    function isProtectedResource(resource) {
        if (!(resource instanceof Element) || !resource.hasAttribute('integrity')) {
            return false;
        }

        if (resource instanceof HTMLScriptElement) {
            return resource.hasAttribute('src');
        }

        if (!(resource instanceof HTMLLinkElement) || !resource.hasAttribute('href')) {
            return false;
        }

        const relations = resource.relList;
        const preloadType = resource.as.toLowerCase();
        return relations.contains('stylesheet')
            || relations.contains('modulepreload')
            || (relations.contains('preload')
                && (preloadType === 'script' || preloadType === 'style'));
    }

    function showFailure(resource) {
        if (displayed) return;
        displayed = true;

        const host = document.createElement('div');
        host.id = 'xroutrz-integrity-failure';

        const shadow = host.attachShadow({ mode: 'open' });
        const style = document.createElement('style');
        style.textContent = `
            :host {
                all: initial;
                position: fixed;
                inset: 0;
                z-index: 2147483647;
                display: block;
                color-scheme: dark;
            }
            *, *::before, *::after { box-sizing: border-box; }
            .backdrop {
                width: 100%;
                min-height: 100vh;
                min-height: 100dvh;
                display: grid;
                place-items: center;
                padding: 24px;
                overflow: auto;
                background: #050505;
                color: #ededed;
                font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
            }
            .panel {
                width: min(100%, 640px);
                padding: clamp(24px, 5vw, 40px);
                border: 1px solid #555;
                border-radius: 10px;
                background: #0b0b0b;
                box-shadow: 0 24px 80px rgb(0 0 0 / 55%);
            }
            .status {
                margin: 0 0 12px;
                color: #ff7777;
                font-size: 12px;
                font-weight: 700;
                letter-spacing: .12em;
            }
            h1 {
                margin: 0 0 18px;
                color: #fff;
                font-size: clamp(24px, 5vw, 34px);
                line-height: 1.15;
                overflow-wrap: anywhere;
            }
            p {
                margin: 0 0 14px;
                color: #c8c8c8;
                font-size: 14px;
                line-height: 1.7;
            }
            .resource {
                display: block;
                margin: 18px 0;
                padding: 12px;
                overflow-wrap: anywhere;
                border: 1px solid #333;
                border-radius: 6px;
                background: #111;
                color: #ddd;
                font-size: 12px;
            }
            button {
                margin-top: 8px;
                padding: 10px 16px;
                border: 1px solid #888;
                border-radius: 5px;
                background: #eee;
                color: #090909;
                font: inherit;
                font-size: 13px;
                font-weight: 700;
                cursor: pointer;
            }
            button:hover { background: #fff; }
            button:focus-visible { outline: 2px solid #fff; outline-offset: 4px; }
        `;

        const backdrop = document.createElement('div');
        backdrop.className = 'backdrop';

        const panel = document.createElement('main');
        panel.className = 'panel';
        panel.setAttribute('role', 'alert');
        panel.setAttribute('aria-labelledby', 'xroutrz-integrity-title');

        const status = document.createElement('p');
        status.className = 'status';
        status.textContent = 'RESOURCE INTEGRITY FAILURE';

        const heading = document.createElement('h1');
        heading.id = 'xroutrz-integrity-title';
        heading.textContent = 'UNTRUSTED RESOURCE';

        const explanation = document.createElement('p');
        explanation.textContent =
            'A protected script or stylesheet failed to load or did not match its expected SHA-256 digest.';


        const resourceLabel = document.createElement('code');
        resourceLabel.className = 'resource';
        let resourceName = resource.getAttribute('src')
            || resource.getAttribute('href')
            || 'Unknown protected resource';
        try {
            const pathname = new URL(resourceName, document.baseURI).pathname;
            resourceName = pathname.split('/').filter(Boolean).pop() || pathname || resourceName;
        } catch {
            // Keep the original attribute value if it is not a valid URL.
        }
        resourceLabel.textContent = resourceName;

        const advice = document.createElement('p');
        advice.textContent =
            'Reload the page. If this keeps happening, contact the site administrator.';

        const reload = document.createElement('button');
        reload.type = 'button';
        reload.textContent = 'Reload page';
        reload.addEventListener('click', () => window.location.reload());

        panel.append(status, heading, explanation, resourceLabel, advice, reload);
        backdrop.append(panel);
        shadow.append(style, backdrop);
        document.documentElement.append(host);
        reload.focus();
    }

    function handleResourceError(event) {
        if (isProtectedResource(event.target)) {
            showFailure(event.target);
        }
    }

    // Resource load errors do not bubble; capture them at the window.
    window.addEventListener('error', handleResourceError, true);
})();
</script>
"###;

fn inject_integrity_failure_fallback(html: &str) -> String {
    if html.contains("data-xroutrz-integrity-fallback") {
        return html.to_string();
    }

    let Some(insertion_point) = find_first_integrity_resource_tag(html) else {
        return html.to_string();
    };

    let mut output = String::with_capacity(html.len() + INTEGRITY_FAILURE_FALLBACK.len());
    output.push_str(&html[..insertion_point]);
    output.push_str(INTEGRITY_FAILURE_FALLBACK);
    output.push_str(&html[insertion_point..]);
    output
}

fn find_first_integrity_resource_tag(html: &str) -> Option<usize> {
    let mut cursor = 0;

    while cursor < html.len() {
        let relative_start = html[cursor..].find('<')?;
        let start = cursor + relative_start;

        if html[start..].starts_with("<!--") {
            let comment_end = html[start + 4..].find("-->")?;
            cursor = start + 4 + comment_end + 3;
            continue;
        }

        let end = find_tag_end(html, start)?;
        let tag = &html[start..=end];
        let Some((name, closing)) = html_tag_name(tag) else {
            cursor = end + 1;
            continue;
        };

        if !closing
            && (name == "script" || name == "link")
            && html_tag_has_attribute(tag, "integrity")
        {
            return Some(start);
        }

        cursor = end + 1;

        // Do not mistake tag-like text inside inline JavaScript or CSS for HTML.
        if !closing && (name == "script" || name == "style") {
            let close_marker = format!("</{}", name);
            let close_offset = find_ascii_case_insensitive(&html[cursor..], &close_marker)?;
            cursor += close_offset;
        }
    }

    None
}

fn html_tag_name(tag: &str) -> Option<(String, bool)> {
    let inside = tag.strip_prefix('<')?.strip_suffix('>')?;
    let trimmed = inside.trim_start();
    if trimmed.is_empty() || trimmed.starts_with('!') || trimmed.starts_with('?') {
        return None;
    }

    let closing = trimmed.starts_with('/');
    let name_start = usize::from(closing);
    let name_end = trimmed[name_start..]
        .find(|character: char| character.is_ascii_whitespace() || matches!(character, '/' | '>'))
        .map(|offset| name_start + offset)
        .unwrap_or(trimmed.len());
    if name_end <= name_start {
        return None;
    }

    Some((trimmed[name_start..name_end].to_ascii_lowercase(), closing))
}

fn html_tag_has_attribute(tag: &str, wanted: &str) -> bool {
    let Some(inside) = tag.get(1..tag.len().saturating_sub(1)) else {
        return false;
    };
    let trimmed = inside.trim_start();
    let bytes = trimmed.as_bytes();
    let Some(name_end) = trimmed
        .find(|character: char| character.is_ascii_whitespace() || matches!(character, '/' | '>'))
    else {
        return false;
    };
    let mut cursor = name_end;

    while cursor < bytes.len() {
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() || bytes[cursor] == b'/' {
            return false;
        }

        let attribute_start = cursor;
        while cursor < bytes.len()
            && !bytes[cursor].is_ascii_whitespace()
            && !matches!(bytes[cursor], b'=' | b'/' | b'>')
        {
            cursor += 1;
        }
        if cursor == attribute_start {
            cursor += 1;
            continue;
        }

        if trimmed[attribute_start..cursor].eq_ignore_ascii_case(wanted) {
            return true;
        }

        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor < bytes.len() && bytes[cursor] == b'=' {
            cursor += 1;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor < bytes.len() && matches!(bytes[cursor], b'\'' | b'"') {
                let quote = bytes[cursor];
                cursor += 1;
                while cursor < bytes.len() && bytes[cursor] != quote {
                    cursor += 1;
                }
                if cursor < bytes.len() {
                    cursor += 1;
                }
            } else {
                while cursor < bytes.len()
                    && !bytes[cursor].is_ascii_whitespace()
                    && bytes[cursor] != b'>'
                {
                    cursor += 1;
                }
            }
        }
    }

    false
}

fn fingerprint_css_recursive(context: &mut CssFingerprintContext<'_>, key: &str) -> Result<()> {
    if context.fingerprints.contains_key(key) {
        return Ok(());
    }

    if !context.active_css.insert(key.to_string()) {
        if context.warned_cycles.insert(key.to_string()) {
            eprintln!(
                "warning: CSS @import cycle reaches '{}'; keeping the original alias for the cyclic reference",
                key
            );
        }
        return Ok(());
    }

    let Some(path) = context.css_paths.get(key).cloned() else {
        let _ = context.active_css.remove(key);
        return Ok(());
    };

    let source = fs::read_to_string(&path).map_err(|error| {
        SsgError::Asset(format!(
            "Cannot read stylesheet {}: {}",
            path.display(),
            error
        ))
    })?;

    for import_url in extract_css_import_urls(&source) {
        let Some((import_key, _, _, _)) =
            resolve_asset_url(&import_url, key, context.site_prefix, context.base_url)
        else {
            continue;
        };

        if context.css_paths.contains_key(&import_key) {
            fingerprint_css_recursive(context, &import_key)?;
        }
    }

    let rewritten = rewrite_css_content(
        &source,
        key,
        context.fingerprints,
        context.site_prefix,
        context.base_url,
    );

    let bytes = rewritten.as_bytes();
    let digest = Sha256::digest(bytes);
    let output = fingerprint_output_path(key, &hex::encode(digest));

    write_fingerprinted_copy(context.root, &output, bytes)?;

    let _ = context.fingerprints.insert(
        key.to_string(),
        Fingerprint {
            output,
            integrity: format!("sha256-{}", base64_encode(&digest)),
        },
    );

    let _ = context.active_css.remove(key);
    Ok(())
}
fn is_fingerprintable(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "css"
            | "js"
            | "mjs"
            | "cjs"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "avif"
            | "svg"
            | "ico"
            | "woff"
            | "woff2"
            | "ttf"
            | "otf"
            | "eot"
            | "mp4"
            | "webm"
            | "mov"
            | "mp3"
            | "ogg"
            | "wav"
            | "wasm"
            | "pdf"
            | "zip"
            | "tar"
            | "gz"
            | "7z"
            | "rar"
            | "csv"
    )
}

fn is_css(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.eq_ignore_ascii_case("css"))
        .unwrap_or(false)
}

fn is_html(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "html" | "htm"
    )
}

fn relative_key(root: &Path, path: &Path) -> Result<String> {
    let relative = path.strip_prefix(root).map_err(|_| {
        SsgError::Asset(format!("Output path {} is outside staging", path.display()))
    })?;
    Ok(path_to_url(relative))
}

fn path_to_url(path: &Path) -> String {
    path.components()
        .filter_map(|component| match component {
            std::path::Component::Normal(value) => value.to_str(),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn fingerprint_name(path: &Path, digest_hex: &str) -> String {
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("asset");
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("");
    if extension.is_empty() {
        format!("{}.{}", stem, digest_hex)
    } else {
        format!("{}.{}.{}", stem, digest_hex, extension)
    }
}

fn fingerprint_output_path(relative: &str, digest_hex: &str) -> String {
    let path = Path::new(relative);
    let name = fingerprint_name(path, digest_hex);
    match path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        Some(parent) => format!("{}/{}", path_to_url(parent), name),
        None => name,
    }
}

fn write_fingerprinted_copy(root: &Path, relative: &str, bytes: &[u8]) -> Result<()> {
    let destination = root.join(relative);
    match fs::symlink_metadata(&destination) {
        Ok(metadata) => {
            if !metadata.file_type().is_file() {
                return Err(SsgError::Asset(format!(
                    "Fingerprint destination '{}' exists and is not a regular file",
                    destination.display()
                )));
            }
            if fs::read(&destination)? != bytes {
                return Err(SsgError::Asset(format!(
                    "Fingerprint destination '{}' already exists with different contents",
                    destination.display()
                )));
            }
            return Ok(());
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(destination, bytes)?;
    Ok(())
}

fn is_already_fingerprinted(path: &Path) -> bool {
    let Some(stem) = path.file_stem().and_then(|value| value.to_str()) else {
        return false;
    };
    let Some((_, digest)) = stem.rsplit_once('.') else {
        return false;
    };
    digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn site_path_prefix(base_url: &str) -> String {
    let Ok(parsed) = Url::parse(base_url) else {
        return String::new();
    };
    let decoded = percent_decode(parsed.path()).unwrap_or_else(|| parsed.path().to_string());
    let prefix = decoded.trim_end_matches('/');
    if prefix.is_empty() || prefix == "/" {
        String::new()
    } else {
        format!("/{}", prefix.trim_start_matches('/'))
    }
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let a = chunk[0] as u32;
        let b = chunk.get(1).copied().unwrap_or(0) as u32;
        let c = chunk.get(2).copied().unwrap_or(0) as u32;
        let value = (a << 16) | (b << 8) | c;
        output.push(TABLE[((value >> 18) & 0x3f) as usize] as char);
        output.push(TABLE[((value >> 12) & 0x3f) as usize] as char);
        output.push(if chunk.len() > 1 {
            TABLE[((value >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            TABLE[(value & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    output
}

fn resolve_asset_url(
    url: &str,
    from_file: &str,
    site_prefix: &str,
    base_url: &str,
) -> Option<(String, String, bool, Option<String>)> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }

    let suffix_at = trimmed
        .char_indices()
        .find(|(_, character)| matches!(*character, '?' | '#'))
        .map(|(index, _)| index)
        .unwrap_or(trimmed.len());
    let (path_part, suffix) = trimmed.split_at(suffix_at);
    if path_part.is_empty() {
        return None;
    }

    let parsed_base = Url::parse(base_url).ok()?;
    let (url_path, absolute_prefix) = if path_part.starts_with("//") {
        let candidate = Url::parse(&format!("{}:{}", parsed_base.scheme(), path_part)).ok()?;
        if !same_origin(&candidate, &parsed_base)
            || !candidate.username().is_empty()
            || candidate.password().is_some()
        {
            return None;
        }
        let authority = authority_for_url(&candidate, true)?;
        (candidate.path().to_string(), Some(authority))
    } else if path_part
        .get(..7)
        .map(|value| value.eq_ignore_ascii_case("http://"))
        == Some(true)
        || path_part
            .get(..8)
            .map(|value| value.eq_ignore_ascii_case("https://"))
            == Some(true)
    {
        let candidate = Url::parse(path_part).ok()?;
        if !same_origin(&candidate, &parsed_base)
            || !candidate.username().is_empty()
            || candidate.password().is_some()
        {
            return None;
        }
        let authority = authority_for_url(&candidate, false)?;
        (candidate.path().to_string(), Some(authority))
    } else {
        // Do not reinterpret other URI schemes or Windows-style paths as
        // project-relative filenames.
        if path_part.contains(':') || path_part.contains('\\') {
            return None;
        }
        (path_part.to_string(), None)
    };

    let mut decoded_path = percent_decode(&url_path)?;
    if decoded_path.contains('\\') {
        return None;
    }

    let rooted = decoded_path.starts_with('/');
    let had_site_prefix = rooted
        && !site_prefix.is_empty()
        && (decoded_path == site_prefix || decoded_path.starts_with(&format!("{}/", site_prefix)));
    if had_site_prefix {
        decoded_path = decoded_path[site_prefix.len()..].to_string();
    }

    let mut parts: Vec<&str> = if rooted {
        Vec::new()
    } else {
        from_file.split('/').collect::<Vec<_>>()
    };
    if !rooted {
        let _ = parts.pop();
    }
    for part in decoded_path.trim_start_matches('/').split('/') {
        match part {
            "" | "." => {}
            ".." => {
                // Never let a URL normalize above the published output root.
                parts.pop()?;
            }
            value => parts.push(value),
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some((
        parts.join("/"),
        suffix.to_string(),
        had_site_prefix,
        absolute_prefix,
    ))
}

fn same_origin(left: &Url, right: &Url) -> bool {
    left.scheme() == right.scheme()
        && left.host_str() == right.host_str()
        && left.port_or_known_default() == right.port_or_known_default()
}

fn authority_for_url(url: &Url, scheme_relative: bool) -> Option<String> {
    let host = url.host_str()?;
    let port = url
        .port()
        .map(|value| format!(":{}", value))
        .unwrap_or_default();
    if scheme_relative {
        Some(format!("//{}{}", host, port))
    } else {
        Some(format!("{}://{}{}", url.scheme(), host, port))
    }
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = *bytes.get(index + 1)?;
            let low = *bytes.get(index + 2)?;
            let value = (hex_value(high)? << 4) | hex_value(low)?;
            decoded.push(value);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

fn hex_value(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

fn encode_url_path(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            output.push(byte as char);
        } else {
            output.push_str(&format!("%{:02X}", byte));
        }
    }
    output
}

fn url_for_output(
    original_url: &str,
    from_file: &str,
    output: &str,
    suffix: &str,
    site_prefix: &str,
    had_site_prefix: bool,
    absolute_prefix: Option<&str>,
) -> String {
    let rooted = absolute_prefix.is_some() || original_url.trim_start().starts_with('/');
    let new_path = if rooted {
        if had_site_prefix && !site_prefix.is_empty() {
            format!("{}/{}", site_prefix, output)
        } else {
            format!("/{}", output)
        }
    } else {
        let mut from_parts: Vec<&str> = from_file.split('/').collect();
        let _ = from_parts.pop();
        let to_parts: Vec<&str> = output.split('/').collect();
        let common = from_parts
            .iter()
            .zip(to_parts.iter())
            .take_while(|(left, right)| left == right)
            .count();
        let mut relative = vec![".."; from_parts.len().saturating_sub(common)];
        relative.extend(to_parts.iter().skip(common).copied());
        if relative.is_empty() {
            output.to_string()
        } else {
            relative.join("/")
        }
    };
    let encoded_path = encode_url_path(&new_path);
    match absolute_prefix {
        Some(prefix) => format!("{}{}{}", prefix, encoded_path, suffix),
        None => format!("{}{}", encoded_path, suffix),
    }
}

fn rewrite_css_urls(
    css: &str,
    from_file: &str,
    fingerprints: &HashMap<String, Fingerprint>,
    site_prefix: &str,
    base_url: &str,
) -> String {
    let bytes = css.as_bytes();
    let mut output = String::with_capacity(css.len());
    let mut index = 0;
    while index < bytes.len() {
        if index + 1 < bytes.len() && bytes[index] == b'/' && bytes[index + 1] == b'*' {
            let end = css[index + 2..]
                .find("*/")
                .map(|offset| index + 2 + offset + 2)
                .unwrap_or(bytes.len());
            output.push_str(&css[index..end]);
            index = end;
            continue;
        }
        if bytes[index] == b'\'' || bytes[index] == b'"' {
            let quote = bytes[index];
            let start = index;
            index += 1;
            while index < bytes.len() {
                if bytes[index] == b'\\' {
                    index = (index + 2).min(bytes.len());
                } else if bytes[index] == quote {
                    index += 1;
                    break;
                } else {
                    index += 1;
                }
            }
            output.push_str(&css[start..index]);
            continue;
        }
        let url_boundary = index == 0
            || !(bytes[index - 1].is_ascii_alphanumeric()
                || matches!(bytes[index - 1], b'_' | b'-'));
        if url_boundary
            && index + 3 <= bytes.len()
            && bytes[index..index + 3].eq_ignore_ascii_case(b"url")
        {
            let mut open = index + 3;
            while open < bytes.len() && bytes[open].is_ascii_whitespace() {
                open += 1;
            }
            if open < bytes.len() && bytes[open] == b'(' {
                let mut value_start = open + 1;
                while value_start < bytes.len() && bytes[value_start].is_ascii_whitespace() {
                    value_start += 1;
                }
                let quote =
                    if value_start < bytes.len() && matches!(bytes[value_start], b'\'' | b'"') {
                        let quote = bytes[value_start] as char;
                        value_start += 1;
                        Some(quote)
                    } else {
                        None
                    };
                let mut value_end = value_start;
                while value_end < bytes.len() {
                    if let Some(quote) = quote {
                        if bytes[value_end] == quote as u8 {
                            break;
                        }
                    } else if bytes[value_end] == b')' {
                        break;
                    }
                    if bytes[value_end] == b'\\' {
                        value_end = (value_end + 2).min(bytes.len());
                    } else {
                        value_end += 1;
                    }
                }
                let closing_quote = if quote.is_some() && value_end < bytes.len() {
                    value_end + 1
                } else {
                    value_end
                };
                let mut close = closing_quote;
                while close < bytes.len() && bytes[close].is_ascii_whitespace() {
                    close += 1;
                }
                if close < bytes.len() && bytes[close] == b')' {
                    let value = css[value_start..value_end].trim();
                    let replacement = resolve_asset_url(value, from_file, site_prefix, base_url)
                        .and_then(|(key, suffix, had_site_prefix, absolute_prefix)| {
                            fingerprints.get(&key).map(|record| {
                                url_for_output(
                                    value,
                                    from_file,
                                    &record.output,
                                    &suffix,
                                    site_prefix,
                                    had_site_prefix,
                                    absolute_prefix.as_deref(),
                                )
                            })
                        });
                    output.push_str(&css[index..value_start]);
                    output.push_str(replacement.as_deref().unwrap_or(value));
                    output.push_str(&css[value_end..close + 1]);
                    index = close + 1;
                    continue;
                }
            }
        }
        let character = css[index..].chars().next().expect("valid UTF-8 boundary");
        output.push(character);
        index += character.len_utf8();
    }
    output
}

#[derive(Debug, Clone)]
struct CssImportReference {
    value: String,
    value_start: usize,
    value_end: usize,
    direct_string: bool,
}

fn is_css_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
}

fn skip_css_trivia(css: &str, mut index: usize) -> usize {
    let bytes = css.as_bytes();
    loop {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index + 1 < bytes.len() && bytes[index] == b'/' && bytes[index + 1] == b'*' {
            index = css[index + 2..]
                .find("*/")
                .map(|offset| index + 2 + offset + 2)
                .unwrap_or(bytes.len());
        } else {
            return index;
        }
    }
}

fn read_css_quoted_string(css: &str, start: usize) -> Option<(String, usize, usize, usize)> {
    let bytes = css.as_bytes();
    let quote = *bytes.get(start)?;
    if !matches!(quote, b'\'' | b'"') {
        return None;
    }
    let value_start = start + 1;
    let mut cursor = value_start;
    while cursor < bytes.len() {
        if bytes[cursor] == b'\\' {
            cursor = (cursor + 2).min(bytes.len());
        } else if bytes[cursor] == quote {
            return Some((
                css[value_start..cursor].to_string(),
                value_start,
                cursor,
                cursor + 1,
            ));
        } else {
            cursor += 1;
        }
    }
    None
}

fn read_css_url_function(css: &str, start: usize) -> Option<(String, usize, usize, usize)> {
    let bytes = css.as_bytes();
    if start + 3 > bytes.len() || !css[start..start + 3].eq_ignore_ascii_case("url") {
        return None;
    }
    let mut cursor = start + 3;
    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    if cursor >= bytes.len() || bytes[cursor] != b'(' {
        return None;
    }
    cursor += 1;
    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
        cursor += 1;
    }

    if cursor < bytes.len() && matches!(bytes[cursor], b'\'' | b'"') {
        let (value, value_start, value_end, after_quote) = read_css_quoted_string(css, cursor)?;
        cursor = after_quote;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() || bytes[cursor] != b')' {
            return None;
        }
        Some((value, value_start, value_end, cursor + 1))
    } else {
        let value_start = cursor;
        while cursor < bytes.len() {
            if bytes[cursor] == b'\\' {
                cursor = (cursor + 2).min(bytes.len());
            } else if bytes[cursor] == b')' {
                let value_end = css[value_start..cursor].trim_end().len() + value_start;
                let value = css[value_start..value_end].trim().to_string();
                return Some((value, value_start, value_end, cursor + 1));
            } else {
                cursor += 1;
            }
        }
        None
    }
}

fn find_css_import_references(css: &str) -> Vec<CssImportReference> {
    let bytes = css.as_bytes();
    let mut references = Vec::new();
    let mut index = 0;

    while index < bytes.len() {
        if index + 1 < bytes.len() && bytes[index] == b'/' && bytes[index + 1] == b'*' {
            index = skip_css_trivia(css, index);
            continue;
        }
        if matches!(bytes[index], b'\'' | b'"') {
            if let Some((_, _, _, end)) = read_css_quoted_string(css, index) {
                index = end;
                continue;
            }
        }

        let is_import = index + 7 <= bytes.len()
            && css[index..index + 7].eq_ignore_ascii_case("@import")
            && (index == 0 || !is_css_ident_byte(bytes[index - 1]))
            && (index + 7 == bytes.len() || !is_css_ident_byte(bytes[index + 7]));
        if is_import {
            let cursor = skip_css_trivia(css, index + 7);
            if cursor < bytes.len() && matches!(bytes[cursor], b'\'' | b'"') {
                if let Some((value, value_start, value_end, end)) =
                    read_css_quoted_string(css, cursor)
                {
                    references.push(CssImportReference {
                        value,
                        value_start,
                        value_end,
                        direct_string: true,
                    });
                    index = end;
                    continue;
                }
            } else if cursor + 3 <= bytes.len()
                && css[cursor..cursor + 3].eq_ignore_ascii_case("url")
                && (cursor == 0 || !is_css_ident_byte(bytes[cursor - 1]))
            {
                if let Some((value, value_start, value_end, end)) =
                    read_css_url_function(css, cursor)
                {
                    references.push(CssImportReference {
                        value,
                        value_start,
                        value_end,
                        direct_string: false,
                    });
                    index = end;
                    continue;
                }
            }
        }

        let character = css[index..].chars().next().expect("valid UTF-8 boundary");
        index += character.len_utf8();
    }
    references
}

fn extract_css_import_urls(css: &str) -> Vec<String> {
    find_css_import_references(css)
        .into_iter()
        .map(|reference| reference.value)
        .collect()
}

fn rewrite_css_import_strings(
    css: &str,
    from_file: &str,
    fingerprints: &HashMap<String, Fingerprint>,
    site_prefix: &str,
    base_url: &str,
) -> String {
    let references = find_css_import_references(css);
    let mut output = css.to_string();
    for reference in references.into_iter().rev() {
        if !reference.direct_string {
            continue;
        }
        let replacement = resolve_asset_url(&reference.value, from_file, site_prefix, base_url)
            .and_then(|(key, suffix, had_site_prefix, absolute_prefix)| {
                fingerprints.get(&key).map(|record| {
                    url_for_output(
                        &reference.value,
                        from_file,
                        &record.output,
                        &suffix,
                        site_prefix,
                        had_site_prefix,
                        absolute_prefix.as_deref(),
                    )
                })
            });
        if let Some(replacement) = replacement {
            output.replace_range(reference.value_start..reference.value_end, &replacement);
        }
    }
    output
}

fn rewrite_css_content(
    css: &str,
    from_file: &str,
    fingerprints: &HashMap<String, Fingerprint>,
    site_prefix: &str,
    base_url: &str,
) -> String {
    let with_urls = rewrite_css_urls(css, from_file, fingerprints, site_prefix, base_url);
    rewrite_css_import_strings(&with_urls, from_file, fingerprints, site_prefix, base_url)
}

#[derive(Debug)]
struct HtmlAttribute {
    name: String,
    raw: String,
    value: Option<String>,
    changed: bool,
}

fn rewrite_html(
    html: &str,
    from_file: &str,
    fingerprints: &HashMap<String, Fingerprint>,
    site_prefix: &str,
    base_url: &str,
) -> String {
    let mut output = String::with_capacity(html.len());
    let mut index = 0;
    while let Some(offset) = html[index..].find('<') {
        let start = index + offset;
        output.push_str(&html[index..start]);
        if html[start..].starts_with("<!--") {
            if let Some(end) = html[start + 4..].find("-->") {
                let end = start + 4 + end + 3;
                output.push_str(&html[start..end]);
                index = end;
                continue;
            }
        }
        let Some(end) = find_tag_end(html, start) else {
            output.push_str(&html[start..]);
            return output;
        };
        let tag = &html[start..=end];
        let (rewritten_tag, tag_name, is_closing) =
            rewrite_html_tag(tag, from_file, fingerprints, site_prefix, base_url);
        output.push_str(&rewritten_tag);
        index = end + 1;

        if !is_closing
            && (tag_name.eq_ignore_ascii_case("script") || tag_name.eq_ignore_ascii_case("style"))
        {
            let close_marker = format!("</{}", tag_name);
            if let Some(relative_close) = find_ascii_case_insensitive(&html[index..], &close_marker)
            {
                let close_start = index + relative_close;
                let body = &html[index..close_start];
                if tag_name.eq_ignore_ascii_case("style") {
                    output.push_str(&rewrite_css_content(
                        body,
                        from_file,
                        fingerprints,
                        site_prefix,
                        base_url,
                    ));
                } else {
                    output.push_str(body);
                }
                index = close_start;
            } else {
                output.push_str(&html[index..]);
                return output;
            }
        }
    }
    output.push_str(&html[index..]);
    output
}

fn find_tag_end(input: &str, start: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut quote = None;
    for (offset, byte) in bytes.iter().enumerate().skip(start + 1) {
        match (*byte, quote) {
            (b'\'' | b'"', None) => quote = Some(*byte),
            (value, Some(active)) if value == active => quote = None,
            (b'>', None) => return Some(offset),
            _ => {}
        }
    }
    None
}

fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    if needle.len() > haystack.len() {
        return None;
    }
    (0..=haystack.len() - needle.len()).find(|offset| {
        haystack.is_char_boundary(*offset)
            && haystack.is_char_boundary(*offset + needle.len())
            && haystack[*offset..*offset + needle.len()].eq_ignore_ascii_case(needle)
    })
}

fn rewrite_html_tag(
    tag: &str,
    from_file: &str,
    fingerprints: &HashMap<String, Fingerprint>,
    site_prefix: &str,
    base_url: &str,
) -> (String, String, bool) {
    if tag.len() < 3 || !tag.starts_with('<') {
        return (tag.to_string(), String::new(), false);
    }
    let inside = &tag[1..tag.len() - 1];
    let trimmed = inside.trim_start();
    if trimmed.starts_with('!') || trimmed.starts_with('?') {
        return (tag.to_string(), String::new(), false);
    }
    let closing = trimmed.starts_with('/');
    let name_start = if closing { 1 } else { 0 };
    let name_end = trimmed[name_start..]
        .find(|character: char| {
            character.is_ascii_whitespace() || character == '/' || character == '>'
        })
        .map(|offset| name_start + offset)
        .unwrap_or(trimmed.len());
    if name_end <= name_start {
        return (tag.to_string(), String::new(), closing);
    }
    let tag_name = trimmed[name_start..name_end].to_string();
    if closing {
        return (tag.to_string(), tag_name, true);
    }

    let mut attributes = Vec::new();
    let mut cursor = name_end;
    while cursor < trimmed.len() {
        while cursor < trimmed.len() && trimmed.as_bytes()[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= trimmed.len() || trimmed.as_bytes()[cursor] == b'/' {
            break;
        }
        let start = cursor;
        while cursor < trimmed.len()
            && !trimmed.as_bytes()[cursor].is_ascii_whitespace()
            && !matches!(trimmed.as_bytes()[cursor], b'=' | b'/' | b'>')
        {
            cursor += 1;
        }
        if cursor == start {
            cursor += 1;
            continue;
        }
        let name = trimmed[start..cursor].to_string();
        while cursor < trimmed.len() && trimmed.as_bytes()[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let value = if cursor < trimmed.len() && trimmed.as_bytes()[cursor] == b'=' {
            cursor += 1;
            while cursor < trimmed.len() && trimmed.as_bytes()[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor < trimmed.len() && matches!(trimmed.as_bytes()[cursor], b'\'' | b'"') {
                let quote = trimmed.as_bytes()[cursor];
                cursor += 1;
                let value_start = cursor;
                while cursor < trimmed.len() && trimmed.as_bytes()[cursor] != quote {
                    cursor += 1;
                }
                let value = trimmed[value_start..cursor].to_string();
                if cursor < trimmed.len() {
                    cursor += 1;
                }
                Some(value)
            } else {
                let value_start = cursor;
                while cursor < trimmed.len()
                    && !trimmed.as_bytes()[cursor].is_ascii_whitespace()
                    && !(trimmed.as_bytes()[cursor] == b'/' && cursor + 1 == trimmed.len())
                {
                    cursor += 1;
                }
                Some(trimmed[value_start..cursor].to_string())
            }
        } else {
            None
        };
        let raw = trimmed[start..cursor].to_string();
        attributes.push(HtmlAttribute {
            name,
            raw,
            value,
            changed: false,
        });
    }

    let rel_value = attributes
        .iter()
        .find(|attribute| attribute.name.eq_ignore_ascii_case("rel"))
        .and_then(|attribute| attribute.value.as_deref())
        .unwrap_or("");
    let rel_tokens: Vec<&str> = rel_value.split_ascii_whitespace().collect();
    let as_value = attributes
        .iter()
        .find(|attribute| attribute.name.eq_ignore_ascii_case("as"))
        .and_then(|attribute| attribute.value.as_deref())
        .unwrap_or("");
    let link_needs_sri = tag_name.eq_ignore_ascii_case("link")
        && (rel_tokens
            .iter()
            .any(|token| token.eq_ignore_ascii_case("stylesheet"))
            || rel_tokens
                .iter()
                .any(|token| token.eq_ignore_ascii_case("modulepreload"))
            || (rel_tokens
                .iter()
                .any(|token| token.eq_ignore_ascii_case("preload"))
                && (as_value.eq_ignore_ascii_case("script")
                    || as_value.eq_ignore_ascii_case("style"))));
    let mut sri: Option<String> = None;

    for attribute in &mut attributes {
        let name = attribute.name.to_ascii_lowercase();
        let Some(value) = attribute.value.clone() else {
            continue;
        };
        if matches!(name.as_str(), "src" | "href" | "poster") {
            if let Some((key, suffix, had_site_prefix, absolute_prefix)) =
                resolve_asset_url(&value, from_file, site_prefix, base_url)
            {
                if let Some(record) = fingerprints.get(&key) {
                    attribute.value = Some(url_for_output(
                        &value,
                        from_file,
                        &record.output,
                        &suffix,
                        site_prefix,
                        had_site_prefix,
                        absolute_prefix.as_deref(),
                    ));
                    attribute.changed = true;
                    if (tag_name.eq_ignore_ascii_case("script") && name == "src")
                        || (link_needs_sri && name == "href")
                    {
                        sri = Some(record.integrity.clone());
                    }
                }
            }
        } else if name == "srcset" {
            let rewritten = rewrite_srcset(&value, from_file, fingerprints, site_prefix, base_url);
            if rewritten != value {
                attribute.value = Some(rewritten);
                attribute.changed = true;
            }
        } else if name == "style" {
            let rewritten =
                rewrite_css_content(&value, from_file, fingerprints, site_prefix, base_url);
            if rewritten != value {
                attribute.value = Some(rewritten);
                attribute.changed = true;
            }
        }
    }

    if let Some(integrity) = sri {
        set_or_add_attribute(&mut attributes, "integrity", &integrity);
        set_or_add_attribute(&mut attributes, "crossorigin", "anonymous");
    }

    let mut output = String::new();
    output.push('<');
    output.push_str(&tag_name);
    for attribute in attributes {
        output.push(' ');
        if attribute.changed {
            output.push_str(&attribute.name);
            if let Some(value) = attribute.value {
                output.push_str("=\"");
                output.push_str(&escape_attribute(&value));
                output.push('"');
            }
        } else {
            output.push_str(&attribute.raw);
        }
    }
    if trimmed.trim_end().ends_with('/') {
        output.push_str(" />");
    } else {
        output.push('>');
    }
    (output, tag_name, false)
}

fn set_or_add_attribute(attributes: &mut Vec<HtmlAttribute>, name: &str, value: &str) {
    if let Some(attribute) = attributes
        .iter_mut()
        .find(|attribute| attribute.name.eq_ignore_ascii_case(name))
    {
        attribute.value = Some(value.to_string());
        attribute.changed = true;
        return;
    }
    attributes.push(HtmlAttribute {
        name: name.to_string(),
        raw: String::new(),
        value: Some(value.to_string()),
        changed: true,
    });
}

fn escape_attribute(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut index = 0;
    while index < value.len() {
        let character = value[index..].chars().next().expect("valid UTF-8 boundary");
        match character {
            '&' => {
                let rest = &value[index + 1..];
                let entity_end = rest.find(';').filter(|end| {
                    *end <= 12
                        && !rest[..*end].is_empty()
                        && rest[..*end]
                            .chars()
                            .all(|ch| ch.is_ascii_alphanumeric() || ch == '#')
                });
                if let Some(end) = entity_end {
                    output.push_str(&value[index..index + end + 2]);
                    index += end + 2;
                } else {
                    output.push_str("&amp;");
                    index += 1;
                }
            }
            '"' => {
                output.push_str("&quot;");
                index += 1;
            }
            '<' => {
                output.push_str("&lt;");
                index += 1;
            }
            other => {
                output.push(other);
                index += other.len_utf8();
            }
        }
    }
    output
}

fn rewrite_srcset(
    value: &str,
    from_file: &str,
    fingerprints: &HashMap<String, Fingerprint>,
    site_prefix: &str,
    base_url: &str,
) -> String {
    let mut candidates = Vec::new();
    let mut cursor = 0;
    let bytes = value.as_bytes();

    while cursor < bytes.len() {
        while cursor < bytes.len() && (bytes[cursor].is_ascii_whitespace() || bytes[cursor] == b',')
        {
            cursor += 1;
        }
        if cursor >= bytes.len() {
            break;
        }

        let candidate_start = cursor;
        let data_url = value[cursor..].to_ascii_lowercase().starts_with("data:");
        while cursor < bytes.len()
            && !bytes[cursor].is_ascii_whitespace()
            && (data_url || bytes[cursor] != b',')
        {
            cursor += 1;
        }

        let raw_url = &value[candidate_start..cursor];
        // The srcset parsing algorithm treats trailing commas on a data URL
        // token as candidate separators, not part of the data payload.
        let trailing_data_comma = data_url && raw_url.ends_with(',');
        let url = if trailing_data_comma {
            raw_url.trim_end_matches(',')
        } else {
            raw_url
        };

        let rewritten = resolve_asset_url(url, from_file, site_prefix, base_url)
            .and_then(|(key, suffix, had_site_prefix, absolute_prefix)| {
                fingerprints.get(&key).map(|record| {
                    url_for_output(
                        url,
                        from_file,
                        &record.output,
                        &suffix,
                        site_prefix,
                        had_site_prefix,
                        absolute_prefix.as_deref(),
                    )
                })
            })
            .unwrap_or_else(|| url.to_string());

        if trailing_data_comma {
            candidates.push(rewritten);
            continue;
        }

        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let descriptor_start = cursor;
        while cursor < bytes.len() && bytes[cursor] != b',' {
            cursor += 1;
        }
        let descriptor = value[descriptor_start..cursor].trim();
        if descriptor.is_empty() {
            candidates.push(rewritten);
        } else {
            candidates.push(format!("{} {}", rewritten, descriptor));
        }
        if cursor < bytes.len() && bytes[cursor] == b',' {
            cursor += 1;
        }
    }

    candidates.join(", ")
}

fn rewrite_media_manifest(root: &Path, fingerprints: &HashMap<String, Fingerprint>) -> Result<()> {
    let path = root.join("media/manifest.json");
    if !path.is_file() {
        return Ok(());
    }
    let source = fs::read_to_string(&path)?;
    let Ok(mut manifest) = serde_json::from_str::<serde_json::Value>(&source) else {
        // A user-owned media/manifest.json may use a different format. Only
        // rewrite the known Xroutrz array-of-entries manifest shape.
        return Ok(());
    };
    if let Some(entries) = manifest.as_array_mut() {
        for entry in entries {
            let Some(file) = entry.get("file").and_then(serde_json::Value::as_str) else {
                continue;
            };
            let key = format!("media/{}", file.replace('\\', "/"));
            if let Some(record) = fingerprints.get(&key) {
                if let Some(name) = Path::new(&record.output)
                    .file_name()
                    .and_then(|name| name.to_str())
                {
                    entry["file"] = serde_json::Value::String(name.to_string());
                }
            }
        }
    }
    fs::write(
        path,
        serde_json::to_vec_pretty(&manifest).map_err(|error| {
            SsgError::Asset(format!("Cannot serialize media manifest: {}", error))
        })?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{base64_encode, fingerprint_output_tree};
    use sha2::{Digest, Sha256};
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir() -> PathBuf {
        let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("xroutrz-assets-{}-{}", std::process::id(), id));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn sha256_sri_encoding_uses_standard_base64() {
        let digest = Sha256::digest(b"abc");
        assert_eq!(
            base64_encode(&digest),
            "ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0="
        );
    }

    #[test]
    fn fingerprinting_injects_integrity_failure_fallback_before_protected_resources() {
        let root = temp_dir();
        fs::write(root.join("style.css"), "body { color: black; }").unwrap();
        fs::write(root.join("app.js"), "console.log('ok');").unwrap();
        fs::write(
            root.join("index.html"),
            r#"<!doctype html><html><head><meta charset="utf-8"><link rel="stylesheet" href="/style.css"></head><body><script src="/app.js"></script></body></html>"#,
        )
        .unwrap();

        fingerprint_output_tree(&root, "https://example.test/").unwrap();

        let html = fs::read_to_string(root.join("index.html")).unwrap();
        let fallback_position = html.find("data-xroutrz-integrity-fallback").unwrap();
        let stylesheet_position = html.find("<link rel=\"stylesheet\"").unwrap();
        assert!(
            fallback_position < stylesheet_position,
            "fallback listener must execute before the first SRI-protected resource"
        );
        assert!(html.contains("UNTRUSTED RESOURCE"));
        assert!(!html.contains("A failure alone does not prove tampering."));
        assert!(html.contains("window.addEventListener('error', handleResourceError, true)"));
        assert_eq!(html.matches("data-xroutrz-integrity-fallback").count(), 1);

        let html_before_second_pass = html;
        fingerprint_output_tree(&root, "https://example.test/").unwrap();
        let html_after_second_pass = fs::read_to_string(root.join("index.html")).unwrap();
        assert_eq!(html_before_second_pass, html_after_second_pass);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn fingerprinting_does_not_inject_integrity_fallback_without_sri_resources() {
        let root = temp_dir();
        fs::write(
            root.join("index.html"),
            r#"<!doctype html><html><head><title>No protected assets</title></head><body><p>Hello</p></body></html>"#,
        )
        .unwrap();

        fingerprint_output_tree(&root, "https://example.test/").unwrap();

        let html = fs::read_to_string(root.join("index.html")).unwrap();
        assert!(!html.contains("data-xroutrz-integrity-fallback"));

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn fingerprinting_rewrites_html_css_and_adds_sri() {
        let root = temp_dir();
        fs::create_dir_all(root.join("css")).unwrap();
        fs::create_dir_all(root.join("img")).unwrap();
        fs::write(root.join("img/logo.png"), b"image-bytes").unwrap();
        fs::write(
            root.join("css/site.css"),
            "@import url('./theme.css');\nbody { background: url('../img/logo.png'); }",
        )
        .unwrap();
        fs::write(root.join("css/theme.css"), "body { color: black; }").unwrap();
        fs::write(root.join("app.js"), "console.log('ok');").unwrap();
        fs::write(root.join("index.html"), r#"<link rel="stylesheet" href="/css/site.css"><script src="/app.js"></script><img src="/img/logo.png" srcset="/img/logo.png 1x, /img/logo.png?size=2 2x">"#).unwrap();

        fingerprint_output_tree(&root, "https://example.test/").unwrap();

        let html = fs::read_to_string(root.join("index.html")).unwrap();
        let js_bytes = fs::read(root.join("app.js")).unwrap();
        let js_hash = hex::encode(Sha256::digest(&js_bytes));
        assert!(html.contains("site."));
        assert!(html.contains(&format!("app.{}.js", js_hash)));
        assert!(html.contains(&format!(
            "integrity=\"sha256-{}\"",
            base64_encode(&Sha256::digest(&js_bytes))
        )));
        assert!(html.contains("integrity=\"sha256-"));
        assert!(html.contains("crossorigin=\"anonymous\""));

        let css_entry = fs::read_dir(root.join("css"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .find(|entry| {
                entry.file_name().to_string_lossy().starts_with("site.")
                    && entry.file_name().to_string_lossy() != "site.css"
            })
            .unwrap();
        let css_bytes = fs::read(css_entry.path()).unwrap();
        let css_text = String::from_utf8(css_bytes.clone()).unwrap();
        let css_name = css_entry.file_name().to_string_lossy().to_string();
        let css_hash = hex::encode(Sha256::digest(&css_bytes));
        assert!(css_name.contains(&css_hash));
        assert!(html.contains(&format!("/css/{}", css_name)));
        let css_integrity = format!(
            "integrity=\"sha256-{}\"",
            base64_encode(&Sha256::digest(&css_bytes))
        );
        assert!(html.contains(&css_integrity));
        let theme_name = fs::read_dir(root.join("css"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .find(|name| {
                name.starts_with("theme.") && name.ends_with(".css") && name != "theme.css"
            })
            .unwrap();
        assert!(css_text.contains(&format!("@import url('{}')", theme_name)));
        assert!(css_text.contains("logo."));
        let logo_name = fs::read_dir(root.join("img"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .find(|name| name.starts_with("logo.") && name != "logo.png")
            .unwrap();
        assert!(css_text.contains(&logo_name));
        assert!(html.contains(&format!("/img/{}?size=2", logo_name)));
        assert!(
            root.join("css/site.css").is_file(),
            "original alias is retained"
        );
        let html_before_second_pass = html;
        fingerprint_output_tree(&root, "https://example.test/").unwrap();
        let html_after_second_pass = fs::read_to_string(root.join("index.html")).unwrap();
        assert_eq!(html_before_second_pass, html_after_second_pass);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn fingerprinting_rewrites_same_origin_absolute_urls_but_not_external_urls() {
        let root = temp_dir();
        fs::create_dir_all(root.join("styles")).unwrap();
        fs::write(root.join("styles/main.css"), "body { color: black; }").unwrap();
        fs::write(
            root.join("index.html"),
            r#"<link rel="stylesheet" href="https://example.test/preview/styles/main.css"><link rel="stylesheet" href="https://cdn.example.test/main.css">"#,
        )
        .unwrap();

        fingerprint_output_tree(&root, "https://example.test/preview/").unwrap();
        let html = fs::read_to_string(root.join("index.html")).unwrap();
        let fingerprinted = fs::read_dir(root.join("styles"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .find(|name| name.starts_with("main.") && name.ends_with(".css") && name != "main.css")
            .unwrap();

        assert!(html.contains(&format!(
            "https://example.test/preview/styles/{}",
            fingerprinted
        )));
        assert!(html.contains("integrity=\"sha256-"));
        assert!(html.contains("https://cdn.example.test/main.css"));
        assert_eq!(html.matches("integrity=\"").count(), 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn srcset_keeps_data_urls_and_rewrites_local_candidates() {
        let root = temp_dir();
        fs::create_dir_all(root.join("img")).unwrap();
        fs::write(root.join("img/photo.png"), b"photo").unwrap();
        fs::write(
            root.join("index.html"),
            r#"<img srcset="data:image/png;base64,AAAA, /img/photo.png 2x">"#,
        )
        .unwrap();

        fingerprint_output_tree(&root, "https://example.test/").unwrap();
        let html = fs::read_to_string(root.join("index.html")).unwrap();
        assert!(html.contains("data:image/png;base64,AAAA"));
        assert!(html.contains("2x"));
        assert!(!html.contains("/img/photo.png 2x"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn fingerprinting_rewrites_quoted_css_imports_and_breaks_cycles_safely() {
        let root = temp_dir();
        fs::create_dir_all(root.join("css")).unwrap();
        fs::write(
            root.join("css/a.css"),
            "@import \"b.css\" screen;\n.a { color: red; }",
        )
        .unwrap();
        fs::write(
            root.join("css/b.css"),
            "@import url('./a.css');\n.b { color: blue; }",
        )
        .unwrap();
        fs::write(
            root.join("index.html"),
            r#"<link rel="stylesheet" href="/css/a.css">"#,
        )
        .unwrap();

        fingerprint_output_tree(&root, "https://example.test/").unwrap();

        let a_name = fs::read_dir(root.join("css"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .find(|name| name.starts_with("a.") && name.ends_with(".css") && name != "a.css")
            .unwrap();
        let b_name = fs::read_dir(root.join("css"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .find(|name| name.starts_with("b.") && name.ends_with(".css") && name != "b.css")
            .unwrap();
        let a_text = fs::read_to_string(root.join("css").join(&a_name)).unwrap();
        let b_text = fs::read_to_string(root.join("css").join(&b_name)).unwrap();

        assert!(a_text.contains(&format!("@import \"{}\" screen", b_name)));
        // The cycle edge remains on the original alias; the alias is retained.
        assert!(b_text.contains("@import url('./a.css')"));
        assert!(root.join("css/a.css").is_file());
        assert!(root.join("css/b.css").is_file());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn fingerprinting_rewrites_same_origin_absolute_and_protocol_relative_urls() {
        let root = temp_dir();
        fs::create_dir_all(root.join("styles")).unwrap();
        fs::create_dir_all(root.join("fonts")).unwrap();
        fs::write(
            root.join("styles/main.css"),
            "@font-face { src: url(https://example.test/preview/fonts/test.woff2); }",
        )
        .unwrap();
        fs::write(root.join("fonts/test.woff2"), b"font-bytes").unwrap();
        fs::write(
            root.join("index.html"),
            r#"<link rel="stylesheet" href="https://example.test/preview/styles/main.css"><img src="//example.test/preview/fonts/test.woff2"><img src="https://cdn.example.test/fonts/remote.woff2">"#,
        ).unwrap();

        fingerprint_output_tree(&root, "https://example.test/preview/").unwrap();
        let html = fs::read_to_string(root.join("index.html")).unwrap();
        assert!(html.contains("https://example.test/preview/styles/main."));
        assert!(html.contains("//example.test/preview/fonts/test."));
        assert!(html.contains("https://cdn.example.test/fonts/remote.woff2"));

        let css_name = fs::read_dir(root.join("styles"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .find(|name| name.starts_with("main.") && name.ends_with(".css") && name != "main.css")
            .unwrap();
        let css = fs::read_to_string(root.join("styles").join(css_name)).unwrap();
        assert!(css.contains("https://example.test/preview/fonts/test."));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn resolver_rejects_paths_that_escape_the_output_root() {
        use super::resolve_asset_url;
        assert!(resolve_asset_url(
            "../../secret.png",
            "css/main.css",
            "",
            "https://example.test/"
        )
        .is_none());
        assert!(resolve_asset_url(
            "/../../secret.png",
            "index.html",
            "",
            "https://example.test/"
        )
        .is_none());
        assert!(resolve_asset_url(
            "../img/logo.png",
            "css/main.css",
            "",
            "https://example.test/"
        )
        .is_some());
    }

    #[test]
    fn fingerprinting_preserves_base_url_path_prefix() {
        let root = temp_dir();
        fs::create_dir_all(root.join("css")).unwrap();
        fs::write(root.join("css/site.css"), "body { color: black; }").unwrap();
        fs::write(
            root.join("index.html"),
            r#"<link rel="stylesheet" href="/preview/css/site.css">"#,
        )
        .unwrap();

        fingerprint_output_tree(&root, "https://example.test/preview/").unwrap();
        let html = fs::read_to_string(root.join("index.html")).unwrap();
        let hashed = fs::read_dir(root.join("css"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .find(|name| name.starts_with("site.") && name.ends_with(".css") && name != "site.css")
            .unwrap();
        assert!(html.contains(&format!("/preview/css/{}", hashed)));
        assert!(html.contains("integrity=\"sha256-"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn fingerprinting_updates_media_manifest_file_names() {
        let root = temp_dir();
        fs::create_dir_all(root.join("media")).unwrap();
        fs::write(root.join("media/photo.jpg"), b"photo-bytes").unwrap();
        fs::write(
            root.join("media/manifest.json"),
            r#"[{"title":"Photo","file":"photo.jpg","date":"2026-01-01"}]"#,
        )
        .unwrap();
        fingerprint_output_tree(&root, "https://example.test/").unwrap();
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("media/manifest.json")).unwrap()).unwrap();
        let file = manifest[0]["file"].as_str().unwrap();
        assert!(file.starts_with("photo."));
        assert!(file.ends_with(".jpg"));
        assert!(root.join("media").join(file).is_file());
        assert!(root.join("media/photo.jpg").is_file());
        let _ = fs::remove_dir_all(root);
    }
}
