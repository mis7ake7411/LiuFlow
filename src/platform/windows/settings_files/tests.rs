use super::*;
use liuflow::core::{
    engine::{Mode, OutputScript},
    settings::ModeSwitchKey,
};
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
                "liuflow-settings-files-{}-{}",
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

    fn write(&self, path: &Path, contents: &[u8]) {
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

fn executable_at(directory: &Path) -> PathBuf {
    directory.join("liuflow.exe")
}

fn all_preferences_json() -> &'static [u8] {
    br#"{
  "version": 1,
  "startup_mode": "english",
  "output_script": "simplified",
  "mixed_input": true,
  "mode_switch": "ctrl_space",
  "candidate_width": 500,
  "candidate_zoom_steps": 23,
  "show_short_code": false,
  "show_pronunciation": true
}"#
}

#[test]
fn missing_settings_use_defaults_without_creating_a_file_until_saved() {
    let temp = TestDirectory::new();
    let executable = executable_at(temp.path());
    let path = settings_path(&executable);

    let mut loaded = load(&executable);

    assert_eq!(loaded.settings, Settings::default());
    assert!(loaded.warning.is_none());
    assert_eq!(loaded.file.path(), path);
    assert!(!path.exists());

    loaded
        .file
        .save(&loaded.settings)
        .expect("the missing settings file should be creatable on explicit save");
    assert_eq!(
        Settings::from_json_str(&fs::read_to_string(&path).unwrap()).unwrap(),
        Settings::default()
    );
}

#[test]
fn valid_settings_load_every_saved_preference() {
    let temp = TestDirectory::new();
    let executable = executable_at(temp.path());
    let path = settings_path(&executable);
    temp.write(&path, all_preferences_json());

    let loaded = load(&executable);

    assert_eq!(loaded.settings.startup_mode, Mode::English);
    assert_eq!(loaded.settings.output_script, OutputScript::Simplified);
    assert!(loaded.settings.mixed_input);
    assert_eq!(loaded.settings.mode_switch, ModeSwitchKey::CtrlSpace);
    assert_eq!(loaded.settings.candidate_width, 500);
    assert_eq!(loaded.settings.candidate_zoom_steps, 23);
    assert!(!loaded.settings.show_short_code);
    assert!(loaded.settings.show_pronunciation);
    assert!(loaded.warning.is_none());
}

#[test]
fn settings_save_roundtrips_through_the_snapshot() {
    let temp = TestDirectory::new();
    let executable = executable_at(temp.path());
    let mut loaded = load(&executable);
    let expected = Settings::from_json_str(
        std::str::from_utf8(all_preferences_json()).expect("fixture should be UTF-8"),
    )
    .unwrap();

    loaded
        .file
        .save(&expected)
        .expect("valid settings should save");
    let reloaded = load(&executable);

    assert_eq!(reloaded.settings, expected);
    assert!(reloaded.warning.is_none());
}

#[test]
fn malformed_future_version_and_unknown_fields_preserve_original_and_block_saving() {
    let cases: [(&str, &[u8], &str); 4] = [
        ("malformed JSON", b"{", "invalid JSON"),
        ("future version", br#"{"version":2}"#, "unsupported version"),
        (
            "unknown field",
            br#"{"version":1,"future_preference":true}"#,
            "unknown field",
        ),
        (
            "invalid field type",
            br#"{"version":1,"mixed_input":1}"#,
            "must be a boolean",
        ),
    ];

    for (label, bytes, expected_reason) in cases {
        let temp = TestDirectory::new();
        let executable = executable_at(temp.path());
        let path = settings_path(&executable);
        temp.write(&path, bytes);

        let mut loaded = load(&executable);

        assert_eq!(loaded.settings, Settings::default(), "{label}");
        let warning = loaded.warning.as_ref().expect("invalid file should warn");
        assert!(
            warning.contains(&path.display().to_string()),
            "{label}: {warning}"
        );
        assert!(warning.contains(expected_reason), "{label}: {warning}");
        assert!(loaded.file.save(&Settings::default()).is_err(), "{label}");
        assert_eq!(fs::read(&path).unwrap(), bytes, "{label}");
    }
}

#[test]
fn externally_repaired_invalid_file_stays_blocked_until_restart() {
    let temp = TestDirectory::new();
    let executable = executable_at(temp.path());
    let path = settings_path(&executable);
    temp.write(&path, b"{");
    let mut loaded = load(&executable);
    let repaired = br#"{"version":1,"startup_mode":"english"}"#;
    fs::write(&path, repaired).unwrap();

    let error = loaded
        .file
        .save(&Settings::default())
        .expect_err("a corrected file must stay blocked until restart");

    assert!(error.contains(&path.display().to_string()));
    assert!(error.contains("載入時已停用保存"));
    assert_eq!(fs::read(&path).unwrap(), repaired);
}

#[test]
fn invalid_utf8_preserves_original_and_blocks_saving() {
    let temp = TestDirectory::new();
    let executable = executable_at(temp.path());
    let path = settings_path(&executable);
    let original = [b'{', 0xff, b'}'];
    temp.write(&path, &original);

    let mut loaded = load(&executable);

    assert_eq!(loaded.settings, Settings::default());
    let warning = loaded.warning.as_ref().expect("invalid UTF-8 should warn");
    assert!(warning.contains(&path.display().to_string()));
    assert!(warning.contains("UTF-8"));
    assert!(loaded.file.save(&Settings::default()).is_err());
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn read_error_uses_defaults_and_remains_blocked_after_the_path_is_repaired() {
    let temp = TestDirectory::new();
    let executable = executable_at(temp.path());
    let path = settings_path(&executable);
    fs::create_dir(&path).expect("directory should occupy the settings file path");

    let mut loaded = load(&executable);

    assert_eq!(loaded.settings, Settings::default());
    let warning = loaded.warning.as_ref().expect("read failure should warn");
    assert!(warning.contains(&path.display().to_string()));
    assert!(warning.contains("read"));
    fs::remove_dir(&path).expect("test should repair the path after startup");
    let error = loaded
        .file
        .save(&Settings::default())
        .expect_err("a settings file blocked at load must stay blocked until restart");
    assert!(error.contains("liuflow.json"));
    assert!(!path.exists());
}

#[test]
fn external_edit_after_load_conflicts_and_preserves_the_external_file() {
    let temp = TestDirectory::new();
    let executable = executable_at(temp.path());
    let path = settings_path(&executable);
    let original = br#"{"version":1}"#;
    let external = br#"{"version":1,"startup_mode":"english"}"#;
    temp.write(&path, original);
    let mut loaded = load(&executable);
    fs::write(&path, external).unwrap();

    let error = loaded
        .file
        .save(&Settings::default())
        .expect_err("save must detect edits made after load");

    assert!(error.contains(&path.display().to_string()));
    assert!(error.contains("file changed"));
    assert_eq!(fs::read(&path).unwrap(), external);
}

#[test]
fn external_creation_after_missing_load_conflicts_and_preserves_the_external_file() {
    let temp = TestDirectory::new();
    let executable = executable_at(temp.path());
    let path = settings_path(&executable);
    let mut loaded = load(&executable);
    let external = br#"{"version":1,"startup_mode":"english"}"#;
    fs::write(&path, external).unwrap();

    let error = loaded
        .file
        .save(&Settings::default())
        .expect_err("save must detect a file created after load");

    assert!(error.contains(&path.display().to_string()));
    assert!(error.contains("file changed"));
    assert_eq!(fs::read(&path).unwrap(), external);
}

#[test]
fn invalid_settings_cannot_replace_a_valid_file() {
    let temp = TestDirectory::new();
    let executable = executable_at(temp.path());
    let path = settings_path(&executable);
    let original = br#"{"version":1}"#;
    temp.write(&path, original);
    let mut loaded = load(&executable);
    let mut invalid = loaded.settings.clone();
    invalid.candidate_width = 321;

    let error = loaded
        .file
        .save(&invalid)
        .expect_err("invalid in-memory settings must fail validation before writing");

    assert!(error.contains("candidate_width"));
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn failed_save_keeps_the_missing_file_snapshot_available_for_retry() {
    let temp = TestDirectory::new();
    let directory = temp.path().join("portable");
    fs::create_dir(&directory).unwrap();
    let executable = executable_at(&directory);
    let path = settings_path(&executable);
    let mut loaded = load(&executable);
    fs::remove_dir(&directory).expect("directory should be removed to force an I/O failure");

    let error = loaded
        .file
        .save(&Settings::default())
        .expect_err("save should fail while the target parent is missing");

    assert!(error.contains("僅在本次工作階段生效"));
    assert!(error.contains(&path.display().to_string()));
    assert!(!path.exists());

    fs::create_dir(&directory).unwrap();
    loaded
        .file
        .save(&Settings::default())
        .expect("a failed save must leave its original missing-file snapshot intact");
    assert_eq!(
        Settings::from_json_str(&fs::read_to_string(&path).unwrap()).unwrap(),
        Settings::default()
    );
}

#[test]
fn settings_path_comes_only_from_executable_directory() {
    let temp = TestDirectory::new();
    let executable_dir = temp.path().join("portable");
    let other_dir = temp.path().join("working-directory");
    fs::create_dir(&executable_dir).unwrap();
    fs::create_dir(&other_dir).unwrap();
    let executable = executable_at(&executable_dir);
    let executable_settings = settings_path(&executable);
    let other_settings = other_dir.join("liuflow.json");
    temp.write(
        &other_settings,
        br#"{"version":1,"startup_mode":"english"}"#,
    );

    let loaded = load(&executable);

    assert_eq!(
        settings_path(&executable),
        executable_dir.join("liuflow.json")
    );
    assert_eq!(loaded.file.path(), executable_settings);
    assert_eq!(loaded.settings, Settings::default());
    assert!(loaded.warning.is_none());
    assert!(!executable_settings.exists());
    assert_eq!(
        fs::read(&other_settings).unwrap(),
        br#"{"version":1,"startup_mode":"english"}"#
    );
}

#[test]
fn blocked_fixture_never_attempts_to_save() {
    let temp = TestDirectory::new();
    let path = temp.path().join("liuflow.json");
    let mut file = SettingsFile::blocked(path.clone(), "test reason".to_owned());

    let error = file
        .save(&Settings::default())
        .expect_err("blocked fixture must always reject saving");

    assert!(error.contains(&path.display().to_string()));
    assert!(error.contains("test reason"));
    assert!(!path.exists());
}
