use super::*;
use crate::platform::windows::runtime::tests::test_runtime;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

struct TemporaryApp(PathBuf);

impl TemporaryApp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "liuflow-diagnostic-ui-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TemporaryApp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn manual_recording_is_local_to_one_run_and_can_start_while_input_is_disabled() {
    let app = TemporaryApp::new();
    let mut runtime = test_runtime();
    runtime.executable_path = app.0.join("liuflow.exe");
    let dir = app.0.join("diagnostics");
    assert!(runtime.diagnostics.is_none());
    assert!(!dir.exists());

    assert!(toggle_session(&mut runtime).is_none());
    let path = runtime.diagnostics.as_ref().unwrap().path().to_owned();
    assert_eq!(path.parent(), Some(dir.as_path()));
    observe_modes(&mut runtime);
    runtime.engine.set_enabled(true);
    observe_modes(&mut runtime);
    let notice = toggle_session(&mut runtime).unwrap();
    assert!(!notice.warning, "{}", notice.message);
    assert!(notice.message.contains(path.to_str().unwrap()));
    assert!(runtime.diagnostics.is_none());
    let log = fs::read_to_string(&path).unwrap();
    assert!(log.contains("disabled") && log.contains("enabled"));

    assert!(toggle_session(&mut runtime).is_none());
    assert_ne!(runtime.diagnostics.as_ref().unwrap().path(), path);
    assert!(!toggle_session(&mut runtime).unwrap().warning);
    assert_eq!(fs::read_to_string(path).unwrap(), log);
    assert!(test_runtime().diagnostics.is_none());
}

#[test]
fn unwritable_destination_leaves_recording_off_and_input_usable() {
    let app = TemporaryApp::new();
    let mut runtime = test_runtime();
    runtime.executable_path = app.0.join("liuflow.exe");
    runtime.engine.set_enabled(true);
    fs::write(app.0.join("diagnostics"), "preserve").unwrap();
    let notice = toggle_session(&mut runtime).unwrap();
    assert!(notice.warning);
    assert!(notice.message.contains("無法建立診斷記錄"));
    assert!(runtime.diagnostics.is_none());
    assert!(runtime.engine.enabled());
    assert_eq!(fs::read(app.0.join("diagnostics")).unwrap(), b"preserve");
}
