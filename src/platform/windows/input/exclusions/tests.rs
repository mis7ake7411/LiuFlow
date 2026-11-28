use super::*;
use crate::platform::windows::input::focus::{
    FocusObservation, FocusPassThroughGuard, FocusTarget, classify_registered_editor_focus,
};
use std::cell::Cell;
use windows_sys::Win32::{
    Foundation::HWND,
    System::Threading::GetCurrentProcessId,
    UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow},
};

struct HiddenWindow(HWND);

impl Drop for HiddenWindow {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

fn create_hidden_window(title: &str) -> HiddenWindow {
    let class_name: Vec<u16> = "STATIC\0".encode_utf16().collect();
    let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
    let window = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            0,
            0,
            0,
            1,
            1,
            0,
            0,
            0,
            std::ptr::null(),
        )
    };
    assert_ne!(window, 0);
    HiddenWindow(window)
}

fn identity(window: HWND, thread_id: u32, process_id: u32) -> ForegroundIdentity {
    ForegroundIdentity {
        window,
        thread_id,
        process_id,
    }
}

#[test]
fn reads_current_process_image_path_as_a_win32_path() {
    let expected = std::env::current_exe().expect("current executable path");
    let actual = query_process_image_path(unsafe { GetCurrentProcessId() })
        .expect("current process image path");

    assert!(expected.to_string_lossy().eq_ignore_ascii_case(&actual));
}

#[test]
fn invalid_process_id_does_not_return_an_image_path() {
    assert!(query_process_image_path(0).is_none());
}

#[test]
fn reads_unicode_and_empty_window_captions_without_showing_the_windows() {
    let unicode = create_hidden_window("遠端 桌面 🌐");
    let empty = create_hidden_window("");

    assert_eq!(
        query_window_title(unicode.0).as_deref(),
        Some("遠端 桌面 🌐")
    );
    assert_eq!(query_window_title(empty.0).as_deref(), Some(""));
}

#[test]
fn invalid_window_handle_is_unavailable() {
    assert!(query_window_title(0).is_none());
}

#[test]
fn rejects_invalid_utf16_and_a_full_buffer_instead_of_classifying_truncated_text() {
    assert!(decode_utf16_buffer(&[0xd800, 0], 1).is_none());
    assert!(decode_utf16_buffer(&[b'a' as u16, 0], 1).is_none());
    assert_eq!(
        decode_utf16_buffer(&[b'a' as u16, b'b' as u16, 0], 1).as_deref(),
        Some("a")
    );
}

#[test]
fn classifies_process_and_remote_desktop_title_exclusions_after_metadata_read() {
    let process_rules = ExclusionRules::new(&["custom-app.exe".to_owned()], &[]);
    let title_rules = ExclusionRules::new(&[], &["- chrome 遠端桌面".to_owned()]);
    let current = identity(1, 2, 3);

    let process = classify_foreground(
        &process_rules,
        99,
        || Some(current),
        |_| panic!("external foreground must not use the own-editor predicate"),
        |_| {
            Some(ForegroundMetadata {
                process_path: r"C:\apps\custom-app.exe".to_owned(),
                title: String::new(),
            })
        },
    );
    let remote_desktop_title = classify_foreground(
        &title_rules,
        99,
        || Some(current),
        |_| panic!("external foreground must not use the own-editor predicate"),
        |_| {
            Some(ForegroundMetadata {
                process_path: r"C:\apps\browser.exe".to_owned(),
                title: "分頁 - Chrome 遠端桌面 - 工作階段".to_owned(),
            })
        },
    );

    assert_eq!(
        process,
        ExclusionDecision::Excluded(ExclusionReason::Process)
    );
    assert_eq!(
        remote_desktop_title,
        ExclusionDecision::Excluded(ExclusionReason::WindowTitle)
    );
}

#[test]
fn allows_non_excluded_metadata_and_marks_query_failures_unavailable() {
    let rules = ExclusionRules::new(&["unmatched-process-pattern.exe".to_owned()], &[]);
    let current = identity(1, 2, 3);

    let allowed = classify_foreground(
        &rules,
        99,
        || Some(current),
        |_| panic!("external foreground must not use the own-editor predicate"),
        |_| {
            Some(ForegroundMetadata {
                process_path: r"C:\apps\editor.exe".to_owned(),
                title: "notes".to_owned(),
            })
        },
    );
    let unavailable = classify_foreground(&rules, 99, || Some(current), |_| false, |_| None);

    assert_eq!(allowed, ExclusionDecision::Allowed);
    assert_eq!(unavailable, ExclusionDecision::Unavailable);
}

#[test]
fn approved_own_editor_focus_reads_metadata_and_still_applies_process_and_title_rules() {
    let process_rules = ExclusionRules::new(&["liuflow.exe".to_owned()], &[]);
    let title_rules = ExclusionRules::new(&[], &["自訂字庫".to_owned()]);
    let current = identity(1, 2, 42);

    let process = classify_foreground(
        &process_rules,
        42,
        || Some(current),
        |observed| observed == current,
        |_| {
            Some(ForegroundMetadata {
                process_path: r"C:\apps\liuflow.exe".to_owned(),
                title: "編輯器".to_owned(),
            })
        },
    );
    let title = classify_foreground(
        &title_rules,
        42,
        || Some(current),
        |observed| observed == current,
        |_| {
            Some(ForegroundMetadata {
                process_path: r"C:\apps\liuflow.exe".to_owned(),
                title: "LiuFlow - 自訂字庫編輯器".to_owned(),
            })
        },
    );

    assert_eq!(
        process,
        ExclusionDecision::Excluded(ExclusionReason::Process)
    );
    assert_eq!(
        title,
        ExclusionDecision::Excluded(ExclusionReason::WindowTitle)
    );
}

#[test]
fn revoked_or_moved_own_editor_focus_is_unavailable_after_metadata_read() {
    let rules = ExclusionRules::new(&["unmatched.exe".to_owned()], &[]);
    let current = identity(1, 2, 42);
    let trusted_checks = Cell::new(0);
    let metadata_reads = Cell::new(0);

    let decision = classify_foreground(
        &rules,
        42,
        || Some(current),
        |_| {
            let check = trusted_checks.get() + 1;
            trusted_checks.set(check);
            check == 1
        },
        |_| {
            metadata_reads.set(metadata_reads.get() + 1);
            Some(ForegroundMetadata {
                process_path: r"C:\apps\editor.exe".to_owned(),
                title: "notes".to_owned(),
            })
        },
    );

    assert_eq!(metadata_reads.get(), 1);
    assert_eq!(trusted_checks.get(), 2);
    assert_eq!(decision, ExclusionDecision::Unavailable);
}

#[test]
fn nonmatching_own_editor_rules_preserve_code_to_candidate_guard_recovery() {
    let rules = ExclusionRules::new(&["unmatched.exe".to_owned()], &[]);
    let owner = 10 as HWND;
    let candidate = 11 as HWND;
    let code_edit = 12 as HWND;
    let process_id = 42;
    let thread_id = 7;
    let foreground = identity(owner, thread_id, process_id);
    let metadata = || {
        Some(ForegroundMetadata {
            process_path: r"C:\apps\liuflow.exe".to_owned(),
            title: "LiuFlow - 自訂字庫編輯器".to_owned(),
        })
    };
    let decision = classify_foreground(
        &rules,
        process_id,
        || Some(foreground),
        |observed| observed == foreground,
        |_| metadata(),
    );
    let code_focus = classify_registered_editor_focus(
        owner,
        code_edit,
        process_id,
        process_id,
        Some((owner, candidate)),
        true,
        None,
        None,
        None,
    )
    .expect("registered editor code field focus");
    let candidate_focus = classify_registered_editor_focus(
        owner,
        candidate,
        process_id,
        process_id,
        Some((owner, candidate)),
        true,
        Some("Edit"),
        Some(0x4000_0000),
        Some(true),
    )
    .expect("registered candidate focus");

    assert_eq!(decision, ExclusionDecision::Allowed);
    assert_eq!(
        code_focus,
        FocusObservation::Ineligible(FocusTarget::win32(owner, code_edit, process_id))
    );
    assert!(matches!(candidate_focus, FocusObservation::Editable(_)));

    let mut guard = FocusPassThroughGuard::default();
    guard.block_after_passthrough(code_focus, 100);
    assert!(guard.must_pass_through(code_focus));
    assert!(!guard.must_pass_through(candidate_focus));

    let read_only_candidate = classify_registered_editor_focus(
        owner,
        candidate,
        process_id,
        process_id,
        Some((owner, candidate)),
        true,
        Some("Edit"),
        Some(0x0800),
        Some(true),
    )
    .expect("read-only candidate focus");
    guard.block_after_passthrough(read_only_candidate, 101);
    assert!(guard.must_pass_through(read_only_candidate));
}

#[test]
fn treats_changed_foreground_identity_as_unavailable_even_if_old_metadata_would_exclude() {
    let rules = ExclusionRules::new(&["custom-app.exe".to_owned()], &[]);
    let original = identity(1, 2, 3);
    let changed = identity(4, 5, 6);
    let identities = [Some(original), Some(changed)];
    let mut identities = identities.into_iter();
    let metadata_reads = Cell::new(0);

    let decision = classify_foreground(
        &rules,
        99,
        || identities.next().flatten(),
        |_| panic!("external foreground must not use the own-editor predicate"),
        |_| {
            metadata_reads.set(metadata_reads.get() + 1);
            Some(ForegroundMetadata {
                process_path: r"C:\apps\custom-app.exe".to_owned(),
                title: String::new(),
            })
        },
    );

    assert_eq!(metadata_reads.get(), 1);
    assert_eq!(decision, ExclusionDecision::Unavailable);
}

#[test]
fn unavailable_or_self_foreground_never_calls_the_metadata_getter() {
    let rules = ExclusionRules::new(&["unmatched-process-pattern.exe".to_owned()], &[]);
    let metadata_reads = Cell::new(0);
    let self_identity = identity(1, 2, 42);
    let unavailable = classify_foreground(
        &rules,
        99,
        || None,
        |_| false,
        |_| {
            metadata_reads.set(metadata_reads.get() + 1);
            None
        },
    );
    let self_process = classify_foreground(
        &rules,
        42,
        || Some(self_identity),
        |_| false,
        |_| {
            metadata_reads.set(metadata_reads.get() + 1);
            None
        },
    );
    let missing_thread = classify_foreground(
        &rules,
        99,
        || Some(identity(1, 0, 3)),
        |_| false,
        |_| {
            metadata_reads.set(metadata_reads.get() + 1);
            None
        },
    );
    let missing_process = classify_foreground(
        &rules,
        99,
        || Some(identity(1, 2, 0)),
        |_| false,
        |_| {
            metadata_reads.set(metadata_reads.get() + 1);
            None
        },
    );

    assert_eq!(unavailable, ExclusionDecision::Unavailable);
    assert_eq!(self_process, ExclusionDecision::Unavailable);
    assert_eq!(missing_thread, ExclusionDecision::Unavailable);
    assert_eq!(missing_process, ExclusionDecision::Unavailable);
    assert_eq!(metadata_reads.get(), 0);
}

#[test]
fn empty_rules_allow_without_querying_foreground_or_metadata() {
    let rules = ExclusionRules::new(&[], &[]);
    let decision = classify_foreground(
        &rules,
        99,
        || panic!("empty rules must not query foreground identity"),
        |_| panic!("empty rules must not query own-editor focus"),
        |_| panic!("empty rules must not query process path or title"),
    );

    assert_eq!(decision, ExclusionDecision::Allowed);
}
