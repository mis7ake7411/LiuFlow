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
                "liuflow-pinyin-files-{}-{}",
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
        self.write_bytes(path, contents.as_bytes());
    }

    fn write_bytes(&self, path: &Path, contents: &[u8]) {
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

fn valid_pinyi() -> &'static str {
    "VERSION_0.01\na b\n\u{3105} \u{3106}\na \u{4e2d} \u{570b}\nb \u{570b} \u{6587}\n"
}

#[test]
fn missing_pinyi_is_absent_and_does_not_create_a_file() {
    let temp = TestDirectory::new();
    let executable = temp.path().join("liuflow.exe");
    let pinyi_path = executable.with_file_name("pinyi.txt");

    let loaded = load_optional(&executable);

    assert!(loaded.dictionary.is_none());
    assert_eq!(
        loaded.status,
        PinyinLoad::Absent {
            path: pinyi_path.clone()
        }
    );
    assert!(!pinyi_path.exists());
}

#[test]
fn valid_pinyi_loads_and_preserves_candidate_and_pronunciation_order() {
    let temp = TestDirectory::new();
    let executable = temp.path().join("liuflow.exe");
    let pinyi_path = executable.with_file_name("pinyi.txt");
    temp.write(&pinyi_path, valid_pinyi());

    let loaded = load_optional(&executable);

    assert_eq!(loaded.status, PinyinLoad::Loaded { path: pinyi_path });
    let dictionary = loaded.dictionary.expect("valid pinyi.txt should load");
    assert_eq!(dictionary.lookup("a").unwrap(), ["\u{4e2d}", "\u{570b}"]);
    assert_eq!(
        dictionary.pronunciations_for("\u{570b}").unwrap(),
        ["\u{3105}", "\u{3106}"]
    );
}

#[test]
fn malformed_utf8_is_ignored_with_its_path_and_reason() {
    let temp = TestDirectory::new();
    let executable = temp.path().join("liuflow.exe");
    let pinyi_path = executable.with_file_name("pinyi.txt");
    temp.write_bytes(&pinyi_path, &[0xff, 0xfe]);

    let loaded = load_optional(&executable);

    assert!(loaded.dictionary.is_none());
    assert!(matches!(
        loaded.status,
        PinyinLoad::Ignored { ref path, ref reason }
            if path == &pinyi_path && !reason.is_empty()
    ));
}

#[test]
fn unsupported_pinyi_version_is_ignored_with_a_reason() {
    let temp = TestDirectory::new();
    let executable = temp.path().join("liuflow.exe");
    let pinyi_path = executable.with_file_name("pinyi.txt");
    temp.write(
        &pinyi_path,
        "VERSION_9.99\na b\n\u{3105} \u{3106}\na \u{4e2d}\n",
    );

    let loaded = load_optional(&executable);

    assert!(loaded.dictionary.is_none());
    assert!(matches!(
        loaded.status,
        PinyinLoad::Ignored { ref path, ref reason }
            if path == &pinyi_path && !reason.is_empty()
    ));
}

#[test]
fn malformed_pinyi_schema_is_ignored_without_a_dictionary() {
    let temp = TestDirectory::new();
    let executable = temp.path().join("liuflow.exe");
    let pinyi_path = executable.with_file_name("pinyi.txt");
    temp.write(&pinyi_path, "VERSION_0.01\na b\n\u{3105}\na \u{4e2d}\n");

    let loaded = load_optional(&executable);

    assert!(loaded.dictionary.is_none());
    assert!(matches!(
        loaded.status,
        PinyinLoad::Ignored { ref path, ref reason }
            if path == &pinyi_path && !reason.is_empty()
    ));
}

#[test]
fn directory_at_pinyi_path_is_ignored_as_a_read_error() {
    let temp = TestDirectory::new();
    let executable = temp.path().join("liuflow.exe");
    let pinyi_path = executable.with_file_name("pinyi.txt");
    fs::create_dir(&pinyi_path).expect("directory should occupy the pinyi.txt path");

    let loaded = load_optional(&executable);

    assert!(loaded.dictionary.is_none());
    assert!(matches!(
        loaded.status,
        PinyinLoad::Ignored { ref path, ref reason }
            if path == &pinyi_path && !reason.is_empty()
    ));
}

#[test]
fn pinyi_loads_from_a_unicode_executable_path() {
    let temp = TestDirectory::new();
    let executable = temp
        .path()
        .join("\u{61c9}\u{7528}\u{7a0b}\u{5f0f}")
        .join("liuflow.exe");
    let pinyi_path = executable.with_file_name("pinyi.txt");
    temp.write(&pinyi_path, valid_pinyi());

    let loaded = load_optional(&executable);

    assert_eq!(loaded.status, PinyinLoad::Loaded { path: pinyi_path });
    assert!(loaded.dictionary.is_some());
}

#[test]
fn pinyi_files_outside_the_executable_directory_are_ignored() {
    let temp = TestDirectory::new();
    let executable = temp.path().join("bin").join("liuflow.exe");
    let unrelated_pinyi = temp.path().join("pinyi.txt");
    let expected_pinyi = executable.with_file_name("pinyi.txt");
    temp.write(&unrelated_pinyi, valid_pinyi());

    let loaded = load_optional(&executable);

    assert!(loaded.dictionary.is_none());
    assert_eq!(
        loaded.status,
        PinyinLoad::Absent {
            path: expected_pinyi
        }
    );
}
