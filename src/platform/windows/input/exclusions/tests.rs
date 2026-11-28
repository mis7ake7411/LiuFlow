use super::*;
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
        |_| {
            Some(ForegroundMetadata {
                process_path: r"C:\apps\editor.exe".to_owned(),
                title: "notes".to_owned(),
            })
        },
    );
    let unavailable = classify_foreground(&rules, 99, || Some(current), |_| None);

    assert_eq!(allowed, ExclusionDecision::Allowed);
    assert_eq!(unavailable, ExclusionDecision::Unavailable);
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
        |_| {
            metadata_reads.set(metadata_reads.get() + 1);
            None
        },
    );
    let self_process = classify_foreground(
        &rules,
        42,
        || Some(self_identity),
        |_| {
            metadata_reads.set(metadata_reads.get() + 1);
            None
        },
    );
    let missing_thread = classify_foreground(
        &rules,
        99,
        || Some(identity(1, 0, 3)),
        |_| {
            metadata_reads.set(metadata_reads.get() + 1);
            None
        },
    );
    let missing_process = classify_foreground(
        &rules,
        99,
        || Some(identity(1, 2, 0)),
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
        |_| panic!("empty rules must not query process path or title"),
    );

    assert_eq!(decision, ExclusionDecision::Allowed);
}
