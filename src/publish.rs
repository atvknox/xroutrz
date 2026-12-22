use crate::error::{Result, SsgError};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

pub struct Publisher {
    staging_dir: PathBuf,
    final_dir: PathBuf,
}

impl Publisher {
    pub fn new(project_root: &Path) -> Result<Self> {
        let staging = project_root.join(".xroutrz-staging");
        let final_dir = project_root.join("dist");

        // Recover the previous site if a prior process stopped between the
        // two publication renames. If both dist/ and dist.backup exist,
        // dist/ remains authoritative (the backup may be stale cleanup).
        let backup = final_dir.with_extension("backup");
        if !path_exists(&final_dir) && path_exists(&backup) {
            fs::rename(&backup, &final_dir)?;
            sync_parent(&final_dir)?;
        }

        if path_exists(&staging) {
            remove_path(&staging)?;
            sync_parent(&staging)?;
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
        let mut entries = Vec::new();
        for entry in fs::read_dir(&self.staging_dir)? {
            entries.push(entry?);
        }
        if entries.is_empty() {
            return Err(SsgError::Config(
                "Staging directory is empty, refusing to publish".into(),
            ));
        }

        // Flush file contents and directory entries in staging before making
        // the new tree visible. This is best-effort durability, not a promise
        // against power loss on every filesystem or operating system.
        sync_tree(&self.staging_dir)?;
        sync_parent(&self.staging_dir)?;

        let backup = self.final_dir.with_extension("backup");
        let had_previous_site = path_exists(&self.final_dir);

        if had_previous_site {
            if path_exists(&backup) {
                remove_path(&backup)?;
                sync_parent(&backup)?;
            }
            fs::rename(&self.final_dir, &backup)?;

            // If persisting the first rename fails, put the old site back.
            if let Err(error) = sync_parent(&self.final_dir) {
                match fs::rename(&backup, &self.final_dir) {
                    Ok(()) => {
                        let _ = sync_parent(&self.final_dir);
                        return Err(SsgError::Io(error));
                    }
                    Err(restore_error) => {
                        return Err(SsgError::Config(format!(
                            "Could not sync the dist backup rename ({error}) or restore the previous site ({restore_error}); the previous site remains at '{}'",
                            backup.display()
                        )));
                    }
                }
            }
        }

        if let Err(error) = fs::rename(&self.staging_dir, &self.final_dir) {
            if had_previous_site {
                if let Err(restore_error) = fs::rename(&backup, &self.final_dir) {
                    return Err(SsgError::Config(format!(
                        "Publishing failed ({error}) and restoring the previous site failed ({restore_error}); the previous site remains at '{}'",
                        backup.display()
                    )));
                }
                sync_parent(&self.final_dir)?;
            }
            return Err(SsgError::Io(error));
        }

        // The new dist/ is now visible. If directory syncing is unavailable,
        // keep the old backup rather than deleting the last known-good copy.
        if let Err(error) = sync_parent(&self.final_dir) {
            eprintln!(
                "warning: new dist/ was published, but its parent directory could not be synced: {error}"
            );
            if had_previous_site {
                eprintln!(
                    "warning: previous site retained at '{}' for manual recovery",
                    backup.display()
                );
            }
            return Ok(());
        }

        if path_exists(&backup) {
            if let Err(error) = remove_path(&backup) {
                eprintln!(
                    "warning: new dist/ was published, but stale backup '{}' could not be removed: {error}",
                    backup.display()
                );
                return Ok(());
            }
            if let Err(error) = sync_parent(&self.final_dir) {
                eprintln!(
                    "warning: dist/ was published, but backup cleanup could not be synced: {error}"
                );
            }
        }

        Ok(())
    }
}

fn path_exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn remove_path(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

fn sync_tree(root: &Path) -> io::Result<()> {
    let mut directories = Vec::new();
    for entry in walkdir::WalkDir::new(root).follow_links(false) {
        let entry = entry.map_err(io::Error::other)?;
        let path = entry.path();
        if entry.file_type().is_file() {
            File::open(path)?.sync_all()?;
        } else if entry.file_type().is_dir() {
            directories.push(path.to_path_buf());
        } else if entry.file_type().is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("staging tree contains a symbolic link: {}", path.display()),
            ));
        }
    }
    directories.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    for directory in directories {
        sync_directory(&directory)?;
    }
    Ok(())
}

fn sync_parent(path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        sync_directory(parent)?;
    }
    Ok(())
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

#[cfg(not(unix))]
fn sync_directory(_path: &Path) -> io::Result<()> {
    // Standard-library directory fsync is not portable across platforms.
    Ok(())
}
