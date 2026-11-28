use super::*;

#[test]
fn focus_event_source_must_be_the_foreground_or_its_child() {
    assert!(event_source_is_relevant(1, 1, false));
    assert!(event_source_is_relevant(1, 2, true));
    assert!(!event_source_is_relevant(1, 2, false));
    assert!(!event_source_is_relevant(0, 2, true));
    assert!(!event_source_is_relevant(1, 0, true));
}

#[test]
fn focus_event_hook_installs_and_uninstalls_successfully() {
    let hook = install(0).expect("out-of-context focus hook should install");
    assert_ne!(hook, 0);

    assert!(
        uninstall(hook),
        "same-thread focus hook removal should succeed"
    );
}
