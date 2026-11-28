use super::*;

#[test]
fn local_session_advances_and_invalidates_epochs_across_activity_and_mode_changes() {
    let session = Session::new();

    assert!(!session.is_enabled());
    assert_eq!(session.capture_epoch(), None);

    session.set_enabled(true);
    let first = session
        .capture_epoch()
        .expect("enabled session has an epoch");
    assert!(session.is_current(first));

    session.record_activity();
    let after_activity = session
        .capture_epoch()
        .expect("activity keeps the session enabled");
    assert!(after_activity > first);
    assert!(!session.is_current(first));

    session.set_enabled(false);
    assert!(!session.is_enabled());
    assert_eq!(session.capture_epoch(), None);
    session.set_enabled(true);
    let after_reenable = session
        .capture_epoch()
        .expect("session can be enabled again before epoch exhaustion");
    assert!(after_reenable > after_activity);
    assert!(!session.is_current(after_activity));
}

#[test]
fn local_session_permanently_disables_instead_of_reusing_an_overflowed_epoch() {
    let session = Session::new();
    let max_epoch = MAX_EPOCH;
    session
        .packed
        .store(((max_epoch - 1) << 1) | ENABLED_BIT, Ordering::Release);

    session.record_activity();
    assert_eq!(session.capture_epoch(), Some(max_epoch));

    session.record_activity();
    assert!(!session.is_enabled());
    assert_eq!(session.capture_epoch(), None);
    assert!(!session.is_current(max_epoch));

    session.set_enabled(true);
    assert!(!session.is_enabled());
    assert_eq!(session.packed.load(Ordering::Acquire) >> 1, max_epoch);
}
