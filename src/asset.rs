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
            let hash_short = &hash[..8];

            let stem = canonical
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("asset");
            let ext = canonical.extension().and_then(|s| s.to_str()).unwrap_or("");

            if ext.is_empty() {
                format!("{}-{}", stem, hash_short)
            } else {
                format!("{}-{}.{}", stem, hash_short, ext)
            }
        } else {
            canonical
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("asset")
                .to_string()
        };

        let dest = dest_root.join(&filename);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&dest, &data)?;

        Ok(filename)
    }
}
