use super::*;
use std::sync::Mutex;

static TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn focus_event_source_must_be_the_foreground_or_its_child() {
    assert!(event_source_is_relevant(1, 1, false));
    assert!(event_source_is_relevant(1, 2, true));
    assert!(!event_source_is_relevant(1, 2, false));
    assert!(!event_source_is_relevant(0, 2, true));
    assert!(!event_source_is_relevant(1, 0, true));
}

#[test]
fn foreground_transitions_use_a_separate_message_from_control_focus_changes() {
    assert_eq!(
        focus_event_message(EVENT_SYSTEM_FOREGROUND),
        WM_FOREGROUND_CHANGED
    );
    assert_eq!(focus_event_message(EVENT_OBJECT_FOCUS), WM_FOCUS_CHANGED);
    assert_ne!(
        WM_FOREGROUND_CHANGED,
        super::super::compatibility::WM_COMPATIBILITY_CHANGED
    );
}

#[test]
fn focus_event_hook_installs_exact_ranges_and_uninstalls_handles() {
    let _lock = TEST_LOCK.lock().expect("focus-hook tests must serialize");
    assert!(!FocusEventHook::default().is_installed());
    let mut event_ranges = Vec::new();
    let mut next_hook = 10;
    let hook = install_with(
        77,
        |event_min, event_max, flags| {
            event_ranges.push((event_min, event_max, flags));
            next_hook += 1;
            Ok(next_hook)
        },
        |_| true,
    )
    .expect("both out-of-context event hooks should install");
    assert!(hook.is_installed());

    assert_eq!(
        event_ranges,
        [
            (
                EVENT_OBJECT_FOCUS,
                EVENT_OBJECT_FOCUS,
                WINEVENT_OUTOFCONTEXT,
            ),
            (
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                WINEVENT_OUTOFCONTEXT,
            ),
        ]
    );
    let mut removed = Vec::new();
    assert!(uninstall_with(hook, |handle| {
        removed.push(handle);
        true
    }));
    assert_eq!(removed, [11, 12]);
    assert_eq!(MAIN_WINDOW.load(Ordering::Acquire), 0);
}

#[test]
fn native_focus_event_hooks_install_and_uninstall_without_focusing_a_window() {
    let _lock = TEST_LOCK.lock().expect("focus-hook tests must serialize");
    let hook = install(0).expect("native focus event hooks should install");

    assert_ne!(hook.object_focus, 0);
    assert_ne!(hook.system_foreground, 0);
    assert!(uninstall(hook));
    assert_eq!(MAIN_WINDOW.load(Ordering::Acquire), 0);
}

#[test]
fn foreground_hook_failure_uninstalls_focus_hook_and_clears_main_window() {
    let _lock = TEST_LOCK.lock().expect("focus-hook tests must serialize");
    let mut unhooked = Vec::new();
    let mut next_hook = 20;
    let result = install_with(
        88,
        |event_min, _event_max, _flags| {
            if event_min == EVENT_SYSTEM_FOREGROUND {
                return Err(123);
            }
            next_hook += 1;
            Ok(next_hook)
        },
        |handle| {
            unhooked.push(handle);
            true
        },
    );

    assert!(matches!(result, Err(123)));
    assert_eq!(unhooked, [21]);
    assert_eq!(MAIN_WINDOW.load(Ordering::Acquire), 0);
}

#[test]
fn uninstall_attempts_foreground_hook_when_focus_uninstall_fails() {
    let _lock = TEST_LOCK.lock().expect("focus-hook tests must serialize");
    let hook = FocusEventHook {
        object_focus: 31,
        system_foreground: 32,
    };
    MAIN_WINDOW.store(99, Ordering::Release);
    let mut attempted = Vec::new();

    assert!(!uninstall_with(hook, |handle| {
        attempted.push(handle);
        handle == 32
    }));

    assert_eq!(attempted, [31, 32]);
    assert_eq!(MAIN_WINDOW.load(Ordering::Acquire), 0);
}
