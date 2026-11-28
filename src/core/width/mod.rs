use super::engine::Action;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CharacterWidth {
    #[default]
    Half,
    Full,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShiftSpaceAction {
    NextPage,
    ToggleWidth,
    PassThrough,
}

pub fn widen_ascii(character: char) -> Option<char> {
    match character {
        ' ' => Some('　'),
        '!'..='~' => char::from_u32(character as u32 + 0xfee0),
        _ => None,
    }
}

pub fn shift_space_action(switch_enabled: bool, page_count: usize) -> ShiftSpaceAction {
    if page_count > 1 {
        ShiftSpaceAction::NextPage
    } else if switch_enabled {
        ShiftSpaceAction::ToggleWidth
    } else {
        ShiftSpaceAction::PassThrough
    }
}

pub fn full_width_fallback(
    width: CharacterWidth,
    action: &Action,
    composing_after: bool,
    ascii: Option<char>,
) -> Option<String> {
    if width != CharacterWidth::Full
        || composing_after
        || !matches!(action, Action::PassThrough | Action::CancelledPassThrough)
    {
        return None;
    }

    widen_ascii(ascii?).map(|character| character.to_string())
}
