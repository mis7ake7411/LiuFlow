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

#[test]
fn slow_native_show_and_hide_record_the_phases_each_refresh_ran() {
    use crate::platform::windows::{candidate, input::focus::FocusTarget};
    use liuflow::core::engine::Key;
    use std::time::Duration;
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{DestroyWindow, WM_WINDOWPOSCHANGED},
        },
    };

    unsafe extern "system" fn delay_placement(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        if message == WM_WINDOWPOSCHANGED {
            // Simulate a costly synchronous window operation inside refresh.
            std::thread::sleep(Duration::from_millis(25));
        }
        unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
    }

    let app = TemporaryApp::new();
    let mut runtime = test_runtime();
    runtime.executable_path = app.0.join("liuflow.exe");
    let (window, label) = unsafe { candidate::create(0, 0) };
    assert_ne!(label, 0);
    runtime.candidate_window = window;
    runtime.candidate_label = label;
    assert_ne!(
        unsafe { SetWindowSubclass(window, Some(delay_placement), 1, 0) },
        0
    );
    runtime.engine.set_enabled(true);
    runtime.target = Some(FocusTarget::win32(0, 0, 0));
    assert!(toggle_session(&mut runtime).is_none());
    let path = runtime.diagnostics.as_ref().unwrap().path().to_owned();

    runtime.engine.process(Key::Character('a'));
    candidate::refresh(&runtime);
    runtime.engine.process(Key::Escape);
    candidate::refresh(&runtime);

    unsafe {
        RemoveWindowSubclass(window, Some(delay_placement), 1);
        DestroyWindow(window);
    }
    assert!(!toggle_session(&mut runtime).unwrap().warning);
    let log = fs::read_to_string(path).unwrap();
    let mut batches = Vec::new();
    let mut shown = 0;
    let mut child_layout_us = None;
    let mut child_set_window_pos_us = None;
    let mut popup_present_us = None;
    let mut popup_set_window_pos_us = None;
    for row in log.lines() {
        let columns: Vec<_> = row.split('\t').collect();
        match columns.get(3).copied() {
            Some("candidate_shown") => shown += 1,
            Some("candidate_refresh_return") => batches.push(Vec::new()),
            Some(phase) if phase.starts_with("candidate_refresh_") => {
                if phase == "candidate_refresh_child_layout" && batches.len() == 1 {
                    child_layout_us = Some(columns[4].parse::<u64>().unwrap());
                }
                if phase == "candidate_refresh_child_set_window_pos" && batches.len() == 1 {
                    child_set_window_pos_us = Some(columns[4].parse::<u64>().unwrap());
                }
                if phase == "candidate_refresh_popup_present" {
                    assert!(columns[4].parse::<u64>().unwrap() >= 16_000);
                    if batches.len() == 1 {
                        popup_present_us = Some(columns[4].parse::<u64>().unwrap());
                    }
                }
                if phase == "candidate_refresh_popup_set_window_pos" && batches.len() == 1 {
                    popup_set_window_pos_us = Some(columns[4].parse::<u64>().unwrap());
                }
                batches.last_mut().unwrap().push(phase);
            }
            _ => {}
        }
    }
    assert_eq!(shown, 1);
    assert_eq!(batches.len(), 2);
    assert_eq!(
        batches[0],
        [
            "candidate_refresh_text_composition",
            "candidate_refresh_label_text",
            "candidate_refresh_cursor_work_area_measure",
            "candidate_refresh_child_layout",
            "candidate_refresh_child_set_window_pos",
            "candidate_refresh_popup_present",
            "candidate_refresh_popup_set_window_pos",
            "candidate_refresh_shown_diagnostic_pids",
        ]
    );
    assert_eq!(batches[1], ["candidate_refresh_popup_present"]);
    let child_layout_us = child_layout_us.expect("aggregate child timing should remain logged");
    let child_set_window_pos_us =
        child_set_window_pos_us.expect("native child layout should be timed separately");
    assert!(child_set_window_pos_us <= child_layout_us);
    let popup_present_us = popup_present_us.expect("aggregate popup timing should remain logged");
    let popup_set_window_pos_us =
        popup_set_window_pos_us.expect("native popup placement should be timed separately");
    assert!(popup_set_window_pos_us >= 16_000);
    assert!(popup_set_window_pos_us <= popup_present_us);
}
