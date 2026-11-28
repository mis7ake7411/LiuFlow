use super::super::TokenRegistry;
use super::super::test_element_token;
use super::VariantGuard;
use super::{LeaseBook, RetainedLease, try_send_selection_request};
use super::{
    SelectionError, classify_selection_snapshot, compare_cached_element, decode_bstr,
    focus_identity_matches,
};
use crate::platform::windows::input::focus::FocusTarget;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::System::Variant::{
    VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_BOOL, VT_EMPTY, VT_UNKNOWN,
};
use windows::core::BSTR;

#[test]
fn accepts_only_one_nonempty_selection_with_explicit_writable_attribute() {
    assert_eq!(
        classify_selection_snapshot(1, "selected", Some(false)),
        Ok(())
    );
    assert_eq!(
        classify_selection_snapshot(0, "", Some(false)),
        Err(SelectionError::NoSelection)
    );
    assert_eq!(
        classify_selection_snapshot(2, "selected", Some(false)),
        Err(SelectionError::MultipleSelections)
    );
    assert_eq!(
        classify_selection_snapshot(1, "", Some(false)),
        Err(SelectionError::NoSelection)
    );
    assert_eq!(
        classify_selection_snapshot(1, "selected", Some(true)),
        Err(SelectionError::NotWritable)
    );
    assert_eq!(
        classify_selection_snapshot(1, "selected", None),
        Err(SelectionError::Unavailable)
    );
}

#[test]
fn stale_validation_does_not_consume_the_newer_lease_and_matching_token_is_once_only() {
    let mut leases = LeaseBook::new();
    let cancelled = Arc::new(AtomicBool::new(false));
    let first = leases.begin_capture().unwrap();
    leases.install(RetainedLease {
        token: first,
        value: "first",
        cancelled: Arc::clone(&cancelled),
        deadline: Instant::now() + Duration::from_secs(30),
    });

    let second = leases.begin_capture().unwrap();
    leases.install(RetainedLease {
        token: second,
        value: "second",
        cancelled,
        deadline: Instant::now() + Duration::from_secs(30),
    });

    assert_eq!(
        leases.take_for_validation(first, Instant::now()).err(),
        Some(SelectionError::Changed)
    );
    assert!(leases.retained_token() == Some(second));
    let consumed = leases.take_for_validation(second, Instant::now()).unwrap();
    assert!(consumed.token == second);
    assert_eq!(consumed.value, "second");
    assert_eq!(
        leases.take_for_validation(second, Instant::now()).err(),
        Some(SelectionError::Changed)
    );
}

#[test]
fn matching_cancelled_or_expired_lease_is_consumed_on_validation_error() {
    let mut leases = LeaseBook::new();
    let cancelled = Arc::new(AtomicBool::new(true));
    let cancelled_token = leases.begin_capture().unwrap();
    leases.install(RetainedLease {
        token: cancelled_token,
        value: "cancelled",
        cancelled,
        deadline: Instant::now() + Duration::from_secs(30),
    });
    assert_eq!(
        leases
            .take_for_validation(cancelled_token, Instant::now())
            .err(),
        Some(SelectionError::Cancelled)
    );
    assert!(leases.retained_token().is_none());

    let expired_token = leases.begin_capture().unwrap();
    leases.install(RetainedLease {
        token: expired_token,
        value: "expired",
        cancelled: Arc::new(AtomicBool::new(false)),
        deadline: Instant::now() - Duration::from_secs(1),
    });
    assert_eq!(
        leases
            .take_for_validation(expired_token, Instant::now())
            .err(),
        Some(SelectionError::Expired)
    );
    assert!(leases.retained_token().is_none());
}

#[test]
fn idle_cleanup_drops_cancelled_and_expired_leases() {
    let mut leases = LeaseBook::new();
    let cancelled_token = leases.begin_capture().unwrap();
    leases.install(RetainedLease {
        token: cancelled_token,
        value: "cancelled",
        cancelled: Arc::new(AtomicBool::new(true)),
        deadline: Instant::now() + Duration::from_secs(30),
    });
    assert!(leases.discard_if_inactive(Instant::now()));
    assert!(leases.retained_token().is_none());

    let expired_token = leases.begin_capture().unwrap();
    leases.install(RetainedLease {
        token: expired_token,
        value: "expired",
        cancelled: Arc::new(AtomicBool::new(false)),
        deadline: Instant::now() - Duration::from_secs(1),
    });
    assert!(leases.discard_if_inactive(Instant::now()));
    assert!(leases.retained_token().is_none());
}

#[test]
fn uia_identity_uses_the_registry_token_and_native_identity_uses_the_target_window() {
    let uia_target = FocusTarget::uia(10, 11, 12, test_element_token(7));
    assert!(focus_identity_matches(
        uia_target,
        Some(test_element_token(7)),
        false,
        false,
        true
    ));
    assert!(!focus_identity_matches(
        uia_target,
        Some(test_element_token(8)),
        true,
        true,
        true
    ));
    assert!(!focus_identity_matches(
        uia_target,
        Some(test_element_token(7)),
        false,
        false,
        false
    ));

    let native_target = FocusTarget::win32(10, 11, 12);
    assert!(focus_identity_matches(
        native_target,
        None,
        true,
        true,
        true
    ));
    assert!(!focus_identity_matches(
        native_target,
        Some(test_element_token(7)),
        true,
        false,
        true
    ));
    assert!(!focus_identity_matches(
        native_target,
        None,
        false,
        true,
        true
    ));
}

#[test]
fn mismatched_late_reply_cannot_clear_a_replacement_lease() {
    let mut leases = LeaseBook::new();
    let old = leases.begin_capture().unwrap();
    let new = leases.begin_capture().unwrap();
    leases.install(RetainedLease {
        token: new,
        value: "new",
        cancelled: Arc::new(AtomicBool::new(false)),
        deadline: Instant::now() + Duration::from_secs(30),
    });

    assert!(!leases.discard_matching(old));
    assert!(leases.retained_token() == Some(new));
}

#[test]
fn lease_tokens_stop_at_u64_max_without_wrapping() {
    let mut leases = LeaseBook::<()>::new();
    leases.next_token = Some(u64::MAX);

    let last = leases.begin_capture().unwrap();
    assert_eq!(last.0, u64::MAX);
    assert_eq!(leases.next_token, None);
    assert!(matches!(
        leases.begin_capture(),
        Err(SelectionError::Unavailable)
    ));
    assert_eq!(leases.next_token, None);
}

#[test]
fn bstr_decoding_rejects_unpaired_surrogates_and_preserves_valid_non_bmp_text() {
    let unpaired_high = BSTR::from_wide(&[0xD800]).unwrap();
    let unpaired_low = BSTR::from_wide(&[0xDC00]).unwrap();
    let valid = BSTR::from_wide(&[0x0041, 0xD83D, 0xDE42, 0x0042]).unwrap();

    assert_eq!(
        decode_bstr(&unpaired_high),
        Err(SelectionError::Unavailable)
    );
    assert_eq!(decode_bstr(&unpaired_low), Err(SelectionError::Unavailable));
    assert_eq!(decode_bstr(&valid), Ok("A🙂B".to_owned()));
}

#[test]
fn selection_token_comparison_is_read_only_on_com_failure_and_unknown_token() {
    let mut registry = TokenRegistry::new();
    let first = registry
        .token_for(String::from("first"), |cached, current| {
            Ok(cached == current)
        })
        .unwrap();
    let second = registry
        .token_for(String::from("second"), |cached, current| {
            Ok(cached == current)
        })
        .unwrap();
    let next_token_before = registry.next_token;
    let entries_before = registry
        .entries
        .iter()
        .map(|(token, value)| (*token, value.clone()))
        .collect::<Vec<_>>();

    assert_eq!(
        compare_cached_element(&registry, first, &String::from("focused"), |_, _| {
            Err(SelectionError::Cancelled)
        }),
        Err(SelectionError::Cancelled)
    );
    assert_eq!(
        compare_cached_element(&registry, first, &String::from("focused"), |_, _| {
            Err(SelectionError::Unavailable)
        }),
        Err(SelectionError::Unavailable)
    );
    assert_eq!(
        compare_cached_element(
            &registry,
            first,
            &String::from("second"),
            |cached, current| { Ok::<bool, ()>(cached == current) }
        ),
        Ok(Some(false))
    );
    assert_eq!(
        compare_cached_element(
            &registry,
            test_element_token(999),
            &String::from("first"),
            |cached, current| Ok::<bool, ()>(cached == current)
        ),
        Ok(None)
    );

    assert_eq!(registry.next_token, next_token_before);
    assert_eq!(
        registry
            .entries
            .iter()
            .map(|(token, value)| (*token, value.clone()))
            .collect::<Vec<_>>(),
        entries_before
    );
    assert!(registry.entries.iter().any(|(token, _)| *token == second));
}

#[test]
fn selection_submission_fails_closed_for_full_or_disconnected_worker_queue() {
    let (sender, receiver) = mpsc::sync_channel(1);
    sender.try_send(1_u8).unwrap();
    assert_eq!(
        try_send_selection_request(&sender, 2_u8),
        Err(SelectionError::Unavailable)
    );
    assert_eq!(receiver.try_recv(), Ok(1));

    let (sender, receiver) = mpsc::sync_channel::<u8>(1);
    drop(receiver);
    assert_eq!(
        try_send_selection_request(&sender, 3_u8),
        Err(SelectionError::Unavailable)
    );
}

#[test]
fn read_only_attribute_accepts_only_vt_bool_and_clears_other_variant_kinds() {
    let writable = VariantGuard(unsafe { test_variant(VT_BOOL, 0) });
    assert_eq!(writable.as_bool(), Some(false));
    drop(writable);

    let read_only = VariantGuard(unsafe { test_variant(VT_BOOL, -1) });
    assert_eq!(read_only.as_bool(), Some(true));
    drop(read_only);

    let unsupported = VariantGuard(unsafe { test_variant(VT_EMPTY, 0) });
    assert_eq!(unsupported.as_bool(), None);
    drop(unsupported);

    let reserved = VariantGuard(unsafe { test_reserved_variant() });
    assert_eq!(reserved.as_bool(), None);
    drop(reserved);
}

unsafe fn test_variant(vt: windows::Win32::System::Variant::VARENUM, bool_value: i16) -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: std::mem::ManuallyDrop::new(VARIANT_0_0 {
                vt,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: VARIANT_0_0_0 {
                    boolVal: VARIANT_BOOL(bool_value),
                },
            }),
        },
    }
}

unsafe fn test_reserved_variant() -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: std::mem::ManuallyDrop::new(VARIANT_0_0 {
                vt: VT_UNKNOWN,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: VARIANT_0_0_0 {
                    punkVal: std::mem::ManuallyDrop::new(None),
                },
            }),
        },
    }
}
