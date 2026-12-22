use std::fs;
use std::path::PathBuf;
use xroutrz::publish::Publisher;

/// Fresh, unique temp project directory for one test.
fn project(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("xroutrz_publish_{}_{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn test_publish_replaces_dist_and_removes_backup() {
    let root = project("replace");
    fs::create_dir_all(root.join("dist")).unwrap();
    fs::write(root.join("dist/index.html"), "old").unwrap();

    let publisher = Publisher::new(&root).unwrap();
    fs::write(publisher.staging_path().join("index.html"), "new").unwrap();
    publisher.publish().unwrap();

    assert_eq!(
        fs::read_to_string(root.join("dist/index.html")).unwrap(),
        "new"
    );
    assert!(
        !root.join("dist.backup").exists(),
        "backup must be cleaned up"
    );
    assert!(
        !root.join(".xroutrz-staging").exists(),
        "staging must be gone after publish"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_publish_refuses_empty_staging_and_keeps_dist() {
    let root = project("empty");
    fs::create_dir_all(root.join("dist")).unwrap();
    fs::write(root.join("dist/index.html"), "old").unwrap();

    let publisher = Publisher::new(&root).unwrap();
    assert!(
        publisher.publish().is_err(),
        "empty staging must be refused"
    );

    assert_eq!(
        fs::read_to_string(root.join("dist/index.html")).unwrap(),
        "old",
        "existing dist must be untouched"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_new_restores_dist_after_interrupted_publish() {
    // Simulates a crash between "dist -> dist.backup" and "staging -> dist".
    let root = project("recover");
    fs::create_dir_all(root.join("dist.backup")).unwrap();
    fs::write(root.join("dist.backup/index.html"), "previous site").unwrap();
    assert!(!root.join("dist").exists());

    let _publisher = Publisher::new(&root).unwrap();

    assert_eq!(
        fs::read_to_string(root.join("dist/index.html")).unwrap(),
        "previous site"
    );
    assert!(!root.join("dist.backup").exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_new_does_not_touch_backup_when_dist_exists() {
    // If both exist, dist is authoritative; the backup is left for publish()
    // to replace and must not overwrite dist.
    let root = project("both");
    fs::create_dir_all(root.join("dist")).unwrap();
    fs::write(root.join("dist/index.html"), "current").unwrap();
    fs::create_dir_all(root.join("dist.backup")).unwrap();
    fs::write(root.join("dist.backup/index.html"), "stale").unwrap();

    let _publisher = Publisher::new(&root).unwrap();

    assert_eq!(
        fs::read_to_string(root.join("dist/index.html")).unwrap(),
        "current"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_clean_removes_dist_staging_and_backup() {
    let root = project("clean");
    for d in ["dist", ".xroutrz-staging", "dist.backup"] {
        fs::create_dir_all(root.join(d)).unwrap();
        fs::write(root.join(d).join("f.txt"), "x").unwrap();
    }

    xroutrz::cmd_clean(&root).unwrap();

    for d in ["dist", ".xroutrz-staging", "dist.backup"] {
        assert!(!root.join(d).exists(), "{} should be removed", d);
    }
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn test_publish_rejects_symlinks_in_staging_tree() {
    use std::os::unix::fs::symlink;

    let root = project("symlink");
    let outside = root.join("outside-secret.txt");
    fs::write(&outside, "not public").unwrap();

    let publisher = Publisher::new(&root).unwrap();
    symlink(&outside, publisher.staging_path().join("leak.txt")).unwrap();

    assert!(publisher.publish().is_err());
    assert!(!root.join("dist").exists());
    let _ = fs::remove_dir_all(&root);
}
