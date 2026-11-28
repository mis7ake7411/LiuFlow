use super::*;
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir();
        loop {
            let path = root.join(format!(
                "liuflow-custom-dictionary-storage-{}-{}",
                std::process::id(),
                NEXT_ID.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("temporary directory should be created: {error}"),
            }
        }
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn assert_only_target_remains(target: &Path) {
    let entries = fs::read_dir(target.parent().expect("target has a parent"))
        .expect("target parent should be readable")
        .map(|entry| entry.expect("directory entry should be readable").path())
        .collect::<Vec<_>>();
    assert_eq!(entries, [target.to_path_buf()]);
}

#[test]
fn missing_file_snapshot_saves_without_overwriting_a_new_file() {
    let temp = TestDirectory::new();
    let path = temp.path().join("custom.json");
    let mut snapshot = CustomDictionarySnapshot::load(&path)
        .expect("a missing custom dictionary should load as an empty snapshot");
    let contents = r#"{"a":["first"]}"#.as_bytes();

    assert_eq!(snapshot.path(), path);
    assert_eq!(snapshot.original_bytes(), None);

    snapshot
        .save(contents)
        .expect("the missing custom dictionary should be created");

    assert_eq!(fs::read(&path).unwrap(), contents);
    assert_eq!(snapshot.original_bytes(), Some(contents));
    assert_only_target_remains(&path);
}

#[test]
fn existing_file_snapshot_replaces_exact_bytes_and_leaves_no_temporary_file() {
    let temp = TestDirectory::new();
    let path = temp.path().join("custom.json");
    fs::write(&path, br#"{"old":["value"]}"#).unwrap();
    let mut snapshot = CustomDictionarySnapshot::load(&path)
        .expect("an existing custom dictionary should load as an exact byte snapshot");
    let replacement = r#"{"new":["候補"]}"#.as_bytes();

    assert_eq!(
        snapshot.original_bytes(),
        Some(&br#"{"old":["value"]}"#[..])
    );
    snapshot
        .save(replacement)
        .expect("the unchanged custom dictionary should be replaced");

    assert_eq!(fs::read(&path).unwrap(), replacement);
    assert_eq!(snapshot.original_bytes(), Some(replacement));
    assert_only_target_remains(&path);
}

#[test]
fn external_modification_conflict_preserves_external_bytes_and_snapshot() {
    let temp = TestDirectory::new();
    let path = temp.path().join("custom.json");
    let original = br#"{"a":["opened"]}"#;
    let external = br#"{"a":["external edit"]}"#;
    fs::write(&path, original).unwrap();
    let mut snapshot = CustomDictionarySnapshot::load(&path).unwrap();
    fs::write(&path, external).unwrap();

    let error = snapshot
        .save(br#"{"a":["editor edit"]}"#)
        .expect_err("saving must detect bytes changed since the snapshot was loaded");

    assert!(matches!(
        &error,
        CustomDictionaryStorageError::Conflict { .. }
    ));
    assert_eq!(fs::read(&path).unwrap(), external);
    assert_eq!(snapshot.original_bytes(), Some(&original[..]));
    assert_only_target_remains(&path);
}

#[test]
fn deleted_file_conflict_does_not_recreate_the_target() {
    let temp = TestDirectory::new();
    let path = temp.path().join("custom.json");
    fs::write(&path, br#"{"a":["opened"]}"#).unwrap();
    let mut snapshot = CustomDictionarySnapshot::load(&path).unwrap();
    fs::remove_file(&path).unwrap();

    let error = snapshot
        .save(br#"{"a":["editor edit"]}"#)
        .expect_err("saving must detect that the snapshotted file was deleted");

    assert!(matches!(
        &error,
        CustomDictionaryStorageError::Conflict { .. }
    ));
    assert!(!path.exists());
    assert_eq!(snapshot.original_bytes(), Some(&br#"{"a":["opened"]}"#[..]));
    assert!(fs::read_dir(temp.path()).unwrap().next().is_none());
}

#[test]
fn newly_created_file_conflict_does_not_overwrite_the_new_target() {
    let temp = TestDirectory::new();
    let path = temp.path().join("custom.json");
    let mut snapshot = CustomDictionarySnapshot::load(&path).unwrap();
    let external = br#"{"a":["created elsewhere"]}"#;
    fs::write(&path, external).unwrap();

    let error = snapshot
        .save(br#"{"a":["editor edit"]}"#)
        .expect_err("saving an absent-file snapshot must detect a newly created file");

    assert!(matches!(
        &error,
        CustomDictionaryStorageError::Conflict { .. }
    ));
    assert_eq!(fs::read(&path).unwrap(), external);
    assert_eq!(snapshot.original_bytes(), None);
    assert_only_target_remains(&path);
}

#[test]
fn unicode_and_space_path_is_saved_using_the_original_windows_path() {
    let temp = TestDirectory::new();
    let directory = temp.path().join("自定詞庫 files");
    fs::create_dir(&directory).unwrap();
    let path = directory.join("使用者詞典.json");
    let mut snapshot = CustomDictionarySnapshot::load(&path).unwrap();
    let contents = r#"{"字碼":["繁體候選"]}"#.as_bytes();

    snapshot
        .save(contents)
        .expect("Unicode path components should be passed to Windows without lossy conversion");

    assert_eq!(fs::read(&path).unwrap(), contents);
    assert_only_target_remains(&path);
}

#[test]
fn temporary_file_creation_failure_reports_the_path_without_creating_the_target() {
    let temp = TestDirectory::new();
    let directory = temp.path().join("removed-after-load");
    fs::create_dir(&directory).unwrap();
    let path = directory.join("custom.json");
    let mut snapshot = CustomDictionarySnapshot::load(&path).unwrap();
    fs::remove_dir(&directory).unwrap();

    let error = snapshot
        .save(br#"{"a":["value"]}"#)
        .expect_err("saving should report an error when its parent directory disappears");

    assert!(matches!(
        &error,
        CustomDictionaryStorageError::Io {
            operation: "create temporary file",
            ..
        }
    ));
    assert!(error.to_string().contains("custom.json"));
    assert!(!directory.exists());
    assert_eq!(snapshot.original_bytes(), None);
}

#[test]
fn unreadable_snapshot_is_an_error_instead_of_an_empty_file_snapshot() {
    let temp = TestDirectory::new();
    let path = temp.path().join("custom.json");
    fs::create_dir(&path).unwrap();

    let error = CustomDictionarySnapshot::load(&path)
        .expect_err("a directory at the file path must not be treated as an absent file");

    assert!(matches!(
        &error,
        CustomDictionaryStorageError::Io {
            operation: "read",
            ..
        }
    ));
    assert!(path.is_dir());
}
