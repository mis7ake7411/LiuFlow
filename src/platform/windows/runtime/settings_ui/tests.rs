use super::super::ModeSwitchShortcut;
use super::super::tray::TrayCommand;
use super::{
    Action, BN_CLICKED, CBN_SELCHANGE, ID_ABOUT, ID_CANDIDATE_OPACITY, ID_CHARACTER_WIDTH,
    ID_COMPATIBILITY, ID_DIAGNOSTICS, ID_EXIT, ID_FINISH, ID_GAME_MODE, ID_INPUT_MODE,
    ID_MIXED_INPUT, ID_MODE_SHORTCUT, ID_OPEN_DICTIONARY, ID_OUTPUT_SCRIPT, ID_PRONUNCIATION,
    ID_SHORT_CODE, ID_SOUND_ENABLED, ID_SOUND_VOLUME, ID_STARTUP_MODE, ID_TOGGLE,
    ID_WIDTH_SHORTCUT, action_for,
};
use liuflow::core::{
    engine::{Mode, OutputScript},
    width::CharacterWidth,
};
use windows_sys::Win32::{
    System::LibraryLoader::GetModuleHandleW,
    UI::Input::KeyboardAndMouse::IsWindowEnabled,
    UI::WindowsAndMessaging::{
        BM_GETCHECK, CB_GETCOUNT, CB_GETCURSEL, CreateWindowExW, DestroyWindow, GetDlgItem,
        GetWindowTextW, SendMessageW, WS_OVERLAPPED,
    },
};

#[test]
fn native_controls_map_to_existing_preference_commands() {
    let button_actions = [
        (ID_TOGGLE, TrayCommand::ToggleEnabled),
        (ID_MIXED_INPUT, TrayCommand::ToggleMixedInput),
        (ID_COMPATIBILITY, TrayCommand::ToggleCompatibilityInput),
        (ID_GAME_MODE, TrayCommand::ToggleGameMode),
        (ID_WIDTH_SHORTCUT, TrayCommand::ToggleWidthShortcut),
        (ID_SHORT_CODE, TrayCommand::ToggleShortCode),
        (ID_PRONUNCIATION, TrayCommand::TogglePronunciation),
        (ID_SOUND_ENABLED, TrayCommand::ToggleTypingSound),
        (ID_OPEN_DICTIONARY, TrayCommand::OpenCustomDictionary),
        (ID_DIAGNOSTICS, TrayCommand::ToggleDiagnostics),
        (ID_ABOUT, TrayCommand::About),
        (ID_EXIT, TrayCommand::Exit),
    ];

    for (id, command) in button_actions {
        assert_eq!(
            action_for(id, BN_CLICKED, None),
            Some(Action::Dispatch(command)),
            "button control {id} should dispatch its existing command"
        );
    }
    assert_eq!(action_for(ID_FINISH, BN_CLICKED, None), Some(Action::Hide));
}

#[test]
fn selectors_map_each_choice_without_losing_mode_or_script_direction() {
    assert_eq!(
        action_for(ID_INPUT_MODE, CBN_SELCHANGE, Some(0)),
        Some(Action::Dispatch(TrayCommand::SelectChinese))
    );
    assert_eq!(
        action_for(ID_INPUT_MODE, CBN_SELCHANGE, Some(1)),
        Some(Action::Dispatch(TrayCommand::SelectEnglish))
    );
    assert_eq!(
        action_for(ID_OUTPUT_SCRIPT, CBN_SELCHANGE, Some(0)),
        Some(Action::Dispatch(TrayCommand::SelectTraditionalOutput))
    );
    assert_eq!(
        action_for(ID_OUTPUT_SCRIPT, CBN_SELCHANGE, Some(1)),
        Some(Action::Dispatch(TrayCommand::SelectSimplifiedOutput))
    );
    assert_eq!(
        action_for(ID_CHARACTER_WIDTH, CBN_SELCHANGE, Some(0)),
        Some(Action::SetCharacterWidth(CharacterWidth::Half))
    );
    assert_eq!(
        action_for(ID_CHARACTER_WIDTH, CBN_SELCHANGE, Some(1)),
        Some(Action::SetCharacterWidth(CharacterWidth::Full))
    );
    assert_eq!(
        action_for(ID_STARTUP_MODE, CBN_SELCHANGE, Some(0)),
        Some(Action::SetStartupMode(Mode::Chinese))
    );
    assert_eq!(
        action_for(ID_STARTUP_MODE, CBN_SELCHANGE, Some(1)),
        Some(Action::SetStartupMode(Mode::English))
    );
    assert_eq!(
        action_for(ID_MODE_SHORTCUT, CBN_SELCHANGE, Some(0)),
        Some(Action::SetModeSwitchShortcut(ModeSwitchShortcut::ShiftTap))
    );
    assert_eq!(
        action_for(ID_MODE_SHORTCUT, CBN_SELCHANGE, Some(1)),
        Some(Action::SetModeSwitchShortcut(ModeSwitchShortcut::CtrlSpace))
    );
}

#[test]
fn percentage_selectors_expose_every_ten_percent_value_including_edges() {
    for index in 0..=10 {
        assert_eq!(
            action_for(ID_CANDIDATE_OPACITY, CBN_SELCHANGE, Some(index)),
            Some(Action::Dispatch(TrayCommand::SetCandidateOpacity(
                index * 10
            )))
        );
        assert_eq!(
            action_for(ID_SOUND_VOLUME, CBN_SELCHANGE, Some(index)),
            Some(Action::Dispatch(TrayCommand::SetTypingSoundVolume(
                index * 10
            )))
        );
    }
    assert_eq!(
        action_for(ID_CANDIDATE_OPACITY, CBN_SELCHANGE, Some(-1)),
        None
    );
    assert_eq!(action_for(ID_SOUND_VOLUME, CBN_SELCHANGE, Some(11)), None);
}

#[test]
fn controls_ignore_wrong_notifications_unknown_ids_and_unselected_combos() {
    assert_eq!(action_for(ID_GAME_MODE, CBN_SELCHANGE, Some(1)), None);
    assert_eq!(action_for(ID_INPUT_MODE, BN_CLICKED, None), None);
    assert_eq!(action_for(ID_INPUT_MODE, CBN_SELCHANGE, None), None);
    assert_eq!(action_for(usize::MAX, BN_CLICKED, None), None);
}

#[test]
fn selector_item_order_matches_the_displayed_native_choices() {
    assert_eq!(super::mode_item(0), Some("中文"));
    assert_eq!(super::mode_item(1), Some("英文"));
    assert_eq!(super::script_item(0), Some("繁體"));
    assert_eq!(super::script_item(1), Some("簡體"));
    assert_eq!(super::width_item(0), Some("半形"));
    assert_eq!(super::width_item(1), Some("全形"));
    assert_eq!(super::mode_switch_item(0), Some("短按 Shift"));
    assert_eq!(super::mode_switch_item(1), Some("Ctrl+Space"));
}

#[test]
fn close_and_exit_paths_keep_their_distinct_lifecycle() {
    assert_eq!(
        super::close_action(true, false),
        super::CloseAction::Hide,
        "title-bar close should hide when the tray is usable"
    );
    assert_eq!(
        super::close_action(false, false),
        super::CloseAction::Exit,
        "close must exit when the tray failed"
    );
    assert_eq!(
        super::close_action(true, true),
        super::CloseAction::Exit,
        "explicit exit must fully shut down even with a usable tray"
    );
}

#[test]
fn settings_window_placement_fits_common_and_constrained_work_areas() {
    let common = super::placement(super::WorkArea {
        left: 0,
        top: 0,
        right: 1366,
        bottom: 728,
    });
    assert_eq!((common.width, common.height), (840, 480));
    assert_eq!((common.x, common.y), (263, 124));
    assert!(common.x >= 0 && common.y >= 0);
    assert!(common.x + common.width <= 1366);
    assert!(common.y + common.height <= 728);

    let constrained = super::placement(super::WorkArea {
        left: 0,
        top: 0,
        right: 800,
        bottom: 450,
    });
    assert_eq!((constrained.width, constrained.height), (776, 426));
    assert_eq!((constrained.x, constrained.y), (12, 12));
    assert!(constrained.x + constrained.width <= 800);
    assert!(constrained.y + constrained.height <= 450);
}

#[test]
fn native_settings_controls_exist_and_refresh_checks_selectors_and_dynamic_state() {
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        assert_ne!(instance, 0, "test process should have a module handle");
        let parent = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            wide("settings control test").as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            840,
            480,
            0,
            0,
            instance,
            std::ptr::null(),
        );
        assert_ne!(parent, 0, "hidden parent window should be created");

        let mut controls = super::Window::create(instance, parent)
            .expect("settings window should create every native control");
        for id in [
            super::ID_TOGGLE,
            super::ID_EXIT,
            super::ID_INPUT_MODE,
            super::ID_MIXED_INPUT,
            super::ID_MODE_SHORTCUT,
            super::ID_COMPATIBILITY,
            super::ID_GAME_MODE,
            super::ID_STARTUP_MODE,
            super::ID_OUTPUT_SCRIPT,
            super::ID_CHARACTER_WIDTH,
            super::ID_WIDTH_SHORTCUT,
            super::ID_SHORT_CODE,
            super::ID_PRONUNCIATION,
            super::ID_CANDIDATE_OPACITY,
            super::ID_SOUND_ENABLED,
            super::ID_SOUND_VOLUME,
            super::ID_OPEN_DICTIONARY,
            super::ID_DIAGNOSTICS,
            super::ID_ABOUT,
            super::ID_FINISH,
        ] {
            assert_ne!(
                GetDlgItem(parent, id as i32),
                0,
                "missing native control {id}"
            );
        }

        for (id, expected) in [
            (super::ID_INPUT_MODE, 2),
            (super::ID_MODE_SHORTCUT, 2),
            (super::ID_STARTUP_MODE, 2),
            (super::ID_OUTPUT_SCRIPT, 2),
            (super::ID_CHARACTER_WIDTH, 2),
            (super::ID_CANDIDATE_OPACITY, 11),
            (super::ID_SOUND_VOLUME, 11),
        ] {
            let control = GetDlgItem(parent, id as i32);
            assert_eq!(SendMessageW(control, CB_GETCOUNT, 0, 0), expected);
        }

        let view = super::View {
            enabled: false,
            mode: Mode::English,
            mixed_input: true,
            compatibility_input: true,
            compatibility_active: false,
            game_mode: true,
            startup_mode: Mode::Chinese,
            output_script: OutputScript::Simplified,
            character_width: CharacterWidth::Full,
            mode_switch: ModeSwitchShortcut::CtrlSpace,
            allow_width_switch: true,
            show_short_code: true,
            show_pronunciation: false,
            candidate_opacity_percent: 70,
            typing_sound_enabled: true,
            typing_sound_volume_percent: 30,
            diagnostics: super::super::tray::RecordingState::Interrupted,
        };
        let refresh = controls
            .prepare_refresh(view)
            .expect("initial state should refresh every native control");
        refresh.apply();

        assert_eq!(
            SendMessageW(
                GetDlgItem(parent, super::ID_TOGGLE as i32),
                BM_GETCHECK,
                0,
                0
            ),
            0
        );
        assert_eq!(
            SendMessageW(
                GetDlgItem(parent, super::ID_MIXED_INPUT as i32),
                BM_GETCHECK,
                0,
                0
            ),
            1
        );
        assert_eq!(
            SendMessageW(
                GetDlgItem(parent, super::ID_GAME_MODE as i32),
                BM_GETCHECK,
                0,
                0
            ),
            1
        );
        assert_eq!(
            IsWindowEnabled(GetDlgItem(parent, super::ID_GAME_MODE as i32)),
            0
        );
        assert_eq!(
            SendMessageW(
                GetDlgItem(parent, super::ID_INPUT_MODE as i32),
                CB_GETCURSEL,
                0,
                0
            ),
            1
        );
        assert_eq!(
            SendMessageW(
                GetDlgItem(parent, super::ID_OUTPUT_SCRIPT as i32),
                CB_GETCURSEL,
                0,
                0
            ),
            1
        );
        assert_eq!(
            SendMessageW(
                GetDlgItem(parent, super::ID_CANDIDATE_OPACITY as i32),
                CB_GETCURSEL,
                0,
                0
            ),
            7
        );
        assert_eq!(
            SendMessageW(
                GetDlgItem(parent, super::ID_SOUND_VOLUME as i32),
                CB_GETCURSEL,
                0,
                0
            ),
            3
        );

        let mut label = [0u16; 64];
        GetWindowTextW(
            GetDlgItem(parent, super::ID_DIAGNOSTICS as i32),
            label.as_mut_ptr(),
            label.len() as i32,
        );
        let end = label
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(label.len());
        assert_eq!(String::from_utf16(&label[..end]).unwrap(), "結束中斷的記錄");

        assert!(
            controls.prepare_refresh(view).is_none(),
            "unchanged state should not write controls again"
        );
        DestroyWindow(parent);
        drop(controls);
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
