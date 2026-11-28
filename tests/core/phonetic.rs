use super::phonetic::PhoneticComposition;

#[test]
fn keys_normalize_by_category_and_replacing_a_group_keeps_one_key() {
    let mut composition = PhoneticComposition::default();
    for key in ['8', 'J', 'z', 'q'] {
        assert!(composition.input_key(key));
    }
    assert_eq!(composition.code(), "qj8");
    assert!(composition.input_key('q'));
    assert_eq!(composition.code(), "qj8");
}

#[test]
fn explicit_and_first_tone_complete_until_backspace() {
    let mut composition = PhoneticComposition::default();
    assert!(composition.input_key('z'));
    assert!(composition.input_key('6'));
    assert!(composition.is_ready());
    assert!(!composition.input_key('o'));
    assert!(composition.backspace());
    assert_eq!(composition.code(), "z");
    assert!(!composition.is_ready());

    composition.complete_first_tone();
    assert!(composition.is_ready());
    assert!(composition.backspace());
    assert!(!composition.is_ready());
    assert_eq!(composition.code(), "");
}

#[test]
fn backspace_removes_the_last_normalized_component() {
    let mut composition = PhoneticComposition::default();
    for key in ['z', 'u', '8'] {
        assert!(composition.input_key(key));
    }

    assert!(composition.backspace());
    assert_eq!(composition.code(), "zu");
    assert!(composition.backspace());
    assert_eq!(composition.code(), "z");
    assert!(composition.backspace());
    assert_eq!(composition.code(), "");
    assert!(!composition.backspace());
}
