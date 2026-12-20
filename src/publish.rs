use crate::error::{Result, SsgError};
use std::fs;
use std::path::{Path, PathBuf};

pub struct Publisher {
    staging_dir: PathBuf,
    final_dir: PathBuf,
}

impl Publisher {
    pub fn new(project_root: &Path) -> Result<Self> {
        let staging = project_root.join(".xroutrz-staging");
        let final_dir = project_root.join("dist");

        // Crash recovery: publish() renames dist/ to dist.backup before moving
        // the new build into place. If the process died in between, dist/ is
        // missing and the previous site is still in dist.backup, so put it back.
        let backup = final_dir.with_extension("backup");
        if !final_dir.exists() && backup.exists() {
            fs::rename(&backup, &final_dir)?;
        }

        // Clean previous staging
        if staging.exists() {
            fs::remove_dir_all(&staging)?;
        }
        fs::create_dir_all(&staging)?;

        Ok(Publisher {
            staging_dir: staging,
            final_dir,
        })
    }

    pub fn staging_path(&self) -> &Path {
        &self.staging_dir
    }

    pub fn publish(&self) -> Result<()> {
        // Validate staging has content
        let entries: Vec<_> = fs::read_dir(&self.staging_dir)?
            .filter_map(|e| e.ok())
            .collect();

        if entries.is_empty() {
            return Err(SsgError::Config(
                "Staging directory is empty, refusing to publish".into(),
            ));
        }

        // Backup existing dist
        let backup = self.final_dir.with_extension("backup");
        if self.final_dir.exists() {
            if backup.exists() {
                fs::remove_dir_all(&backup)?;
            }
            fs::rename(&self.final_dir, &backup)?;
        }

        // Move staging to final
        match fs::rename(&self.staging_dir, &self.final_dir) {
            Ok(()) => {
                // Clean backup on success
                if backup.exists() {
                    let _ = fs::remove_dir_all(&backup);
                }
                Ok(())
            }
            Err(e) => {
                // Restore backup on failure
                if backup.exists() {
                    let _ = fs::rename(&backup, &self.final_dir);
                }
                Err(SsgError::Io(e))
            }
        }
    }
}
