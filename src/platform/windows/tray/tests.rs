use super::super::runtime::UiCommand;
use super::*;
use liuflow::core::width::CharacterWidth;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetMenuItemCount, GetMenuItemID, GetMenuState, GetMenuStringW, IsMenu, MF_BYCOMMAND,
    MF_BYPOSITION, MF_CHECKED, MF_DISABLED, MF_GRAYED, MF_SEPARATOR,
};

fn menu_state() -> MenuState {
    MenuState {
        enabled: true,
        mode: Mode::Chinese,
        mixed_input: false,
        game_mode: false,
        character_width: CharacterWidth::Half,
    }
}

fn native_item_ids(menu: HMENU) -> Vec<u32> {
    let count = unsafe { GetMenuItemCount(menu) };
    assert!(count >= 0, "native menu should report its item count");
    (0..count)
        .map(|position| unsafe { GetMenuItemID(menu, position) })
        .collect()
}

fn native_label_at(menu: HMENU, position: usize) -> String {
    let mut target = [0u16; 128];
    let length = unsafe {
        GetMenuStringW(
            menu,
            position as u32,
            target.as_mut_ptr(),
            target.len() as i32,
            MF_BYPOSITION,
        )
    };
    String::from_utf16(&target[..length as usize]).expect("native label should be valid UTF-16")
}

fn native_state(menu: HMENU, id: u32) -> u32 {
    unsafe { GetMenuState(menu, id, MF_BYCOMMAND) }
}

fn is_checked(menu: HMENU, id: u32) -> bool {
    native_state(menu, id) & MF_CHECKED != 0
}

fn is_disabled(menu: HMENU, id: u32) -> bool {
    native_state(menu, id) & (MF_DISABLED | MF_GRAYED) != 0
}

#[test]
fn native_tray_menu_has_only_compact_runtime_controls_settings_and_exit() {
    let menu = build_context_menu(MenuState {
        enabled: false,
        mode: Mode::English,
        mixed_input: true,
        game_mode: true,
        character_width: CharacterWidth::Full,
    })
    .expect("native menu should be created");
    let handle = menu.handle();

    assert_ne!(unsafe { IsMenu(handle) }, 0);
    assert_eq!(
        native_item_ids(handle),
        [
            ID_TOGGLE_ENABLED,
            0,
            ID_SELECT_CHINESE,
            ID_SELECT_ENGLISH,
            ID_TOGGLE_MIXED_INPUT,
            ID_TOGGLE_CHARACTER_WIDTH,
            ID_TOGGLE_GAME_MODE,
            0,
            ID_SHOW_MAIN_WINDOW,
            0,
            ID_EXIT,
        ]
    );
    for position in 0..11 {
        let state = unsafe { GetMenuState(handle, position, MF_BYPOSITION) };
        assert_eq!(
            state & MF_SEPARATOR != 0,
            matches!(position, 1 | 7 | 9),
            "separator placement should match the compact menu groups"
        );
    }
    assert_eq!(
        (0..11)
            .map(|position| native_label_at(handle, position))
            .collect::<Vec<_>>(),
        [
            "啟用 LiuFlow",
            "",
            "中文模式",
            "英文模式",
            "混合輸入",
            "全形輸入",
            "遊戲模式",
            "",
            "LiuFlow 設定…",
            "",
            "退出",
        ]
    );

    for (id, command) in [
        (ID_TOGGLE_ENABLED, UiCommand::ToggleEnabled),
        (ID_SELECT_CHINESE, UiCommand::SetInputMode(Mode::Chinese)),
        (ID_SELECT_ENGLISH, UiCommand::SetInputMode(Mode::English)),
        (ID_TOGGLE_MIXED_INPUT, UiCommand::ToggleMixedInput),
        (ID_TOGGLE_CHARACTER_WIDTH, UiCommand::ToggleCharacterWidth),
        (ID_TOGGLE_GAME_MODE, UiCommand::ToggleGameMode),
        (ID_SHOW_MAIN_WINDOW, UiCommand::ShowMainWindow),
        (ID_EXIT, UiCommand::Exit),
    ] {
        assert_eq!(command_from_menu_id(id), Some(command));
    }
    assert_eq!(command_from_menu_id(0), None);
}

#[test]
fn native_menu_checks_current_preferences_and_disables_game_mode_with_input() {
    for (enabled, mode, mixed_input, character_width, game_mode) in [
        (true, Mode::Chinese, false, CharacterWidth::Half, false),
        (false, Mode::English, true, CharacterWidth::Full, true),
        (true, Mode::English, false, CharacterWidth::Half, true),
    ] {
        let menu = build_context_menu(MenuState {
            enabled,
            mode,
            mixed_input,
            character_width,
            game_mode,
        })
        .expect("native menu should be created");
        let handle = menu.handle();

        assert_eq!(
            native_label_at(handle, 0),
            if enabled {
                "停用 LiuFlow"
            } else {
                "啟用 LiuFlow"
            }
        );
        assert_eq!(is_checked(handle, ID_SELECT_CHINESE), mode == Mode::Chinese);
        assert_eq!(is_checked(handle, ID_SELECT_ENGLISH), mode == Mode::English);
        assert_eq!(is_checked(handle, ID_TOGGLE_MIXED_INPUT), mixed_input);
        assert_eq!(
            is_checked(handle, ID_TOGGLE_CHARACTER_WIDTH),
            character_width == CharacterWidth::Full
        );
        assert_eq!(is_checked(handle, ID_TOGGLE_GAME_MODE), game_mode);
        assert_eq!(is_disabled(handle, ID_TOGGLE_GAME_MODE), !enabled);
        assert!(!is_disabled(handle, ID_TOGGLE_ENABLED));
        assert!(!is_disabled(handle, ID_SHOW_MAIN_WINDOW));
        assert!(!is_disabled(handle, ID_EXIT));
    }
}

#[test]
fn dropping_native_tray_menu_releases_its_handle() {
    let handle = {
        let menu = build_context_menu(menu_state()).expect("native menu should be created");
        let handle = menu.handle();
        assert_ne!(unsafe { IsMenu(handle) }, 0);
        handle
    };

    assert_eq!(unsafe { IsMenu(handle) }, 0);
}

#[test]
fn cancelling_track_popup_selection_does_not_dispatch_a_command() {
    let menu = build_context_menu(menu_state()).expect("native menu should be created");
    assert_ne!(unsafe { IsMenu(menu.handle()) }, 0);

    // TrackPopupMenu with TPM_RETURNCMD returns zero when dismissed without a selection.
    assert_eq!(command_from_menu_id(0), None);
}

#[test]
fn tooltip_includes_enabled_mode_and_mixed_input_state() {
    assert_eq!(
        tooltip(
            true,
            Mode::Chinese,
            CharacterWidth::Half,
            false,
            OutputScript::Traditional,
            "關閉"
        ),
        "LiuFlow｜已啟用｜中文模式｜半形｜混合輸入：關閉｜繁體輸出｜相容輸入：關閉"
    );
    assert_eq!(
        tooltip(
            false,
            Mode::English,
            CharacterWidth::Full,
            true,
            OutputScript::Simplified,
            "已啟用"
        ),
        "LiuFlow｜已停用｜英文模式｜全形｜混合輸入：開啟｜簡體輸出｜相容輸入：已啟用"
    );
}

#[test]
fn tooltip_roundtrips_through_the_fixed_native_buffer() {
    let tooltip = tooltip(
        true,
        Mode::Chinese,
        CharacterWidth::Half,
        false,
        OutputScript::Traditional,
        "監測不可用",
    );
    let mut buffer = [0u16; 128];
    assert!(tooltip.encode_utf16().count() <= 127);
    write_tooltip(&mut buffer, &tooltip);
    let terminator = buffer
        .iter()
        .position(|unit| *unit == 0)
        .expect("tooltip should be terminated");
    assert_eq!(
        String::from_utf16(&buffer[..terminator]).expect("tooltip should be valid UTF-16"),
        tooltip
    );
}

#[test]
fn context_menu_notification_requires_this_icon_and_a_menu_event() {
    assert!(is_context_menu_notification(
        ((ICON_ID << 16) | WM_CONTEXTMENU) as isize
    ));
    assert!(is_context_menu_notification(
        ((ICON_ID << 16) | WM_RBUTTONUP) as isize
    ));
    assert!(!is_context_menu_notification(
        ((2 << 16) | WM_CONTEXTMENU) as isize
    ));
    assert!(!is_context_menu_notification(
        ((ICON_ID << 16) | 0x0201) as isize
    ));
}

#[test]
fn tooltip_buffer_is_null_terminated_and_truncated_to_fit() {
    let mut target = [0; 128];
    write_tooltip(&mut target, &"界".repeat(140));

    assert_eq!(target[0], '界' as u16);
    assert_eq!(target[126], '界' as u16);
    assert_eq!(target[127], 0);
}
