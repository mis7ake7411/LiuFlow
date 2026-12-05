use super::super::{ModeSwitchShortcut, UiCommand};
use super::{
    BN_CLICKED, CBN_SELCHANGE, ID_ABOUT, ID_CANDIDATE_MAX_WIDTH, ID_CANDIDATE_OPACITY,
    ID_CANDIDATE_ZOOM_DECREASE, ID_CANDIDATE_ZOOM_INCREASE, ID_CHARACTER_WIDTH, ID_COMPATIBILITY,
    ID_DIAGNOSTICS, ID_EXIT, ID_FINISH, ID_GAME_MODE, ID_INPUT_MODE, ID_MIXED_INPUT,
    ID_MODE_SHORTCUT, ID_OPEN_DICTIONARY, ID_OUTPUT_SCRIPT, ID_PRONUNCIATION, ID_SHORT_CODE,
    ID_SOUND_ENABLED, ID_SOUND_VOLUME, ID_STARTUP_MODE, ID_TOGGLE, ID_WIDTH_SHORTCUT, action_for,
};
use liuflow::core::{
    engine::{Command, Mode, OutputScript},
    width::CharacterWidth,
};
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::ClientToScreen,
    System::LibraryLoader::GetModuleHandleW,
    UI::Input::KeyboardAndMouse::IsWindowEnabled,
    UI::WindowsAndMessaging::{
        BM_GETCHECK, CB_GETCOUNT, CB_GETCURSEL, CreateWindowExW, DestroyWindow, GetClientRect,
        GetDlgItem, GetNextDlgTabItem, GetWindowRect, GetWindowTextW, SendMessageW, WS_OVERLAPPED,
        WS_OVERLAPPEDWINDOW,
    },
};

#[test]
fn native_controls_map_to_existing_preference_commands() {
    let button_actions = [
        (ID_TOGGLE, UiCommand::ToggleEnabled),
        (ID_MIXED_INPUT, UiCommand::ToggleMixedInput),
        (ID_COMPATIBILITY, UiCommand::ToggleCompatibilityInput),
        (ID_GAME_MODE, UiCommand::ToggleGameMode),
        (ID_WIDTH_SHORTCUT, UiCommand::ToggleWidthShortcut),
        (ID_SHORT_CODE, UiCommand::ToggleShortCode),
        (ID_PRONUNCIATION, UiCommand::TogglePronunciation),
        (ID_SOUND_ENABLED, UiCommand::ToggleTypingSound),
        (ID_OPEN_DICTIONARY, UiCommand::OpenCustomDictionary),
        (ID_DIAGNOSTICS, UiCommand::ToggleDiagnostics),
        (ID_ABOUT, UiCommand::About),
        (ID_EXIT, UiCommand::Exit),
    ];

    for (id, command) in button_actions {
        assert_eq!(
            action_for(id, BN_CLICKED, None),
            Some(command),
            "button control {id} should dispatch its existing command"
        );
    }
    assert_eq!(
        action_for(ID_FINISH, BN_CLICKED, None),
        Some(UiCommand::Hide)
    );
}

#[test]
fn selectors_map_each_choice_without_losing_mode_or_script_direction() {
    assert_eq!(
        action_for(ID_INPUT_MODE, CBN_SELCHANGE, Some(0)),
        Some(UiCommand::SetInputMode(Mode::Chinese))
    );
    assert_eq!(
        action_for(ID_INPUT_MODE, CBN_SELCHANGE, Some(1)),
        Some(UiCommand::SetInputMode(Mode::English))
    );
    assert_eq!(
        action_for(ID_OUTPUT_SCRIPT, CBN_SELCHANGE, Some(0)),
        Some(UiCommand::SetOutputScript(OutputScript::Traditional))
    );
    assert_eq!(
        action_for(ID_OUTPUT_SCRIPT, CBN_SELCHANGE, Some(1)),
        Some(UiCommand::SetOutputScript(OutputScript::Simplified))
    );
    assert_eq!(
        action_for(ID_CHARACTER_WIDTH, CBN_SELCHANGE, Some(0)),
        Some(UiCommand::SetCharacterWidth(CharacterWidth::Half))
    );
    assert_eq!(
        action_for(ID_CHARACTER_WIDTH, CBN_SELCHANGE, Some(1)),
        Some(UiCommand::SetCharacterWidth(CharacterWidth::Full))
    );
    assert_eq!(
        action_for(ID_STARTUP_MODE, CBN_SELCHANGE, Some(0)),
        Some(UiCommand::SetStartupMode(Mode::Chinese))
    );
    assert_eq!(
        action_for(ID_STARTUP_MODE, CBN_SELCHANGE, Some(1)),
        Some(UiCommand::SetStartupMode(Mode::English))
    );
    assert_eq!(
        action_for(ID_MODE_SHORTCUT, CBN_SELCHANGE, Some(0)),
        Some(UiCommand::SetModeSwitchShortcut(
            ModeSwitchShortcut::ShiftTap
        ))
    );
    assert_eq!(
        action_for(ID_MODE_SHORTCUT, CBN_SELCHANGE, Some(1)),
        Some(UiCommand::SetModeSwitchShortcut(
            ModeSwitchShortcut::CtrlSpace
        ))
    );
}

#[test]
fn percentage_selectors_expose_every_ten_percent_value_including_edges() {
    for index in 0..=10 {
        assert_eq!(
            action_for(ID_CANDIDATE_OPACITY, CBN_SELCHANGE, Some(index)),
            Some(UiCommand::SetCandidateOpacity(index * 10))
        );
        assert_eq!(
            action_for(ID_SOUND_VOLUME, CBN_SELCHANGE, Some(index)),
            Some(UiCommand::SetTypingSoundVolume(index * 10))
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
fn functional_settings_precede_full_width_status_at_common_and_constrained_sizes() {
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        assert_ne!(instance, 0, "test process should have a module handle");

        for (width, height) in [(840, 480), (776, 426)] {
            let parent = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("settings layout test").as_ptr(),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                width,
                height,
                0,
                0,
                instance,
                std::ptr::null(),
            );
            assert_ne!(parent, 0, "hidden parent window should be created");

            let controls = super::Window::create(instance, parent)
                .expect("settings window should create its native controls");
            assert_native_layout(parent, &controls, width, height);

            DestroyWindow(parent);
            drop(controls);
        }
    }
}

fn assert_native_layout(parent: isize, controls: &super::Window, width: i32, height: i32) {
    let [input, options, status_group] = controls
        ._sections
        .map(|section| relative_rect(section, parent));
    let [status, hint, tools] = [
        controls.status_label,
        controls.compatibility_label,
        controls.tools_label,
    ]
    .map(|control| relative_rect(control, parent));
    let buttons = [
        super::ID_OPEN_DICTIONARY,
        super::ID_DIAGNOSTICS,
        super::ID_ABOUT,
    ]
    .map(|id| control_rect(parent, id));
    let mut client = unsafe { std::mem::zeroed::<RECT>() };
    assert_ne!(unsafe { GetClientRect(parent, &mut client) }, 0);

    assert!(input.bottom <= buttons[0].top && options.bottom <= buttons[0].top);
    assert!(
        input.bottom < status.top,
        "functional controls should precede status at {width}x{height}"
    );
    assert_eq!((input.top, input.bottom), (options.top, options.bottom));
    assert_eq!(input.right - input.left, options.right - options.left);
    assert!(input.right < options.left);
    assert!((status_group.left - input.left).abs() <= 1);
    assert!((status_group.right - options.right).abs() <= 1);
    for section in [input, options, status_group] {
        assert!(section.left >= client.left && section.top >= client.top);
        assert!(section.right <= client.right && section.bottom <= client.bottom);
    }
    assert!(status_group.right - status_group.left >= client.right * 9 / 10);
    assert_control_inside(status_group, status, "status label");
    assert!(
        status.bottom - status.top >= 57,
        "status should fit three 19px lines"
    );
    assert_control_inside(input, hint, "compatibility hint");
    assert!(
        hint.bottom - hint.top >= 57,
        "compatibility hint should fit three 19px lines"
    );

    assert!(((tools.top + tools.bottom) - (buttons[0].top + buttons[0].bottom)).abs() <= 2);
    assert!(buttons[0].left >= tools.right && buttons[2].right <= client.right);
    assert!(buttons[0].right < buttons[1].left && buttons[1].right < buttons[2].left);
    assert!(buttons.iter().all(|button| button.top == buttons[0].top
        && button.bottom == buttons[0].bottom
        && button.bottom <= status_group.top));

    assert_controls_inside(
        parent,
        input,
        &[
            super::ID_TOGGLE,
            super::ID_GAME_MODE,
            super::ID_INPUT_MODE,
            super::ID_MIXED_INPUT,
            super::ID_STARTUP_MODE,
            super::ID_OUTPUT_SCRIPT,
            super::ID_CHARACTER_WIDTH,
            super::ID_WIDTH_SHORTCUT,
            super::ID_MODE_SHORTCUT,
            super::ID_COMPATIBILITY,
        ],
        "input settings",
    );
    assert_controls_inside(
        parent,
        options,
        &[
            super::ID_SHORT_CODE,
            super::ID_PRONUNCIATION,
            super::ID_CANDIDATE_ZOOM_DECREASE,
            super::ID_CANDIDATE_ZOOM_PERCENT,
            super::ID_CANDIDATE_ZOOM_INCREASE,
            super::ID_CANDIDATE_MAX_WIDTH,
            super::ID_CANDIDATE_OPACITY,
            super::ID_SOUND_ENABLED,
            super::ID_SOUND_VOLUME,
        ],
        "candidate and sound settings",
    );

    let zoom_button = control_rect(parent, super::ID_CANDIDATE_ZOOM_DECREASE);
    let zoom_percent = control_rect(parent, super::ID_CANDIDATE_ZOOM_PERCENT);
    let zoom_increase = control_rect(parent, super::ID_CANDIDATE_ZOOM_INCREASE);
    let max_width = control_rect(parent, super::ID_CANDIDATE_MAX_WIDTH);
    let opacity = control_rect(parent, super::ID_CANDIDATE_OPACITY);
    let sound = control_rect(parent, super::ID_SOUND_ENABLED);
    let volume = control_rect(parent, super::ID_SOUND_VOLUME);
    assert!(zoom_button.bottom + 3 <= max_width.top);
    assert!(max_width.bottom <= opacity.top);
    assert!(opacity.bottom <= sound.top);
    assert!(sound.bottom <= volume.top);
    assert!(
        zoom_button.right <= zoom_percent.left
            && zoom_percent.right <= zoom_increase.left
            && zoom_increase.right <= options.right
    );
    assert_eq!(
        (zoom_button.top, zoom_button.bottom),
        (zoom_percent.top, zoom_percent.bottom)
    );

    let rows = [
        super::ID_INPUT_MODE,
        super::ID_STARTUP_MODE,
        super::ID_CHARACTER_WIDTH,
        super::ID_MODE_SHORTCUT,
    ]
    .map(|id| control_rect(parent, id));
    assert!(rows.windows(2).all(|pair| pair[0].bottom <= pair[1].top));
    assert!(rows[3].bottom <= control_rect(parent, super::ID_COMPATIBILITY).top);
    assert!(control_rect(parent, super::ID_WIDTH_SHORTCUT).left - rows[2].right >= 8);

    let finish = control_rect(parent, super::ID_FINISH);
    let exit = control_rect(parent, super::ID_EXIT);
    assert!(finish.top >= status_group.bottom && finish.top == exit.top);
    assert!(
        finish.right <= exit.left && exit.right <= client.right && exit.bottom <= client.bottom
    );
}

#[test]
fn candidate_size_actions_map_to_zoom_commands_and_widths() {
    assert_eq!(
        action_for(ID_CANDIDATE_ZOOM_DECREASE, BN_CLICKED, None),
        Some(UiCommand::ChangeCandidateZoom(Command::DecreaseZoom))
    );
    assert_eq!(
        action_for(ID_CANDIDATE_ZOOM_INCREASE, BN_CLICKED, None),
        Some(UiCommand::ChangeCandidateZoom(Command::IncreaseZoom))
    );
    for (index, width, label) in [(0, 320, "窄"), (1, 380, "標準"), (2, 500, "寬")] {
        assert_eq!(
            action_for(ID_CANDIDATE_MAX_WIDTH, CBN_SELCHANGE, Some(index)),
            Some(UiCommand::SetCandidateWidth(width))
        );
        assert_eq!(super::candidate_width_item(index), Some(label));
    }
    assert_eq!(
        action_for(ID_CANDIDATE_MAX_WIDTH, CBN_SELCHANGE, Some(3)),
        None
    );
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
        assert_eq!(
            window_text(GetDlgItem(parent, super::ID_CANDIDATE_ZOOM_DECREASE as i32)),
            "−縮小"
        );
        assert_eq!(
            window_text(GetDlgItem(parent, super::ID_CANDIDATE_ZOOM_INCREASE as i32)),
            "＋放大"
        );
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
            super::ID_CANDIDATE_ZOOM_DECREASE,
            super::ID_CANDIDATE_ZOOM_PERCENT,
            super::ID_CANDIDATE_ZOOM_INCREASE,
            super::ID_CANDIDATE_MAX_WIDTH,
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

        let mode_shortcut = GetDlgItem(parent, super::ID_MODE_SHORTCUT as i32);
        let compatibility = GetDlgItem(parent, super::ID_COMPATIBILITY as i32);
        assert_eq!(GetNextDlgTabItem(parent, mode_shortcut, 0), compatibility);

        for (id, expected) in [
            (super::ID_INPUT_MODE, 2),
            (super::ID_MODE_SHORTCUT, 2),
            (super::ID_STARTUP_MODE, 2),
            (super::ID_OUTPUT_SCRIPT, 2),
            (super::ID_CHARACTER_WIDTH, 2),
            (super::ID_CANDIDATE_MAX_WIDTH, 3),
            (super::ID_CANDIDATE_OPACITY, 11),
            (super::ID_SOUND_VOLUME, 11),
        ] {
            let control = GetDlgItem(parent, id as i32);
            assert_eq!(SendMessageW(control, CB_GETCOUNT, 0, 0), expected);
        }

        let mut view = super::View {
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
            candidate_width: 500,
            candidate_zoom_steps: 12,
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
        assert_eq!(
            SendMessageW(
                GetDlgItem(parent, super::ID_CANDIDATE_MAX_WIDTH as i32),
                CB_GETCURSEL,
                0,
                0
            ),
            2
        );
        assert_eq!(
            window_text(GetDlgItem(parent, super::ID_CANDIDATE_ZOOM_PERCENT as i32)),
            "120%"
        );
        assert_eq!(
            IsWindowEnabled(GetDlgItem(parent, super::ID_CANDIDATE_ZOOM_DECREASE as i32)),
            1
        );
        assert_eq!(
            IsWindowEnabled(GetDlgItem(parent, super::ID_CANDIDATE_ZOOM_INCREASE as i32)),
            1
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

        view.candidate_width = 320;
        view.candidate_zoom_steps = super::super::candidate::MIN_ZOOM_STEPS;
        controls
            .prepare_refresh(view)
            .expect("minimum zoom and width should refresh when reopened")
            .apply();
        assert_eq!(
            SendMessageW(
                GetDlgItem(parent, super::ID_CANDIDATE_MAX_WIDTH as i32),
                CB_GETCURSEL,
                0,
                0
            ),
            0
        );
        assert_eq!(
            window_text(GetDlgItem(parent, super::ID_CANDIDATE_ZOOM_PERCENT as i32)),
            "30%"
        );
        assert_eq!(
            IsWindowEnabled(GetDlgItem(parent, super::ID_CANDIDATE_ZOOM_DECREASE as i32)),
            0
        );
        assert_eq!(
            IsWindowEnabled(GetDlgItem(parent, super::ID_CANDIDATE_ZOOM_INCREASE as i32)),
            1
        );

        view.candidate_zoom_steps = super::super::candidate::MAX_ZOOM_STEPS;
        controls
            .prepare_refresh(view)
            .expect("maximum zoom should refresh its controls")
            .apply();
        assert_eq!(
            window_text(GetDlgItem(parent, super::ID_CANDIDATE_ZOOM_PERCENT as i32)),
            "300%"
        );
        assert_eq!(
            IsWindowEnabled(GetDlgItem(parent, super::ID_CANDIDATE_ZOOM_DECREASE as i32)),
            1
        );
        assert_eq!(
            IsWindowEnabled(GetDlgItem(parent, super::ID_CANDIDATE_ZOOM_INCREASE as i32)),
            0
        );
        DestroyWindow(parent);
        drop(controls);
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn window_text(control: isize) -> String {
    let mut text = [0u16; 64];
    unsafe { GetWindowTextW(control, text.as_mut_ptr(), text.len() as i32) };
    let end = text
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(text.len());
    String::from_utf16(&text[..end]).unwrap()
}

fn relative_rect(control: isize, parent: isize) -> RECT {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    assert_ne!(unsafe { GetWindowRect(control, &mut rect) }, 0);
    let mut origin = POINT { x: 0, y: 0 };
    assert_ne!(unsafe { ClientToScreen(parent, &mut origin) }, 0);
    rect.left -= origin.x;
    rect.right -= origin.x;
    rect.top -= origin.y;
    rect.bottom -= origin.y;
    rect
}

fn control_rect(parent: isize, id: usize) -> RECT {
    relative_rect(unsafe { GetDlgItem(parent, id as i32) }, parent)
}

fn assert_control_inside(section: RECT, control: RECT, role: &str) {
    assert!(
        control.left >= section.left,
        "{role} starts before its section"
    );
    assert!(
        control.right <= section.right,
        "{role} extends past its section"
    );
    assert!(
        control.top >= section.top,
        "{role} starts before its section"
    );
    assert!(
        control.bottom <= section.bottom,
        "{role} extends past its section"
    );
}

fn assert_controls_inside(parent: isize, section: RECT, ids: &[usize], role: &str) {
    for id in ids {
        assert_control_inside(
            section,
            control_rect(parent, *id),
            &format!("{role} control {id}"),
        );
    }
}
