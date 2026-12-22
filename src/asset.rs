use crate::error::{Result, SsgError};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;

pub struct AssetPipeline {
    pub fingerprint: bool,
    pub format_assets: bool,
}

impl AssetPipeline {
    pub fn new(fingerprint: bool, format_assets: bool) -> Self {
        AssetPipeline {
            fingerprint,
            format_assets,
        }
    }

    pub fn process_asset(
        &self,
        source: &Path,
        allowed_root: &Path,
        dest_root: &Path,
    ) -> Result<String> {
        let destination = dest_root.join(
            source
                .file_name()
                .unwrap_or_else(|| std::ffi::OsStr::new("asset")),
        );
        self.process_asset_to(source, allowed_root, &destination)
    }

    /// Process an asset into its final relative destination. Writing directly
    /// to the destination avoids temporary basename collisions when different
    /// asset subdirectories contain files with the same name.
    pub fn process_asset_to(
        &self,
        source: &Path,
        allowed_root: &Path,
        destination: &Path,
    ) -> Result<String> {
        let canonical = source.canonicalize().map_err(|e| {
            SsgError::Asset(format!("Cannot canonicalize {}: {}", source.display(), e))
        })?;
        let canonical_root = allowed_root.canonicalize().map_err(|e| {
            SsgError::Asset(format!(
                "Cannot canonicalize {}: {}",
                allowed_root.display(),
                e
            ))
        })?;

        if !canonical.starts_with(&canonical_root) {
            return Err(SsgError::PathTraversal(format!(
                "Asset {} resolves outside allowed root {}",
                source.display(),
                allowed_root.display()
            )));
        }

        let source_data = fs::read(&canonical)?;
        let data = if self.format_assets {
            crate::render::format::format_asset_bytes(&canonical, &source_data)
                .unwrap_or(source_data)
        } else {
            source_data
        };

        let filename = if self.fingerprint {
            let mut hasher = Sha256::new();
            hasher.update(&data);
            let hash = hex::encode(hasher.finalize());
            let stem = canonical
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("asset");
            let ext = canonical.extension().and_then(|s| s.to_str()).unwrap_or("");
            if ext.is_empty() {
                format!("{}.{}", stem, hash)
            } else {
                format!("{}.{}.{}", stem, hash, ext)
            }
        } else {
            canonical
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("asset")
                .to_string()
        };

        let output = destination.with_file_name(&filename);
        if fs::symlink_metadata(&output).is_ok() {
            return Err(SsgError::Asset(format!(
                "Asset output '{}' already exists; refusing to overwrite generated content or another asset",
                output.display()
            )));
        }
        if let Some(parent) = output.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(output, &data)?;

        Ok(filename)
    }
}

/// Directories whose contents are build metadata or dependencies, not site assets.
pub fn should_skip_asset_directory(name: &std::ffi::OsStr) -> bool {
    matches!(
        name.to_str(),
        Some(".git" | ".hg" | ".svn" | "node_modules" | "target" | ".xroutrz-staging")
    )
}

/// Files that should not silently become public site assets. Ordinary dotfiles
/// such as `.nojekyll` are intentionally preserved.
pub fn should_skip_asset_path(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    matches!(lower.as_str(), ".ds_store" | "thumbs.db" | "desktop.ini")
        || lower == ".env"
        || lower.starts_with(".env.")
        || lower.ends_with(".orig")
        || lower.ends_with(".bak")
        || lower.contains(".bak-")
        || lower.ends_with('~')
        || lower.ends_with(".swp")
        || lower.ends_with(".tmp")
        || lower.ends_with(".log")
        || matches!(
            lower.rsplit('.').next().unwrap_or_default(),
            "pem" | "key" | "p12" | "pfx"
        )
        || matches!(
            lower.as_str(),
            "id_rsa" | "id_ed25519" | "id_ecdsa" | "id_dsa" | "known_hosts" | "authorized_keys"
        )
}

#[cfg(test)]
mod tests {
    use super::{should_skip_asset_directory, should_skip_asset_path};
    use std::ffi::OsStr;
    use std::path::Path;

    #[test]
    fn skips_common_backup_and_secret_files_but_keeps_deployment_dotfiles() {
        for path in [
            ".env",
            ".env.production",
            "style.css.orig",
            "script.js.bak",
            "id_ed25519",
            "private.pem",
            "server.key",
            ".DS_Store",
        ] {
            assert!(should_skip_asset_path(Path::new(path)), "{path}");
        }
        assert!(!should_skip_asset_path(Path::new(".nojekyll")));
        assert!(!should_skip_asset_path(Path::new("CNAME")));
    }

    #[test]
    fn skips_dependency_and_version_control_directories() {
        for name in [".git", ".hg", ".svn", "node_modules", "target"] {
            assert!(should_skip_asset_directory(OsStr::new(name)));
        }
        assert!(!should_skip_asset_directory(OsStr::new(".well-known")));
    }
}
