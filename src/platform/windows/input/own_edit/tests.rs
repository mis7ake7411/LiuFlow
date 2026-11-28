use super::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, ES_AUTOHSCROLL, WS_CHILD,
};

struct HiddenEditorWindows {
    owner: HWND,
    candidate: HWND,
    button: HWND,
    outside_edit: HWND,
}

impl Drop for HiddenEditorWindows {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.outside_edit) };
        unsafe { DestroyWindow(self.owner) };
    }
}

fn create_window(class: &str, parent: HWND, style: u32) -> HWND {
    let class: Vec<u16> = class.encode_utf16().chain([0]).collect();
    let title = [0u16];
    unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            style,
            0,
            0,
            2,
            2,
            parent,
            0,
            0,
            std::ptr::null(),
        )
    }
}

fn hidden_editor_windows() -> HiddenEditorWindows {
    let owner = create_window("STATIC", 0, 0);
    assert_ne!(owner, 0);
    let candidate = create_window("EDIT", owner, WS_CHILD | ES_AUTOHSCROLL as u32);
    let button = create_window("BUTTON", owner, WS_CHILD);
    let outside_edit = create_window("EDIT", 0, 0);
    assert_ne!(candidate, 0);
    assert_ne!(button, 0);
    assert_ne!(outside_edit, 0);
    HiddenEditorWindows {
        owner,
        candidate,
        button,
        outside_edit,
    }
}

#[test]
fn registers_and_revokes_a_direct_edit_child_without_leaving_registry_state() {
    let windows = hidden_editor_windows();
    let registration = register_editor(windows.owner, windows.candidate).unwrap();
    let permit = current_editor_for_owner(windows.owner).expect("active editor permit");

    assert_eq!(permit.candidate, windows.candidate);
    assert!(is_current_permit(permit));
    assert!(editor_windows_are_current(permit));

    drop(registration);
    assert!(current_editor_for_owner(windows.owner).is_none());
    assert!(!is_current_permit(permit));
}

#[test]
fn rejects_zero_handles_and_non_edit_children() {
    let windows = hidden_editor_windows();

    assert_eq!(
        register_editor(0, windows.candidate).err().unwrap(),
        RegistrationError::NullWindow
    );
    assert_eq!(
        register_editor(windows.owner, 0).err().unwrap(),
        RegistrationError::NullWindow
    );
    assert_eq!(
        register_editor(windows.owner, windows.button)
            .err()
            .unwrap(),
        RegistrationError::CandidateNotDirectEditChild
    );
    assert_eq!(
        register_editor(windows.owner, windows.outside_edit)
            .err()
            .unwrap(),
        RegistrationError::CandidateNotDirectEditChild
    );
}

#[test]
fn late_drop_cannot_revoke_a_new_registration_for_the_same_window_pair() {
    let windows = hidden_editor_windows();
    let old = register_editor(windows.owner, windows.candidate).unwrap();
    let old_permit = current_editor_for_owner(windows.owner).unwrap();
    let new = register_editor(windows.owner, windows.candidate).unwrap();
    let new_permit = current_editor_for_owner(windows.owner).unwrap();

    assert_ne!(old_permit.nonce, new_permit.nonce);
    drop(old);
    assert_eq!(current_editor_for_owner(windows.owner), Some(new_permit));
    drop(new);
    assert!(current_editor_for_owner(windows.owner).is_none());
}

#[test]
fn registry_nonce_exhaustion_rejects_new_permits_without_reusing_a_nonce() {
    let mut registry = Registry {
        next_nonce: Some(u64::MAX),
        current: None,
    };

    let last = registry
        .install(10, 11, 12, 13)
        .expect("last nonce is usable");
    assert_eq!(last.nonce, u64::MAX);
    assert!(registry.install(20, 21, 22, 23).is_none());
    assert_eq!(registry.current, Some(last));
}
