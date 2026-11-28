use liuflow::core::{
    engine::{Action, Command},
    width::{
        CharacterWidth, ShiftSpaceAction, full_width_fallback, shift_space_action, widen_ascii,
    },
};

#[test]
fn character_width_defaults_to_half() {
    assert_eq!(CharacterWidth::default(), CharacterWidth::Half);
}

#[test]
fn widen_ascii_maps_every_printable_ascii_character() {
    for code_point in 0x20..=0x7e {
        let ascii = char::from_u32(code_point).unwrap();
        let expected = if ascii == ' ' {
            '　'
        } else {
            char::from_u32(code_point + 0xfee0).unwrap()
        };

        assert_eq!(
            widen_ascii(ascii),
            Some(expected),
            "ASCII U+{code_point:04X}"
        );
    }
}

#[test]
fn widen_ascii_rejects_controls_and_non_ascii() {
    for code_point in [0x00, 0x1f, 0x7f, 0x80, 0x00a0, 0x3000, 0xff21, 0x1f600] {
        let character = char::from_u32(code_point).unwrap();
        assert_eq!(widen_ascii(character), None, "U+{code_point:04X}");
    }
}

#[test]
fn shift_space_paging_takes_priority_over_switch_permission() {
    for enabled in [false, true] {
        assert_eq!(shift_space_action(enabled, 2), ShiftSpaceAction::NextPage);
        assert_eq!(
            shift_space_action(enabled, usize::MAX),
            ShiftSpaceAction::NextPage
        );
    }
}

#[test]
fn shift_space_toggles_only_when_enabled_without_multiple_pages() {
    assert_eq!(shift_space_action(true, 0), ShiftSpaceAction::ToggleWidth);
    assert_eq!(shift_space_action(true, 1), ShiftSpaceAction::ToggleWidth);
    assert_eq!(shift_space_action(false, 0), ShiftSpaceAction::PassThrough);
    assert_eq!(shift_space_action(false, 1), ShiftSpaceAction::PassThrough);
}

#[test]
fn full_width_fallback_widens_only_ascii_for_direct_passthrough_actions() {
    for (ascii, expected) in [
        (' ', "　"),
        ('!', "！"),
        ('A', "Ａ"),
        ('0', "０"),
        ('~', "～"),
    ] {
        assert_eq!(
            full_width_fallback(
                CharacterWidth::Full,
                &Action::PassThrough,
                false,
                Some(ascii),
            ),
            Some(expected.to_owned())
        );
        assert_eq!(
            full_width_fallback(
                CharacterWidth::Full,
                &Action::CancelledPassThrough,
                false,
                Some(ascii),
            ),
            Some(expected.to_owned())
        );
    }
}

#[test]
fn full_width_fallback_rejects_controls_and_non_ascii() {
    for character in ['\n', '\u{7f}', 'é', '　', '😀'] {
        assert_eq!(
            full_width_fallback(
                CharacterWidth::Full,
                &Action::PassThrough,
                false,
                Some(character),
            ),
            None,
            "U+{:04X}",
            character as u32
        );
    }
    assert_eq!(
        full_width_fallback(CharacterWidth::Full, &Action::PassThrough, false, None),
        None
    );
}

#[test]
fn full_width_fallback_preserves_half_width_and_active_composition() {
    for (width, composing_after) in [(CharacterWidth::Half, false), (CharacterWidth::Full, true)] {
        assert_eq!(
            full_width_fallback(width, &Action::PassThrough, composing_after, Some('a')),
            None
        );
    }
}

#[test]
fn full_width_fallback_leaves_engine_owned_actions_unchanged() {
    for action in [
        Action::Updated,
        Action::Cancelled,
        Action::Commit("candidate".to_owned()),
        Action::Command(Command::About),
    ] {
        assert_eq!(
            full_width_fallback(CharacterWidth::Full, &action, false, Some('a')),
            None,
            "action {action:?}"
        );
    }
}
