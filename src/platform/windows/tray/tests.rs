use super::*;
use liuflow::core::width::CharacterWidth;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetMenuItemCount, GetMenuItemID, GetMenuState, GetMenuStringW, GetSubMenu, IsMenu,
    MF_BYCOMMAND, MF_CHECKED, MF_DISABLED, MF_GRAYED,
};

fn menu_state() -> MenuState {
    MenuState {
        recording: RecordingState::Off,
        enabled: true,
        mode: Mode::Chinese,
        mixed_input: false,
        compatibility_input: false,
        game_mode: false,
        output_script: OutputScript::Traditional,
        startup_mode: Mode::Chinese,
        display_options: super::super::candidate::DisplayOptions::default(),
        character_width: CharacterWidth::Half,
        allow_width_switch: true,
        candidate_opacity_percent: 100,
        typing_sound_enabled: false,
        typing_sound_volume_percent: 30,
    }
}

#[test]
fn diagnostics_menu_can_start_or_stop_even_when_input_is_disabled() {
    for (recording, label) in [
        (RecordingState::Off, "開始診斷記錄"),
        (RecordingState::Recording, "停止診斷記錄"),
        (RecordingState::Interrupted, "結束診斷記錄（記錄已中斷）"),
    ] {
        let menu = build_context_menu(MenuState {
            enabled: false,
            recording,
            ..menu_state()
        })
        .unwrap();
        let mut buffer = [0u16; 32];
        let length = unsafe {
            GetMenuStringW(
                menu.handle(),
                ID_TOGGLE_DIAGNOSTICS,
                buffer.as_mut_ptr(),
                32,
                MF_BYCOMMAND,
            )
        };
        assert_eq!(
            String::from_utf16(&buffer[..length as usize]).unwrap(),
            label
        );
        let flags = unsafe { GetMenuState(menu.handle(), ID_TOGGLE_DIAGNOSTICS, MF_BYCOMMAND) };
        assert_eq!(flags & (MF_DISABLED | MF_GRAYED), 0);
        assert_eq!(flags & MF_CHECKED != 0, recording != RecordingState::Off);
    }
    assert_eq!(
        command_from_menu_id(ID_TOGGLE_DIAGNOSTICS),
        Some(TrayCommand::ToggleDiagnostics)
    );
}

#[test]
fn tray_menu_ids_map_to_distinct_tray_actions() {
    assert_eq!(
        command_from_menu_id(ID_SHOW_MAIN_WINDOW),
        Some(TrayCommand::ShowMainWindow)
    );
    assert_eq!(
        command_from_menu_id(ID_TOGGLE_ENABLED),
        Some(TrayCommand::ToggleEnabled)
    );
    assert_eq!(
        command_from_menu_id(ID_TOGGLE_COMPATIBILITY_INPUT),
        Some(TrayCommand::ToggleCompatibilityInput)
    );
    assert_eq!(
        command_from_menu_id(ID_TOGGLE_GAME_MODE),
        Some(TrayCommand::ToggleGameMode)
    );
    assert_eq!(
        command_from_menu_id(ID_SELECT_CHINESE),
        Some(TrayCommand::SelectChinese)
    );
    assert_eq!(
        command_from_menu_id(ID_SELECT_ENGLISH),
        Some(TrayCommand::SelectEnglish)
    );
    assert_eq!(
        command_from_menu_id(ID_SELECT_SIMPLIFIED_OUTPUT),
        Some(TrayCommand::SelectSimplifiedOutput)
    );
    assert_eq!(
        command_from_menu_id(ID_SELECT_TRADITIONAL_OUTPUT),
        Some(TrayCommand::SelectTraditionalOutput)
    );
    assert_eq!(
        command_from_menu_id(ID_TOGGLE_MIXED_INPUT),
        Some(TrayCommand::ToggleMixedInput)
    );
    assert_eq!(
        command_from_menu_id(ID_TOGGLE_STARTUP_MODE),
        Some(TrayCommand::ToggleStartupMode)
    );
    assert_eq!(
        command_from_menu_id(ID_TOGGLE_SHORT_CODE),
        Some(TrayCommand::ToggleShortCode)
    );
    assert_eq!(
        command_from_menu_id(ID_TOGGLE_PRONUNCIATION),
        Some(TrayCommand::TogglePronunciation)
    );
    assert_eq!(
        command_from_menu_id(ID_TOGGLE_CHARACTER_WIDTH),
        Some(TrayCommand::ToggleCharacterWidth)
    );
    assert_eq!(
        command_from_menu_id(ID_TOGGLE_WIDTH_SHORTCUT),
        Some(TrayCommand::ToggleWidthShortcut)
    );
    assert_eq!(command_from_menu_id(ID_EXIT), Some(TrayCommand::Exit));
    assert_eq!(
        command_from_menu_id(ID_SHOW_ABOUT),
        Some(TrayCommand::About)
    );
    assert_eq!(
        command_from_menu_id(ID_TOGGLE_TYPING_SOUND),
        Some(TrayCommand::ToggleTypingSound)
    );
    for (index, percent) in (0..=100).step_by(10).enumerate() {
        assert_eq!(
            command_from_menu_id(ID_SET_TYPING_SOUND_VOLUME_BASE + index as u32),
            Some(TrayCommand::SetTypingSoundVolume(percent))
        );
    }
    for (index, percent) in (0..=100).step_by(10).enumerate() {
        assert_eq!(
            command_from_menu_id(ID_SET_CANDIDATE_OPACITY_BASE + index as u32),
            Some(TrayCommand::SetCandidateOpacity(percent))
        );
    }
    assert_eq!(command_from_menu_id(0), None);
    assert_eq!(
        command_from_menu_id(ID_SET_CANDIDATE_OPACITY_BASE - 1),
        None
    );
    assert_eq!(
        command_from_menu_id(ID_SET_CANDIDATE_OPACITY_BASE + 11),
        None
    );
    assert_eq!(
        command_from_menu_id(ID_SET_TYPING_SOUND_VOLUME_BASE - 1),
        None
    );
    assert_eq!(
        command_from_menu_id(ID_SET_TYPING_SOUND_VOLUME_BASE + 11),
        None
    );
    for button_id in 1001..=1005 {
        assert_eq!(command_from_menu_id(button_id), None);
    }
}

#[test]
fn mixed_input_menu_item_shows_current_state_and_routes_to_toggle() {
    for (mixed_input, expected_label) in [(false, "混合輸入：關閉"), (true, "混合輸入：開啟")]
    {
        let state = MenuState {
            mixed_input,
            ..menu_state()
        };
        let entry = menu_entries(state)
            .into_iter()
            .find(|entry| entry.id == ID_TOGGLE_MIXED_INPUT)
            .expect("mixed input item should be present");
        assert_eq!(entry.label, expected_label);
        assert_eq!(entry.checked, mixed_input);
        assert_eq!(
            command_from_menu_id(entry.id),
            Some(TrayCommand::ToggleMixedInput)
        );

        let menu = build_context_menu(state).expect("native menu should be created");
        let native_state =
            unsafe { GetMenuState(menu.handle(), ID_TOGGLE_MIXED_INPUT, MF_BYCOMMAND) };
        assert_eq!(native_state & MF_CHECKED != 0, mixed_input);

        let mut native_label = [0u16; 64];
        let label_length = unsafe {
            GetMenuStringW(
                menu.handle(),
                ID_TOGGLE_MIXED_INPUT,
                native_label.as_mut_ptr(),
                native_label.len() as i32,
                MF_BYCOMMAND,
            )
        };
        assert_eq!(
            String::from_utf16(&native_label[..label_length as usize])
                .expect("native menu label should be valid UTF-16"),
            expected_label
        );
    }
}

#[test]
fn candidate_opacity_menu_entries_cover_all_levels_and_check_the_preference() {
    for selected in [0, 30, 100] {
        let entries = opacity_menu_entries(selected);
        assert_eq!(entries.len(), 11);
        for (index, entry) in entries.iter().enumerate() {
            let percent = index as i32 * 10;
            assert_eq!(entry.id, ID_SET_CANDIDATE_OPACITY_BASE + index as u32);
            assert_eq!(
                command_from_menu_id(entry.id),
                Some(TrayCommand::SetCandidateOpacity(percent))
            );
            assert_eq!(entry.checked, percent == selected);
            assert!(!entry.separator);
            assert!(entry.enabled);
        }
        assert_eq!(entries[0].label, "0%（完全透明）");
        assert_eq!(entries[10].label, "100%（完全不透明）");

        let root_entries = menu_entries(MenuState {
            candidate_opacity_percent: selected,
            ..menu_state()
        });
        let opacity_parent = root_entries
            .iter()
            .find(|entry| entry.submenu == Some(SubmenuKind::CandidateOpacity))
            .expect("candidate opacity should appear as a submenu");
        assert_eq!(opacity_parent.label, "候選窗不透明度");
        assert_eq!(opacity_parent.id, 0);
        assert!(!root_entries.iter().any(|entry| {
            (ID_SET_CANDIDATE_OPACITY_BASE..=ID_SET_CANDIDATE_OPACITY_BASE + 10).contains(&entry.id)
        }));
    }
}

#[test]
fn native_candidate_opacity_submenu_is_checked_and_releases_with_its_root() {
    let state = MenuState {
        candidate_opacity_percent: 60,
        typing_sound_enabled: true,
        typing_sound_volume_percent: 70,
        ..menu_state()
    };
    let (root, opacity_child, sound_child) = {
        let menu = build_context_menu(state).expect("native menu should be created");
        let root = menu.handle();
        assert_ne!(unsafe { IsMenu(root) }, 0);
        let parent_index = menu_entries(state)
            .iter()
            .position(|entry| entry.submenu == Some(SubmenuKind::CandidateOpacity))
            .expect("opacity parent should exist");
        let child = unsafe { GetSubMenu(root, parent_index as i32) };
        assert_ne!(child, 0);
        assert_eq!(unsafe { GetMenuItemCount(child) }, 11);
        assert_ne!(
            unsafe { GetMenuState(child, ID_SET_CANDIDATE_OPACITY_BASE + 6, MF_BYCOMMAND) }
                & MF_CHECKED,
            0
        );
        let sound_parent_index = menu_entries(state)
            .iter()
            .position(|entry| entry.submenu == Some(SubmenuKind::TypingSound))
            .expect("typing sound parent should exist");
        let sound_child = unsafe { GetSubMenu(root, sound_parent_index as i32) };
        assert_ne!(sound_child, 0);
        assert_eq!(unsafe { GetMenuItemCount(sound_child) }, 13);
        assert_ne!(
            unsafe { GetMenuState(sound_child, ID_TOGGLE_TYPING_SOUND, MF_BYCOMMAND) } & MF_CHECKED,
            0
        );
        assert_ne!(
            unsafe {
                GetMenuState(
                    sound_child,
                    ID_SET_TYPING_SOUND_VOLUME_BASE + 7,
                    MF_BYCOMMAND,
                )
            } & MF_CHECKED,
            0
        );
        (root, child, sound_child)
    };

    assert_eq!(unsafe { IsMenu(root) }, 0);
    assert_eq!(unsafe { IsMenu(opacity_child) }, 0);
    assert_eq!(unsafe { IsMenu(sound_child) }, 0);
}

#[test]
fn failed_submenu_attach_destroys_the_unowned_child_menu() {
    let child = build_candidate_opacity_menu(40).expect("native child menu should be created");
    let handle = child.handle();
    assert_ne!(unsafe { IsMenu(handle) }, 0);

    assert!(!attach_submenu(0, "candidate opacity", child));

    assert_eq!(unsafe { IsMenu(handle) }, 0);
}

#[test]
fn custom_dictionary_menu_item_is_present_before_exit_and_maps_to_its_action() {
    assert_eq!(
        command_from_menu_id(ID_OPEN_CUSTOM_DICTIONARY),
        Some(TrayCommand::OpenCustomDictionary)
    );

    let entries = menu_entries(menu_state());
    let custom_dictionary_index = entries
        .iter()
        .position(|entry| entry.id == ID_OPEN_CUSTOM_DICTIONARY)
        .expect("custom dictionary menu item should be present");
    let exit_index = entries
        .iter()
        .position(|entry| entry.id == ID_EXIT)
        .expect("exit menu item should be present");

    assert_eq!(entries[custom_dictionary_index].label, "編輯自定詞庫");
    assert!(custom_dictionary_index < exit_index);
}

#[test]
fn native_about_menu_item_is_after_custom_dictionary_before_exit_and_always_enabled() {
    for enabled in [true, false] {
        let menu = build_context_menu(MenuState {
            enabled,
            ..menu_state()
        })
        .expect("native menu should be created");
        let item_count = unsafe { GetMenuItemCount(menu.handle()) };
        let item_id_at = |position| unsafe { GetMenuItemID(menu.handle(), position) };
        let find_position = |id| (0..item_count).find(|position| item_id_at(*position) == id);
        let custom_dictionary_position = find_position(ID_OPEN_CUSTOM_DICTIONARY)
            .expect("native custom dictionary item should be present");
        let about_position = find_position(ID_SHOW_ABOUT).expect("native About item should exist");
        let exit_position = find_position(ID_EXIT).expect("native exit item should be present");

        assert!(
            custom_dictionary_position < about_position && about_position < exit_position,
            "native menu order should be custom dictionary, About, then exit"
        );

        let native_state = unsafe { GetMenuState(menu.handle(), ID_SHOW_ABOUT, MF_BYCOMMAND) };
        assert_eq!(native_state & (MF_DISABLED | MF_GRAYED), 0);

        let mut native_label = [0u16; 64];
        let label_length = unsafe {
            GetMenuStringW(
                menu.handle(),
                ID_SHOW_ABOUT,
                native_label.as_mut_ptr(),
                native_label.len() as i32,
                MF_BYCOMMAND,
            )
        };
        assert_eq!(
            String::from_utf16(&native_label[..label_length as usize])
                .expect("native About label should be valid UTF-16"),
            "關於 LiuFlow"
        );
    }
}

#[test]
fn mode_menu_items_are_present_and_only_the_current_mode_is_checked() {
    for (mode, chinese_checked, english_checked) in
        [(Mode::Chinese, true, false), (Mode::English, false, true)]
    {
        let [chinese, english] = mode_menu_entries(mode);

        assert_eq!(
            (
                chinese.id,
                chinese.label,
                chinese.separator,
                chinese.checked
            ),
            (ID_SELECT_CHINESE, "中文模式", false, chinese_checked)
        );
        assert_eq!(
            (
                english.id,
                english.label,
                english.separator,
                english.checked
            ),
            (ID_SELECT_ENGLISH, "英文模式", false, english_checked)
        );
    }
}

#[test]
fn game_mode_menu_item_reflects_lock_state_and_requires_enabled_input() {
    for (enabled, game_mode, item_enabled) in [
        (true, false, true),
        (true, true, true),
        (false, false, false),
    ] {
        let entries = menu_entries(MenuState {
            enabled,
            mode: Mode::English,
            game_mode,
            ..menu_state()
        });
        let item = entries
            .iter()
            .find(|entry| entry.id == ID_TOGGLE_GAME_MODE)
            .expect("game mode menu item should be present");

        assert_eq!(item.label, "遊戲模式");
        assert_eq!(item.checked, game_mode);
        assert_eq!(item.enabled, item_enabled);
    }
    assert_eq!(
        command_from_menu_id(ID_TOGGLE_GAME_MODE),
        Some(TrayCommand::ToggleGameMode)
    );
}

#[test]
fn output_script_menu_items_are_present_and_only_the_current_script_is_checked() {
    for (script, traditional_checked, simplified_checked) in [
        (OutputScript::Traditional, true, false),
        (OutputScript::Simplified, false, true),
    ] {
        let entries = menu_entries(MenuState {
            output_script: script,
            ..menu_state()
        });
        let traditional = entries
            .iter()
            .find(|entry| entry.id == ID_SELECT_TRADITIONAL_OUTPUT)
            .expect("traditional output item should be present");
        let simplified = entries
            .iter()
            .find(|entry| entry.id == ID_SELECT_SIMPLIFIED_OUTPUT)
            .expect("simplified output item should be present");

        assert_eq!(
            (
                traditional.label,
                traditional.separator,
                traditional.checked
            ),
            ("繁體輸出", false, traditional_checked)
        );
        assert_eq!(
            (simplified.label, simplified.separator, simplified.checked),
            ("簡體輸出", false, simplified_checked)
        );
    }
}

#[test]
fn startup_mode_menu_item_checks_the_selected_startup_preference() {
    for (startup_mode, checked) in [(Mode::Chinese, true), (Mode::English, false)] {
        let entries = menu_entries(MenuState {
            startup_mode,
            ..menu_state()
        });
        let item = entries
            .iter()
            .find(|entry| entry.id == ID_TOGGLE_STARTUP_MODE)
            .expect("startup mode menu item should be present");

        assert_eq!(item.label, "啟動時使用中文模式");
        assert_eq!(item.checked, checked);
        assert_eq!(item.enabled, true);
    }
}

#[test]
fn candidate_hint_menu_items_show_the_current_display_preferences() {
    for (show_short_code, show_pronunciation) in [(true, false), (false, true)] {
        let entries = menu_entries(MenuState {
            display_options: super::super::candidate::DisplayOptions {
                show_short_code,
                show_pronunciation,
            },
            ..menu_state()
        });
        let short_code = entries
            .iter()
            .find(|entry| entry.id == ID_TOGGLE_SHORT_CODE)
            .expect("short code menu item should be present");
        let pronunciation = entries
            .iter()
            .find(|entry| entry.id == ID_TOGGLE_PRONUNCIATION)
            .expect("pronunciation menu item should be present");

        assert_eq!(short_code.label, "顯示短根");
        assert_eq!(short_code.checked, show_short_code);
        assert_eq!(pronunciation.label, "顯示提示注音");
        assert_eq!(pronunciation.checked, show_pronunciation);
    }
}

#[test]
fn typing_sound_menu_has_checked_switch_and_all_volume_levels() {
    let entries = typing_sound_menu_entries(MenuState {
        typing_sound_enabled: true,
        typing_sound_volume_percent: 70,
        ..menu_state()
    });
    assert_eq!(entries.len(), 13);
    assert_eq!(entries[0].label, "啟用打字音");
    assert_eq!(entries[0].id, ID_TOGGLE_TYPING_SOUND);
    assert!(entries[0].checked);
    assert!(entries[1].separator);

    for (index, entry) in entries[2..].iter().enumerate() {
        let percent = index as i32 * 10;
        assert_eq!(entry.id, ID_SET_TYPING_SOUND_VOLUME_BASE + index as u32);
        assert_eq!(entry.checked, percent == 70);
        assert_eq!(
            command_from_menu_id(entry.id),
            Some(TrayCommand::SetTypingSoundVolume(percent))
        );
    }
    assert_eq!(entries[2].label, "0%（靜音）");

    let root = menu_entries(menu_state());
    let parent = root
        .iter()
        .find(|entry| entry.submenu == Some(SubmenuKind::TypingSound))
        .expect("typing sound options should be a real submenu");
    assert_eq!(parent.label, "打字音");
    assert_eq!(parent.id, 0);
    assert!(!root.iter().any(|entry| {
        (ID_SET_TYPING_SOUND_VOLUME_BASE..=ID_SET_TYPING_SOUND_VOLUME_BASE + 10).contains(&entry.id)
    }));
}

#[test]
fn width_menu_items_check_the_current_width_and_shortcut_permission() {
    for (character_width, allow_width_switch, width_checked, shortcut_checked) in [
        (CharacterWidth::Half, true, false, true),
        (CharacterWidth::Full, false, true, false),
    ] {
        let entries = menu_entries(MenuState {
            character_width,
            allow_width_switch,
            ..menu_state()
        });
        let width = entries
            .iter()
            .find(|entry| entry.id == ID_TOGGLE_CHARACTER_WIDTH)
            .expect("width item should be present");
        let shortcut = entries
            .iter()
            .find(|entry| entry.id == ID_TOGGLE_WIDTH_SHORTCUT)
            .expect("width shortcut item should be present");

        assert_eq!(width.label, "全形輸入");
        assert_eq!(width.checked, width_checked);
        assert_eq!(shortcut.label, "允許 Shift+Space 切換全半形");
        assert_eq!(shortcut.checked, shortcut_checked);
    }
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
fn compatibility_input_menu_item_checks_the_saved_preference_and_fits_tooltip_limit() {
    let entries = menu_entries(MenuState {
        compatibility_input: true,
        ..menu_state()
    });
    let item = entries
        .iter()
        .find(|entry| entry.id == ID_TOGGLE_COMPATIBILITY_INPUT)
        .expect("compatibility input item should be present");
    assert_eq!(item.label, "相容輸入");
    assert!(item.checked);
    assert_eq!(
        command_from_menu_id(item.id),
        Some(TrayCommand::ToggleCompatibilityInput)
    );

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
