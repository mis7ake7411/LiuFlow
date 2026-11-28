use super::*;
use std::{
    fs,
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
                "liuflow-custom-dictionary-{}-{}",
                std::process::id(),
                NEXT_ID.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("temporary directory should be created: {error}"),
            }
        }
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn write(&self, path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("test parent directory should be created");
        }
        fs::write(path, contents).expect("test file should be written");
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn base_dictionary() -> &'static str {
    r#"{"chardefs":{"a":["base"]}}"#
}

#[test]
fn missing_custom_json_is_normal_and_does_not_create_a_file() {
    let temp = TestDirectory::new();
    let executable = temp.path().join("liuflow.exe");
    let base_path = temp.path().join("liu.json");
    temp.write(&base_path, base_dictionary());
    let expected_custom_path = custom_dictionary_path(&executable);

    let loaded = load_with_custom_json(&base_path, &executable)
        .expect("a valid base dictionary should load without custom.json");

    assert_eq!(
        loaded.custom_json,
        CustomJsonLoad::Absent {
            path: expected_custom_path.clone()
        }
    );
    assert!(!expected_custom_path.exists());
    assert_eq!(loaded.dictionary.lookup("a").unwrap(), ["base"]);
}

#[test]
fn custom_json_is_loaded_beside_the_executable_even_with_an_override_base_path() {
    let temp = TestDirectory::new();
    let executable = temp.path().join("app").join("liuflow.exe");
    let base_path = temp.path().join("alternate").join("selected.json");
    let executable_custom_path = custom_dictionary_path(&executable);
    let override_custom_path = base_path.with_file_name("custom.json");
    temp.write(&base_path, base_dictionary());
    temp.write(&executable_custom_path, r#"{"a":["extra"],"b":["other"]}"#);
    temp.write(&override_custom_path, r#"{"x":["wrong location"]}"#);

    let loaded = load_with_custom_json(&base_path, &executable)
        .expect("valid base and custom dictionaries should load");

    assert_eq!(
        loaded.custom_json,
        CustomJsonLoad::Loaded {
            path: executable_custom_path
        }
    );
    assert_eq!(loaded.dictionary.lookup("a").unwrap(), ["base", "extra"]);
    assert_eq!(loaded.dictionary.lookup("b").unwrap(), ["other"]);
    assert!(loaded.dictionary.lookup("x").is_none());
}

#[test]
fn malformed_custom_json_is_ignored_and_keeps_the_base_dictionary_usable() {
    let temp = TestDirectory::new();
    let executable = temp.path().join("liuflow.exe");
    let base_path = temp.path().join("liu.json");
    let custom_path = custom_dictionary_path(&executable);
    temp.write(&base_path, base_dictionary());
    temp.write(&custom_path, r#"{"b":["added"],"#);

    let loaded = load_with_custom_json(&base_path, &executable)
        .expect("invalid optional custom JSON must not block startup");

    assert!(matches!(
        loaded.custom_json,
        CustomJsonLoad::Ignored { ref path, ref reason }
            if path == &custom_path && !reason.is_empty()
    ));
    assert_eq!(loaded.dictionary.lookup("a").unwrap(), ["base"]);
    assert!(loaded.dictionary.lookup("b").is_none());
}

#[test]
fn invalid_custom_schema_is_ignored_without_partially_merging_entries() {
    let temp = TestDirectory::new();
    let executable = temp.path().join("liuflow.exe");
    let base_path = temp.path().join("liu.json");
    let custom_path = custom_dictionary_path(&executable);
    temp.write(&base_path, base_dictionary());
    temp.write(&custom_path, r#"{"b":["added"],"z":"not an array"}"#);

    let loaded = load_with_custom_json(&base_path, &executable)
        .expect("invalid optional custom schema must not block startup");

    assert!(matches!(
        loaded.custom_json,
        CustomJsonLoad::Ignored { ref path, ref reason }
            if path == &custom_path && !reason.is_empty()
    ));
    assert_eq!(loaded.dictionary.lookup("a").unwrap(), ["base"]);
    assert!(loaded.dictionary.lookup("b").is_none());
}

#[test]
fn custom_json_read_error_is_ignored_and_keeps_the_base_dictionary_usable() {
    let temp = TestDirectory::new();
    let executable = temp.path().join("liuflow.exe");
    let base_path = temp.path().join("liu.json");
    let custom_path = custom_dictionary_path(&executable);
    temp.write(&base_path, base_dictionary());
    fs::create_dir(&custom_path).expect("directory should occupy the custom.json path");

    let loaded = load_with_custom_json(&base_path, &executable)
        .expect("custom file read errors must not block startup");

    assert!(matches!(
        loaded.custom_json,
        CustomJsonLoad::Ignored { ref path, ref reason }
            if path == &custom_path && !reason.is_empty()
    ));
    assert_eq!(loaded.dictionary.lookup("a").unwrap(), ["base"]);
}

#[test]
fn invalid_base_dictionary_remains_a_fatal_load_error() {
    let temp = TestDirectory::new();
    let executable = temp.path().join("liuflow.exe");
    let base_path = temp.path().join("liu.json");
    temp.write(&base_path, "{");
    temp.write(&custom_dictionary_path(&executable), r#"{"b":["custom"]}"#);

    assert!(load_with_custom_json(&base_path, &executable).is_err());
}
