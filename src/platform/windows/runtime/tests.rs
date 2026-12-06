use super::*;
use liuflow::core::{
    dictionary::Dictionary,
    engine::{Action, Command, Key, Mode, OutputScript},
    pinyin::PinyinDictionary,
    settings::{ModeSwitchKey, Settings},
    width::CharacterWidth,
};
use std::{
    fs,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_LSHIFT, VK_TAB};

#[test]
fn foreground_diagnostics_classify_only_the_observed_policy_decision() {
    use super::super::diagnostics::ForegroundState;
    use super::super::input::exclusions::ExclusionDecision;
    use liuflow::core::exclusions::ExclusionReason;

    assert_eq!(
        super::super::diagnostics::instrumentation::foreground_state(ExclusionDecision::Allowed),
        ForegroundState::Eligible
    );
    assert_eq!(
        super::super::diagnostics::instrumentation::foreground_state(ExclusionDecision::Excluded(
            ExclusionReason::WindowTitle
        )),
        ForegroundState::Excluded
    );
    assert_eq!(
        super::super::diagnostics::instrumentation::foreground_state(
            ExclusionDecision::Unavailable
        ),
        ForegroundState::Unavailable
    );
}

#[test]
fn send_diagnostics_record_typed_results_without_text_or_partial_counts() {
    use super::super::diagnostics::SendState;
    use super::super::send_text::{PreparationError, SendError};

    let results = [
        (Ok(()), SendState::Sent),
        (
            Err(SendError::Preparation(PreparationError::TooLarge)),
            SendState::TooLarge,
        ),
        (
            Err(SendError::Preparation(PreparationError::AllocationFailed)),
            SendState::AllocationFailed,
        ),
        (Err(SendError::Cancelled), SendState::Cancelled),
        (Err(SendError::StaleTarget), SendState::Stale),
        (Err(SendError::Partial(0, 5)), SendState::NoEventsAccepted),
        (Err(SendError::Partial(2, 5)), SendState::Partial),
        (
            Err(SendError::Excluded(
                liuflow::core::exclusions::ExclusionReason::Process,
            )),
            SendState::Excluded,
        ),
        (
            Err(SendError::ExclusionUnavailable),
            SendState::ExclusionUnavailable,
        ),
    ];

    for (result, expected) in results {
        assert_eq!(
            super::super::diagnostics::instrumentation::send_state(&result),
            expected
        );
    }
}

pub(in crate::platform::windows) fn test_runtime() -> Runtime {
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"a":["啊"]}}"#)
        .expect("test dictionary should be valid");
    Runtime {
        diagnostics: None,
        last_diagnostic_modes: None,
        engine: Engine::new(dictionary),
        selected_text: selected_text::State::default(),
        executable_path: PathBuf::new(),
        dictionary_path: PathBuf::new(),
        startup_mode: Mode::Chinese,
        observed_compatibility_epoch: None,
        display_options: candidate::DisplayOptions::default(),
        allow_width_switch: true,
        candidate_opacity_percent: 100,
        candidate_applied_opacity_percent: None,
        candidate_opacity_warning: None,
        typing_sound_enabled: false,
        typing_sound_volume_percent: 30,
        excluded_process_patterns: Vec::new(),
        excluded_window_title_patterns: Vec::new(),
        exclusion_rules: liuflow::core::exclusions::ExclusionRules::new(&[], &[]),
        last_exclusion_decision: None,
        typing_sound_queue: super::super::typing_sound::KeySoundQueue::default(),
        typing_sound_warning: None,
        character_width: CharacterWidth::Half,
        full_width_keys: [false; 256],
        game_mode: false,
        game_mode_commands: GameModeCommandRecognizer::default(),
        main_window: 0,
        settings_window: settings_ui::Window::for_test(),
        status_label: 0,
        displayed_labels: Default::default(),
        candidate_window: 0,
        candidate_label: 0,
        hook: 0,
        target: None,
        focus_passthrough: FocusPassThroughGuard::default(),
        pending_commits: PendingCommitQueue::default(),
        pending_commit_warning: None,
        send_queue: Default::default(),
        swallowed_keys: [false; 256],
        command_key_repeat: CommandKeyRepeatState::default(),
        candidate_width: candidate::DEFAULT_POPUP_WIDTH,
        candidate_default_font: 0,
        candidate_zoom_steps: candidate::DEFAULT_ZOOM_STEPS,
        candidate_zoom_preference_steps: candidate::DEFAULT_ZOOM_STEPS,
        candidate_zoom_font: 0,
        focus_event_hook: FocusEventHook::default(),
        modifier_keys_down: [false; 256],
        shift_taps: ShiftTapTracker::default(),
        ctrl_space_keys: CtrlSpaceKeyTracker::default(),
        mode_switch: ModeSwitchShortcut::default(),
        status: String::new(),
        tray: tray::TrayIcon::new(0, 0),
        tray_status: None,
        initialization_warning: None,
        settings_file: super::super::settings_files::SettingsFile::blocked(
            PathBuf::from("test-liuflow.json"),
            "tests must not access settings files".to_owned(),
        ),
        saved_settings: Settings::default(),
        settings_warning: None,
    }
}

fn seed_selected_operation(runtime: &mut Runtime) -> Arc<std::sync::atomic::AtomicBool> {
    runtime
        .selected_text
        .seed_test_operation(Command::SelectedCodesToText)
}

#[test]
fn successful_startup_keeps_the_control_window_hidden() {
    assert!(!should_show_startup_window(true, true));
}

#[test]
fn startup_failures_show_recovery_controls() {
    for (tray_available, input_enabled) in [(false, true), (true, false), (false, false)] {
        assert!(should_show_startup_window(tray_available, input_enabled));
    }
}

#[test]
fn failed_tray_readd_reveals_only_a_hidden_control_window() {
    assert!(should_reveal_main_window_after_tray_readd(false, false));
    assert!(!should_reveal_main_window_after_tray_readd(false, true));
    assert!(!should_reveal_main_window_after_tray_readd(true, false));
}

#[test]
fn tray_readd_failure_preserves_engine_state() {
    for enabled in [false, true] {
        let mut runtime = test_runtime();
        runtime.engine.set_enabled(enabled);
        runtime.engine.toggle_mode();
        runtime.engine.set_mixed_input(true);
        let mode = runtime.engine.mode();
        let mixed_input = runtime.engine.mixed_input();

        assert!(!record_tray_update_result(&mut runtime, true, Err(5)));

        assert_eq!(runtime.engine.enabled(), enabled);
        assert_eq!(runtime.engine.mode(), mode);
        assert_eq!(runtime.engine.mixed_input(), mixed_input);
        assert!(runtime.tray_status.is_some());
    }
}

#[test]
fn compatibility_epoch_change_cancels_only_stale_manual_state_and_pending_gestures() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    let stale = FocusTarget::compatibility(1, 2, 3, 7);
    let fresh = FocusTarget::compatibility(1, 2, 3, 8);
    let strict = FocusTarget::win32(1, 2, 3);
    runtime.target = Some(stale);
    runtime.observed_compatibility_epoch = Some(7);
    for (target, text) in [(stale, "stale"), (fresh, "fresh"), (strict, "strict")] {
        runtime
            .pending_commits
            .enqueue(
                PendingCommit {
                    target,
                    text: text.to_owned(),
                },
                || Ok(()),
            )
            .unwrap();
    }

    assert!(
        !runtime
            .shift_taps
            .update(VK_LSHIFT, true, 10, &mut runtime.modifier_keys_down,)
    );
    assert!(runtime.game_mode_commands.begin_lock_suffix(
        1,
        Some(stale),
        Key::Character('l'),
        b'L' as u16,
    ));
    assert!(runtime.game_mode_commands.is_lock_pending());

    compatibility::synchronize_epoch_for(&mut runtime, Some(8));

    assert_eq!(runtime.observed_compatibility_epoch, Some(8));
    assert_eq!(runtime.engine.code(), None);
    assert_eq!(runtime.target, None);
    assert!(!runtime.game_mode_commands.is_lock_pending());
    assert!(
        !runtime
            .shift_taps
            .update(VK_LSHIFT, false, 20, &mut runtime.modifier_keys_down,)
    );
    assert_eq!(runtime.pending_commits.pop_front().unwrap().text, "fresh");
    assert_eq!(runtime.pending_commits.pop_front().unwrap().text, "strict");
    assert!(runtime.pending_commits.pop_front().is_none());

    runtime.target = Some(fresh);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    compatibility::synchronize_epoch_for(&mut runtime, Some(8));
    assert_eq!(runtime.target, Some(fresh));
    assert_eq!(runtime.engine.code(), Some("a"));
}

#[test]
fn compatibility_epoch_change_resets_gestures_without_composition_but_delayed_notification_does_not()
 {
    let mut runtime = test_runtime();
    runtime.observed_compatibility_epoch = Some(8);
    assert!(
        !runtime
            .shift_taps
            .update(VK_LSHIFT, true, 30, &mut runtime.modifier_keys_down,)
    );
    let strict = FocusTarget::win32(1, 2, 3);
    assert!(runtime.game_mode_commands.begin_lock_suffix(
        1,
        Some(strict),
        Key::Character('l'),
        b'L' as u16,
    ));

    compatibility::synchronize_epoch_for(&mut runtime, Some(9));

    assert!(!runtime.game_mode_commands.is_lock_pending());
    assert!(
        !runtime
            .shift_taps
            .update(VK_LSHIFT, false, 40, &mut runtime.modifier_keys_down,)
    );

    assert!(
        !runtime
            .shift_taps
            .update(VK_LSHIFT, true, 50, &mut runtime.modifier_keys_down,)
    );
    assert!(runtime.game_mode_commands.begin_lock_suffix(
        1,
        Some(strict),
        Key::Character('l'),
        b'L' as u16,
    ));
    compatibility::synchronize_epoch_for(&mut runtime, Some(9));
    assert!(runtime.game_mode_commands.is_lock_pending());
    assert!(
        runtime
            .shift_taps
            .update(VK_LSHIFT, false, 60, &mut runtime.modifier_keys_down,)
    );
}

#[test]
fn compatibility_navigation_cancels_manual_composition_but_preserves_strict_input() {
    for (target, expected_cancel) in [
        (FocusTarget::compatibility(1, 2, 3, 7), true),
        (FocusTarget::win32(1, 2, 3), false),
    ] {
        let mut runtime = test_runtime();
        runtime.engine.set_enabled(true);
        assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
        runtime.target = Some(target);
        runtime
            .pending_commits
            .enqueue(
                PendingCommit {
                    target,
                    text: "待送文字".to_owned(),
                },
                || Ok(()),
            )
            .unwrap();
        let selected_cancelled = seed_selected_operation(&mut runtime);

        compatibility::cancel_navigation_state(&mut runtime, Some(8));
        if expected_cancel {
            assert_eq!(runtime.engine.code(), None);
            assert_eq!(runtime.target, None);
            assert!(runtime.pending_commits.pop_front().is_none());
            assert!(selected_cancelled.load(Ordering::Acquire));
        } else {
            assert_eq!(runtime.engine.code(), Some("a"));
            assert_eq!(runtime.target, Some(target));
            assert!(runtime.pending_commits.pop_front().is_some());
            assert!(!selected_cancelled.load(Ordering::Acquire));
        }
    }
}

#[test]
fn navigation_leaves_strict_composition_and_status_untouched() {
    let _monitor_lock = COMPATIBILITY_MONITOR_TEST_LOCK.lock().unwrap();
    let _monitor = CompatibilityMonitorRestore::activate();
    let epoch = crate::platform::windows::input::compatibility::capture_epoch().unwrap();
    let mut runtime = test_runtime();
    runtime.observed_compatibility_epoch = Some(epoch);
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    let strict = FocusTarget::win32(1, 2, 3);
    runtime.target = Some(strict);
    runtime.status = "keep strict state".to_owned();

    assert!(!compatibility::cancel_for_navigation(
        &mut runtime,
        true,
        VK_TAB as u32,
        crate::platform::windows::input::keyboard::KeyModifiers::default(),
    ));

    let next_epoch = crate::platform::windows::input::compatibility::capture_epoch().unwrap();
    assert_ne!(next_epoch, epoch);
    assert_eq!(runtime.observed_compatibility_epoch, Some(next_epoch));
    assert_eq!(runtime.engine.code(), Some("a"));
    assert_eq!(runtime.target, Some(strict));
    assert_eq!(runtime.status, "keep strict state");
}

#[test]
fn navigation_advances_epoch_without_composition_or_visible_cleanup() {
    let _monitor_lock = COMPATIBILITY_MONITOR_TEST_LOCK.lock().unwrap();
    let _monitor = CompatibilityMonitorRestore::activate();
    let epoch = crate::platform::windows::input::compatibility::capture_epoch().unwrap();
    let mut runtime = test_runtime();
    runtime.observed_compatibility_epoch = Some(epoch);
    let strict = FocusTarget::win32(1, 2, 3);
    runtime.target = Some(strict);
    runtime.status = "keep strict state".to_owned();

    assert!(!compatibility::cancel_for_navigation(
        &mut runtime,
        true,
        VK_TAB as u32,
        crate::platform::windows::input::keyboard::KeyModifiers::default(),
    ));

    let next_epoch = crate::platform::windows::input::compatibility::capture_epoch().unwrap();
    assert_ne!(next_epoch, epoch);
    assert_eq!(runtime.observed_compatibility_epoch, Some(next_epoch));
    assert_eq!(runtime.engine.code(), None);
    assert_eq!(runtime.target, Some(strict));
    assert_eq!(runtime.status, "keep strict state");
}

#[test]
fn strict_only_epoch_change_does_not_request_a_candidate_refresh() {
    let mut runtime = test_runtime();
    runtime.observed_compatibility_epoch = Some(7);
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    let strict = FocusTarget::win32(1, 2, 3);
    runtime.target = Some(strict);
    runtime.status = "keep strict state".to_owned();

    assert!(!compatibility::synchronize_epoch_for(&mut runtime, Some(8)));

    assert_eq!(runtime.observed_compatibility_epoch, Some(8));
    assert_eq!(runtime.engine.code(), Some("a"));
    assert_eq!(runtime.target, Some(strict));
    assert_eq!(runtime.status, "keep strict state");
}

#[test]
fn navigation_cancels_queued_fallback_while_preserving_strict_composition() {
    let _monitor_lock = COMPATIBILITY_MONITOR_TEST_LOCK.lock().unwrap();
    let _monitor = CompatibilityMonitorRestore::activate();
    let epoch = crate::platform::windows::input::compatibility::capture_epoch().unwrap();
    let mut runtime = test_runtime();
    runtime.observed_compatibility_epoch = Some(epoch);
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    let strict = FocusTarget::win32(1, 2, 3);
    let fallback = FocusTarget::compatibility(1, 2, 3, epoch);
    runtime.target = Some(strict);
    runtime.status = "keep strict status until fallback work is cancelled".to_owned();
    for (target, text) in [(fallback, "fallback"), (strict, "strict")] {
        runtime
            .pending_commits
            .enqueue(
                PendingCommit {
                    target,
                    text: text.to_owned(),
                },
                || Ok(()),
            )
            .unwrap();
    }

    assert!(compatibility::cancel_for_navigation(
        &mut runtime,
        true,
        VK_TAB as u32,
        crate::platform::windows::input::keyboard::KeyModifiers::default(),
    ));

    let next_epoch = crate::platform::windows::input::compatibility::capture_epoch().unwrap();
    assert_ne!(next_epoch, epoch);
    assert_eq!(runtime.engine.code(), Some("a"));
    assert_eq!(runtime.target, Some(strict));
    assert_eq!(runtime.pending_commits.pop_front().unwrap().text, "strict");
    assert!(runtime.pending_commits.pop_front().is_none());
    assert!(runtime.status.contains("自訂欄位"));
}

struct CompatibilityMonitorRestore(bool);

static COMPATIBILITY_MONITOR_TEST_LOCK: Mutex<()> = Mutex::new(());

impl CompatibilityMonitorRestore {
    fn activate() -> Self {
        use crate::platform::windows::input::compatibility as input_compatibility;

        let was_enabled = input_compatibility::is_enabled();
        input_compatibility::set_enabled(false);
        input_compatibility::set_enabled(true);
        Self(was_enabled)
    }
}

impl Drop for CompatibilityMonitorRestore {
    fn drop(&mut self) {
        crate::platform::windows::input::compatibility::set_enabled(self.0);
    }
}

#[test]
fn navigation_epoch_prunes_manual_queued_text_without_removing_strict_text() {
    let mut runtime = test_runtime();
    runtime.observed_compatibility_epoch = Some(7);
    let old_manual = FocusTarget::compatibility(1, 2, 3, 7);
    let strict = FocusTarget::win32(4, 5, 6);
    for (target, text) in [(old_manual, "old manual"), (strict, "strict")] {
        runtime
            .pending_commits
            .enqueue(
                PendingCommit {
                    target,
                    text: text.to_owned(),
                },
                || Ok(()),
            )
            .unwrap();
    }

    compatibility::cancel_navigation_state(&mut runtime, Some(8));

    assert_eq!(runtime.pending_commits.pop_front().unwrap().text, "strict");
    assert!(runtime.pending_commits.pop_front().is_none());
}

struct ReloadTestDirectory(PathBuf);

const TEST_PINYI_SOURCE: &str = "VERSION_0.01\nz o 6\nㄈ ㄟ ˊ\nzo6 肥\n";

impl ReloadTestDirectory {
    fn new() -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "liuflow-runtime-reload-{}-{}",
                std::process::id(),
                NEXT_ID.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("cannot create runtime test directory: {error}"),
            }
        }
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ReloadTestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn saved_custom_dictionary_reloads_without_losing_mode_or_queued_text() {
    let directory = ReloadTestDirectory::new();
    let executable = directory.path().join("liuflow.exe");
    let base = directory.path().join("liu.json");
    fs::write(&base, r#"{"chardefs":{"a":["啊"]}}"#).unwrap();
    fs::write(directory.path().join("custom.json"), r#"{"a":["呀"]}"#).unwrap();
    fs::write(directory.path().join("pinyi.txt"), TEST_PINYI_SOURCE).unwrap();

    let mut runtime = test_runtime();
    runtime.executable_path = executable;
    runtime.dictionary_path = base;
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"a":["啊"]}}"#)
        .expect("test dictionary should be valid");
    let (engine, warning) = engine_with_optional_pinyin(dictionary, &runtime.executable_path);
    assert_eq!(warning, None);
    runtime.engine = engine;
    runtime.engine.set_enabled(true);
    runtime.engine.set_mixed_input(true);
    runtime.engine.set_output_script(OutputScript::Simplified);
    for key in [
        Key::Character('\''),
        Key::Character(';'),
        Key::Character('z'),
        Key::Character('o'),
    ] {
        assert_eq!(runtime.engine.process(key), Action::Updated);
    }
    assert_eq!(runtime.engine.code(), Some("';zo"));
    let previous_target = FocusTarget::win32(1, 2, 3);
    runtime.target = Some(previous_target);
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target: previous_target,
                text: "已排隊".to_owned(),
            },
            || Ok(()),
        )
        .unwrap();
    let selected_cancelled = seed_selected_operation(&mut runtime);

    reload_dictionary_state(&mut runtime).expect("saved custom dictionary should reload");

    assert!(selected_cancelled.load(Ordering::Acquire));
    assert!(runtime.engine.enabled());
    assert!(runtime.engine.mixed_input());
    assert_eq!(runtime.engine.output_script(), OutputScript::Simplified);
    assert_eq!(runtime.engine.code(), None);
    assert!(runtime.engine.pinyin_available());
    assert_eq!(
        runtime.engine.query_kind(),
        liuflow::core::engine::QueryKind::Liu
    );
    assert_eq!(runtime.target, None);
    assert_eq!(runtime.pending_commits.pop_front().unwrap().text, "已排隊");
    for key in [
        Key::Character('\''),
        Key::Character(';'),
        Key::Character('z'),
        Key::Character('o'),
        Key::Digit(6),
    ] {
        assert_eq!(runtime.engine.process(key), Action::Updated);
    }
    assert_eq!(runtime.engine.visible_candidates().unwrap(), ["肥"]);
    assert_eq!(
        runtime.engine.process(Key::Digit(0)),
        Action::Commit("肥".to_owned())
    );
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    assert_eq!(runtime.engine.candidates().unwrap(), ["啊", "呀"]);
}

#[test]
fn startup_loads_optional_pinyin_from_beside_the_executable() {
    let directory = ReloadTestDirectory::new();
    let executable = directory.path().join("liuflow.exe");
    fs::write(directory.path().join("pinyi.txt"), TEST_PINYI_SOURCE).unwrap();
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"a":["啊"]}}"#)
        .expect("test dictionary should be valid");

    let (mut engine, warning) = engine_with_optional_pinyin(dictionary, &executable);

    assert_eq!(warning, None);
    assert!(engine.pinyin_available());
    engine.set_enabled(true);
    for key in [
        Key::Character('\''),
        Key::Character(';'),
        Key::Character('z'),
        Key::Character('o'),
        Key::Digit(6),
    ] {
        assert_eq!(engine.process(key), Action::Updated);
    }
    assert_eq!(engine.visible_candidates().unwrap(), ["肥"]);
    assert_eq!(
        engine.process(Key::Digit(0)),
        Action::Commit("肥".to_owned())
    );
}

#[test]
fn missing_optional_pinyin_has_no_warning_and_keeps_ordinary_liu_input() {
    let directory = ReloadTestDirectory::new();
    let executable = directory.path().join("liuflow.exe");
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"a":["啊"]}}"#)
        .expect("test dictionary should be valid");

    let (mut engine, warning) = engine_with_optional_pinyin(dictionary, &executable);

    assert_eq!(warning, None);
    assert!(!engine.pinyin_available());
    engine.set_enabled(true);
    assert_eq!(engine.process(Key::Character('a')), Action::Updated);
    assert_eq!(engine.candidates().unwrap(), ["啊"]);
}

#[test]
fn malformed_optional_pinyin_warns_and_keeps_ordinary_liu_input() {
    let directory = ReloadTestDirectory::new();
    let executable = directory.path().join("liuflow.exe");
    let pinyin_path = directory.path().join("pinyi.txt");
    fs::write(&pinyin_path, "not a pinyi file").unwrap();
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"a":["啊"]}}"#)
        .expect("test dictionary should be valid");

    let (mut engine, warning) = engine_with_optional_pinyin(dictionary, &executable);

    let warning = warning.expect("malformed optional pinyin should warn");
    assert!(warning.contains(&pinyin_path.display().to_string()));
    assert!(warning.contains("not a pinyi file"));
    assert!(warning.contains("同音與注音查詢無法使用"));
    assert!(warning.contains("一般嘸蝦米輸入仍可使用"));
    assert!(!engine.pinyin_available());
    engine.set_enabled(true);
    assert_eq!(engine.process(Key::Character('a')), Action::Updated);
    assert_eq!(engine.candidates().unwrap(), ["啊"]);
}

#[test]
fn invalid_custom_dictionary_does_not_replace_current_engine_entries() {
    let directory = ReloadTestDirectory::new();
    let mut runtime = test_runtime();
    runtime.executable_path = directory.path().join("liuflow.exe");
    runtime.dictionary_path = directory.path().join("liu.json");
    fs::write(&runtime.dictionary_path, r#"{"chardefs":{"a":["new"]}}"#).unwrap();
    fs::write(directory.path().join("custom.json"), "{invalid").unwrap();
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);

    let error = reload_dictionary_state(&mut runtime).expect_err("invalid custom JSON must fail");

    assert!(error.contains("custom.json"));
    assert_eq!(runtime.engine.code(), Some("a"));
    assert_eq!(runtime.engine.candidates().unwrap(), ["啊"]);
}

#[test]
fn mode_switch_shortcut_defaults_to_shift_and_can_be_changed_to_ctrl_space() {
    let mut runtime = test_runtime();

    assert_eq!(runtime.mode_switch, ModeSwitchShortcut::default());
    assert!(runtime.mode_switch.shift_enabled());

    set_mode_switch_shortcut(&mut runtime, ModeSwitchShortcut::CtrlSpace);
    assert_eq!(runtime.mode_switch, ModeSwitchShortcut::CtrlSpace);
    assert!(!runtime.mode_switch.shift_enabled());

    set_mode_switch_shortcut(&mut runtime, ModeSwitchShortcut::ShiftTap);
    assert_eq!(runtime.mode_switch, ModeSwitchShortcut::ShiftTap);
    assert!(runtime.mode_switch.shift_enabled());
}

#[test]
fn clear_pending_commits_cancels_selected_operation_and_normal_queue() {
    let mut runtime = test_runtime();
    let target = FocusTarget::win32(1, 2, 3);
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target,
                text: "ordinary queued text".to_owned(),
            },
            || Ok(()),
        )
        .expect("test commit should be queued");
    let cancelled = seed_selected_operation(&mut runtime);

    clear_pending_commits(&mut runtime);

    assert!(cancelled.load(Ordering::Acquire));
    assert_eq!(runtime.pending_commits.pop_front(), None);
    assert_eq!(runtime.pending_commit_warning, None);
}

#[test]
fn input_mode_change_cancels_selected_operation_through_the_existing_queue_clear() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    let cancelled = seed_selected_operation(&mut runtime);

    select_input_mode_state(&mut runtime, Mode::English);

    assert!(cancelled.load(Ordering::Acquire));
    assert_eq!(runtime.engine.mode(), Mode::English);
}

#[test]
fn changing_shortcut_resets_composition_targets_queues_and_selected_work() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    let target = FocusTarget::win32(1, 2, 3);
    runtime.target = Some(target);
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target,
                text: "待送文字".to_owned(),
            },
            || Ok(()),
        )
        .expect("test commit should be queued");
    runtime.pending_commit_warning = Some("舊佇列警告".to_owned());
    runtime.send_queue.queued_status = Some("佇列狀態".to_owned());
    let cancelled = seed_selected_operation(&mut runtime);
    assert!(
        !runtime
            .shift_taps
            .update(VK_LSHIFT, true, 10, &mut runtime.modifier_keys_down,)
    );

    set_mode_switch_shortcut(&mut runtime, ModeSwitchShortcut::CtrlSpace);

    assert!(runtime.engine.enabled());
    assert_eq!(runtime.engine.mode(), Mode::Chinese);
    assert_eq!(runtime.engine.code(), None);
    assert_eq!(runtime.target, None);
    assert_eq!(runtime.pending_commits.pop_front(), None);
    assert_eq!(runtime.pending_commit_warning, None);
    assert_eq!(runtime.send_queue.queued_status, None);
    assert!(cancelled.load(Ordering::Acquire));
    assert_eq!(runtime.mode_switch, ModeSwitchShortcut::CtrlSpace);
    assert!(
        !runtime
            .shift_taps
            .update(VK_LSHIFT, false, 20, &mut runtime.modifier_keys_down,)
    );
}

#[test]
fn unchanged_settings_selections_preserve_runtime_state_and_do_not_save() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    let target = FocusTarget::win32(1, 2, 3);
    runtime.target = Some(target);
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target,
                text: "待送文字".to_owned(),
            },
            || Ok(()),
        )
        .expect("test commit should be queued");
    runtime.send_queue.queued_status = Some("佇列狀態".to_owned());
    let selected_cancelled = seed_selected_operation(&mut runtime);
    runtime.status = "既有狀態".to_owned();
    runtime.allow_width_switch = false;

    set_startup_mode(&mut runtime, Mode::Chinese);
    set_mode_switch_shortcut(&mut runtime, ModeSwitchShortcut::ShiftTap);
    set_character_width(&mut runtime, CharacterWidth::Half);

    assert_eq!(runtime.status, "既有狀態");
    assert_eq!(runtime.startup_mode, Mode::Chinese);
    assert_eq!(runtime.mode_switch, ModeSwitchShortcut::ShiftTap);
    assert_eq!(runtime.character_width, CharacterWidth::Half);
    assert_eq!(runtime.engine.code(), Some("a"));
    assert_eq!(runtime.target, Some(target));
    assert!(!selected_cancelled.load(Ordering::Acquire));
    assert_eq!(
        runtime.pending_commits.pop_front(),
        Some(PendingCommit {
            target,
            text: "待送文字".to_owned(),
        })
    );
    assert_eq!(
        runtime.send_queue.queued_status.as_deref(),
        Some("佇列狀態")
    );
    assert_eq!(runtime.saved_settings, Settings::default());
    assert_eq!(runtime.settings_warning, None);
}

#[test]
fn mixed_input_change_cancels_selected_operation() {
    let mut runtime = test_runtime();
    let cancelled = seed_selected_operation(&mut runtime);

    toggle_mixed_input_state(&mut runtime);

    assert!(cancelled.load(Ordering::Acquire));
    assert!(runtime.engine.mixed_input());
}

#[test]
fn settings_window_title_is_liu_flow_settings() {
    let title = String::from_utf16(&WINDOW_TITLE[..WINDOW_TITLE.len() - 1])
        .expect("window title should be valid UTF-16");

    assert_eq!(title, "LiuFlow 設定");
}

#[test]
fn app_command_message_ids_round_trip_without_accepting_unknown_ids() {
    for (command, id) in [
        (Command::About, 1),
        (Command::ToggleDiagnostics, 12),
        (Command::ShortWindow, 2),
        (Command::LongWindow, 3),
        (Command::IncreaseZoom, 4),
        (Command::DecreaseZoom, 5),
        (Command::SimplifiedOutput, 6),
        (Command::TraditionalOutput, 7),
        (Command::OpenCustomDictionary, 8),
        (Command::SelectedCodesToText, 9),
        (Command::SelectedTextToCodes, 10),
    ] {
        assert_eq!(command_message_id(command), id);
        assert_eq!(command_from_message_id(id), Some(command));
    }
    for unknown_id in [0, 11, 13, usize::MAX] {
        assert_eq!(command_from_message_id(unknown_id), None);
    }
}

#[test]
fn startup_mode_preference_sets_without_changing_current_input_or_queued_text() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    let focus = FocusTarget::win32(1, 2, 3);
    runtime.target = Some(focus);
    let queued = PendingCommit {
        target: focus,
        text: "已排隊文字".to_owned(),
    };
    runtime
        .pending_commits
        .enqueue(queued, || Ok(()))
        .expect("test commit should be queued");

    assert_eq!(runtime.startup_mode, Mode::Chinese);
    set_startup_mode(&mut runtime, Mode::English);

    assert_eq!(runtime.startup_mode, Mode::English);
    assert!(runtime.engine.enabled());
    assert_eq!(runtime.engine.mode(), Mode::Chinese);
    assert_eq!(runtime.engine.code(), Some("a"));
    assert_eq!(runtime.target, Some(focus));
    assert_eq!(
        runtime.pending_commits.pop_front(),
        Some(PendingCommit {
            target: focus,
            text: "已排隊文字".to_owned(),
        })
    );
}

#[test]
fn startup_settings_apply_preferences_without_enabling_or_restoring_session_state() {
    let directory = ReloadTestDirectory::new();
    let executable = directory.path().join("liuflow.exe");
    fs::write(
        directory.path().join("liuflow.json"),
        r#"{"version":1,"startup_mode":"english","output_script":"simplified","mixed_input":true,"mode_switch":"ctrl_space","candidate_width":500,"candidate_zoom_steps":12,"show_short_code":false,"show_pronunciation":true,"allow_width_switch":false,"candidate_opacity_percent":30,"typing_sound_enabled":true,"typing_sound_volume_percent":70,"excluded_process_patterns":["  C:\\Apps\\client.exe  "],"excluded_window_title_patterns":["  remote desktop  "]}"#,
    )
    .unwrap();
    let loaded = super::super::settings_files::load(&executable);
    let mut runtime = test_runtime();
    runtime.engine.set_pinyin_dictionary(Some(
        PinyinDictionary::from_text(TEST_PINYI_SOURCE).expect("pinyin test data should be valid"),
    ));

    let requested_zoom = apply_startup_settings(&mut runtime, &loaded.settings);

    assert!(!runtime.engine.enabled());
    assert_eq!(runtime.engine.mode(), Mode::English);
    assert_eq!(runtime.engine.output_script(), OutputScript::Simplified);
    assert!(runtime.engine.mixed_input());
    assert!(runtime.engine.pinyin_available());
    assert_eq!(runtime.startup_mode, Mode::English);
    assert!(!runtime.allow_width_switch);
    assert_eq!(runtime.candidate_opacity_percent, 30);
    assert!(runtime.typing_sound_enabled);
    assert_eq!(runtime.typing_sound_volume_percent, 70);
    assert_eq!(
        runtime.excluded_process_patterns,
        [r#"  C:\Apps\client.exe  "#]
    );
    assert_eq!(
        runtime.excluded_window_title_patterns,
        ["  remote desktop  "]
    );
    assert!(!runtime.exclusion_rules.is_empty());
    assert!(!runtime.typing_sound_queue.take_requested());
    assert_eq!(runtime.mode_switch, ModeSwitchShortcut::CtrlSpace);
    assert_eq!(runtime.candidate_width, 500);
    assert_eq!(runtime.candidate_zoom_steps, candidate::DEFAULT_ZOOM_STEPS);
    assert_eq!(runtime.candidate_zoom_preference_steps, 12);
    assert_eq!(requested_zoom, 12);
    assert_eq!(
        runtime.display_options,
        candidate::DisplayOptions {
            show_short_code: false,
            show_pronunciation: true,
        }
    );
    assert_eq!(runtime.engine.code(), None);
    assert_eq!(runtime.pending_commits.pop_front(), None);
    assert!(!runtime.game_mode);
}

#[test]
fn startup_without_exclusion_patterns_keeps_the_compiled_rules_empty() {
    let mut runtime = test_runtime();
    let settings = Settings::default();

    apply_startup_settings(&mut runtime, &settings);

    assert!(runtime.excluded_process_patterns.is_empty());
    assert!(runtime.excluded_window_title_patterns.is_empty());
    assert!(runtime.exclusion_rules.is_empty());
}

#[test]
fn candidate_opacity_startup_failure_retains_the_loaded_preference_for_later_saves() {
    let directory = ReloadTestDirectory::new();
    let executable = directory.path().join("liuflow.exe");
    fs::write(
        directory.path().join("liuflow.json"),
        r#"{"version":1,"candidate_opacity_percent":30}"#,
    )
    .unwrap();
    let loaded = super::super::settings_files::load(&executable);
    let mut runtime = test_runtime();
    runtime.settings_file = loaded.file;
    runtime.saved_settings = loaded.settings.clone();
    runtime.settings_warning = loaded.warning;
    apply_startup_settings(&mut runtime, &loaded.settings);

    assert!(!candidate_settings::apply_opacity(
        &mut runtime,
        30,
        |_, _| { Err("SetLayeredWindowAttributes failed (5)".to_owned()) }
    ));

    assert_eq!(runtime.candidate_opacity_percent, 30);
    assert_eq!(runtime.candidate_applied_opacity_percent, None);
    let warning = runtime
        .candidate_opacity_warning
        .as_deref()
        .expect("a failed startup application should remain visible");
    assert!(warning.contains("候選視窗不透明度"));
    assert!(warning.contains("SetLayeredWindowAttributes failed (5)"));

    runtime.startup_mode = Mode::English;
    persist_preferences(&mut runtime);
    let reloaded = super::super::settings_files::load(&executable);
    assert_eq!(reloaded.settings.candidate_opacity_percent, 30);
    assert_eq!(reloaded.settings.startup_mode, Mode::English);
}

#[test]
fn candidate_size_preferences_save_successful_changes_without_clearing_input_state() {
    let directory = ReloadTestDirectory::new();
    let executable = directory.path().join("liuflow.exe");
    let loaded = super::super::settings_files::load(&executable);
    let mut runtime = test_runtime();
    runtime.settings_file = loaded.file;
    runtime.saved_settings = loaded.settings.clone();
    runtime.settings_warning = loaded.warning;
    runtime.engine = Engine::new(
        Dictionary::from_json_str(r#"{"chardefs":{"a":["甲","乙","丙","丁","戊","己","庚"]}}"#)
            .expect("multi-page dictionary should be valid"),
    );
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    assert_eq!(runtime.engine.process(Key::NextPage), Action::Updated);
    let target = FocusTarget::win32(7, 8, 9);
    runtime.target = Some(target);
    let pending = PendingCommit {
        target,
        text: "待送出的文字".to_owned(),
    };
    runtime
        .pending_commits
        .enqueue(pending, || Ok(()))
        .expect("test commit should be queued");
    let before = (
        runtime.engine.enabled(),
        runtime.engine.mode(),
        runtime.engine.code().map(str::to_owned),
        runtime.engine.candidate_page_info(),
        runtime.target,
    );

    assert!(candidate_settings::set_width_and_persist(
        &mut runtime,
        candidate::SHORT_POPUP_WIDTH
    ));
    assert_eq!(
        runtime.status,
        "候選窗最大寬度已設為 320 px（以 100% 縮放計）。"
    );
    let saved_after_width = super::super::settings_files::load(&executable).settings;
    assert_eq!(saved_after_width.candidate_width, 320);
    assert!(candidate_settings::adjust_zoom_and_persist(
        &mut runtime,
        Command::IncreaseZoom,
        |runtime, next| {
            runtime.candidate_zoom_steps = next;
            Ok(())
        }
    ));
    assert_eq!(runtime.candidate_width, 320);
    assert_eq!(runtime.candidate_zoom_steps, 11);
    assert_eq!(runtime.candidate_zoom_preference_steps, 11);
    assert_eq!(
        (
            runtime.engine.enabled(),
            runtime.engine.mode(),
            runtime.engine.code().map(str::to_owned),
            runtime.engine.candidate_page_info(),
            runtime.target,
        ),
        before
    );
    let pending = runtime
        .pending_commits
        .pop_front()
        .expect("candidate size settings should preserve queued commits");
    assert_eq!(pending.target, target);
    assert_eq!(pending.text, "待送出的文字");

    let saved = super::super::settings_files::load(&executable).settings;
    assert_eq!(saved.candidate_width, 320);
    assert_eq!(saved.candidate_zoom_steps, 11);
}

#[test]
fn failed_or_bounded_candidate_zoom_keeps_actual_and_saved_preferences() {
    let directory = ReloadTestDirectory::new();
    let executable = directory.path().join("liuflow.exe");
    let loaded = super::super::settings_files::load(&executable);
    let mut runtime = test_runtime();
    runtime.settings_file = loaded.file;
    runtime.saved_settings = loaded.settings.clone();
    runtime.settings_warning = loaded.warning;
    runtime.candidate_zoom_preference_steps = 14;
    let mut attempted = Vec::new();

    assert!(!candidate_settings::adjust_zoom_and_persist(
        &mut runtime,
        Command::IncreaseZoom,
        |runtime, next| {
            attempted.push(next);
            assert_eq!(runtime.candidate_zoom_steps, candidate::DEFAULT_ZOOM_STEPS);
            Err(())
        }
    ));
    assert_eq!(attempted, [11]);
    assert_eq!(runtime.candidate_zoom_steps, candidate::DEFAULT_ZOOM_STEPS);
    assert_eq!(runtime.candidate_zoom_preference_steps, 14);
    assert_eq!(runtime.saved_settings, Settings::default());
    assert!(!executable.with_file_name("liuflow.json").exists());
    assert_eq!(runtime.status, "候選視窗字型建立失敗，縮放維持原設定。");

    runtime.candidate_zoom_steps = candidate::MIN_ZOOM_STEPS;
    assert!(!candidate_settings::adjust_zoom_and_persist(
        &mut runtime,
        Command::DecreaseZoom,
        |_, _| panic!("a bounded zoom change must not create a font")
    ));
    assert_eq!(runtime.status, "候選視窗縮放已達 30% 邊界。");
    runtime.candidate_zoom_steps = candidate::MAX_ZOOM_STEPS;
    assert!(!candidate_settings::adjust_zoom_and_persist(
        &mut runtime,
        Command::IncreaseZoom,
        |_, _| panic!("a bounded zoom change must not create a font")
    ));
    assert_eq!(runtime.status, "候選視窗縮放已達 300% 邊界。");
    assert_eq!(runtime.candidate_zoom_preference_steps, 14);
    assert_eq!(runtime.saved_settings, Settings::default());
    assert!(!executable.with_file_name("liuflow.json").exists());
}

#[test]
fn candidate_opacity_selection_saves_successful_values_including_zero() {
    let directory = ReloadTestDirectory::new();
    let executable = directory.path().join("liuflow.exe");
    let loaded = super::super::settings_files::load(&executable);
    let mut runtime = test_runtime();
    runtime.settings_file = loaded.file;
    runtime.saved_settings = loaded.settings.clone();
    runtime.settings_warning = loaded.warning;
    runtime.candidate_opacity_warning = Some("previous opacity warning".to_owned());
    let mut applied = Vec::new();

    assert!(candidate_settings::select_opacity(
        &mut runtime,
        30,
        |window, percent| {
            applied.push((window, percent));
            Ok(())
        }
    ));
    assert_eq!(runtime.candidate_opacity_percent, 30);
    assert_eq!(runtime.candidate_applied_opacity_percent, Some(30));
    assert_eq!(runtime.candidate_opacity_warning, None);
    assert_eq!(runtime.status, "候選視窗不透明度已設為 30%。");
    assert_eq!(applied, [(0, 30)]);
    assert_eq!(
        super::super::settings_files::load(&executable)
            .settings
            .candidate_opacity_percent,
        30
    );

    assert!(candidate_settings::select_opacity(
        &mut runtime,
        0,
        |window, percent| {
            applied.push((window, percent));
            Ok(())
        }
    ));
    assert_eq!(runtime.candidate_opacity_percent, 0);
    assert_eq!(runtime.candidate_applied_opacity_percent, Some(0));
    assert_eq!(applied, [(0, 30), (0, 0)]);
    assert_eq!(
        super::super::settings_files::load(&executable)
            .settings
            .candidate_opacity_percent,
        0
    );
}

#[test]
fn candidate_opacity_failure_does_not_save_a_failed_ui_selection() {
    let directory = ReloadTestDirectory::new();
    let executable = directory.path().join("liuflow.exe");
    let loaded = super::super::settings_files::load(&executable);
    let mut runtime = test_runtime();
    runtime.settings_file = loaded.file;
    runtime.saved_settings = loaded.settings.clone();
    runtime.settings_warning = loaded.warning;
    runtime.startup_mode = Mode::English;
    runtime.status = "保留既有狀態".to_owned();

    assert!(!candidate_settings::select_opacity(
        &mut runtime,
        30,
        |_, _| { Err("native error".to_owned()) }
    ));

    assert_eq!(runtime.candidate_opacity_percent, 100);
    assert_eq!(runtime.candidate_applied_opacity_percent, None);
    assert_eq!(runtime.status, "保留既有狀態");
    assert!(
        runtime
            .candidate_opacity_warning
            .as_deref()
            .is_some_and(|warning| warning.contains("native error"))
    );
    assert_eq!(runtime.saved_settings, Settings::default());
    assert!(!directory.path().join("liuflow.json").exists());
}

#[test]
fn candidate_opacity_cache_skips_confirmed_value_and_retries_after_failure() {
    let mut runtime = test_runtime();
    let mut calls = 0;

    assert!(candidate_settings::apply_opacity(
        &mut runtime,
        100,
        |_, _| {
            calls += 1;
            Ok(())
        }
    ));
    assert!(candidate_settings::apply_opacity(
        &mut runtime,
        100,
        |_, _| {
            calls += 1;
            Ok(())
        }
    ));
    assert_eq!(calls, 1);

    assert!(!candidate_settings::apply_opacity(
        &mut runtime,
        30,
        |_, _| {
            calls += 1;
            Err("temporary failure".to_owned())
        }
    ));
    assert_eq!(runtime.candidate_opacity_percent, 100);
    assert_eq!(runtime.candidate_applied_opacity_percent, None);
    assert!(candidate_settings::apply_opacity(
        &mut runtime,
        30,
        |_, _| {
            calls += 1;
            Ok(())
        }
    ));
    assert_eq!(calls, 3);
    assert_eq!(runtime.candidate_opacity_percent, 30);
    assert_eq!(runtime.candidate_applied_opacity_percent, Some(30));
}

#[test]
fn candidate_opacity_application_preserves_composition_page_target_queue_and_mode() {
    let dictionary =
        Dictionary::from_json_str(r#"{"chardefs":{"a":["啊","阿","吖","呵","錒","嗄","腌"]}}"#)
            .expect("multi-page dictionary should be valid");
    let mut runtime = test_runtime();
    runtime.engine = Engine::new(dictionary);
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    assert_eq!(runtime.engine.process(Key::NextPage), Action::Updated);
    let target = FocusTarget::win32(7, 8, 9);
    runtime.target = Some(target);
    let pending = PendingCommit {
        target,
        text: "待送文字".to_owned(),
    };
    runtime
        .pending_commits
        .enqueue(pending, || Ok(()))
        .expect("test commit should be queued");
    let before = (
        runtime.engine.enabled(),
        runtime.engine.mode(),
        runtime.engine.code().map(str::to_owned),
        runtime.engine.candidate_page_info(),
        runtime.target,
    );

    assert!(candidate_settings::apply_opacity(
        &mut runtime,
        50,
        |_, _| Ok(())
    ));

    assert_eq!(
        (
            runtime.engine.enabled(),
            runtime.engine.mode(),
            runtime.engine.code().map(str::to_owned),
            runtime.engine.candidate_page_info(),
            runtime.target,
        ),
        before
    );
    let pending = runtime
        .pending_commits
        .pop_front()
        .expect("opacity changes should preserve queued commits");
    assert_eq!(pending.target, target);
    assert_eq!(pending.text, "待送文字");
}

#[test]
fn captured_preferences_exclude_current_mode_game_and_input_session_state() {
    let mut runtime = test_runtime();
    runtime.allow_width_switch = false;
    let before = capture_preferences(&runtime);
    assert!(!before.allow_width_switch);
    runtime.engine.set_enabled(true);
    let _discarded_raw_code = runtime.engine.toggle_mode();
    runtime.game_mode = true;
    assert_eq!(runtime.engine.mode(), Mode::English);
    assert_eq!(capture_preferences(&runtime), before);

    runtime.game_mode = false;
    runtime.engine.toggle_mode();
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    let focus = FocusTarget::win32(1, 2, 3);
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target: focus,
                text: "不可保存的待送文字".to_owned(),
            },
            || Ok(()),
        )
        .expect("test commit should be queued");

    assert_eq!(capture_preferences(&runtime), before);
    assert_eq!(runtime.engine.code(), Some("a"));
    assert!(runtime.pending_commits.pop_front().is_some());
}

#[test]
fn changed_preferences_save_and_reload_without_persisting_current_input_mode() {
    let directory = ReloadTestDirectory::new();
    let executable = directory.path().join("liuflow.exe");
    let loaded = super::super::settings_files::load(&executable);
    let mut runtime = test_runtime();
    runtime.settings_file = loaded.file;
    runtime.saved_settings = loaded.settings.clone();
    runtime.settings_warning = loaded.warning;
    apply_startup_settings(&mut runtime, &loaded.settings);

    runtime.startup_mode = Mode::English;
    runtime.engine.set_mixed_input(true);
    runtime.engine.set_output_script(OutputScript::Simplified);
    runtime.mode_switch = ModeSwitchShortcut::CtrlSpace;
    runtime.candidate_width = 500;
    runtime.candidate_zoom_preference_steps = 14;
    runtime.display_options = candidate::DisplayOptions {
        show_short_code: false,
        show_pronunciation: true,
    };
    runtime.allow_width_switch = false;
    runtime.candidate_opacity_percent = 30;
    runtime.typing_sound_enabled = true;
    runtime.typing_sound_volume_percent = 70;
    runtime.excluded_process_patterns = vec![r#"  C:\測試\"我的程式"\client.exe  "#.to_owned()];
    runtime.excluded_window_title_patterns = vec!["  remote desktop  ".to_owned()];
    persist_preferences(&mut runtime);

    let reloaded = super::super::settings_files::load(&executable);
    assert_eq!(
        reloaded.settings,
        Settings {
            startup_mode: Mode::English,
            output_script: OutputScript::Simplified,
            mixed_input: true,
            mode_switch: ModeSwitchKey::CtrlSpace,
            candidate_width: 500,
            candidate_zoom_steps: 14,
            show_short_code: false,
            show_pronunciation: true,
            allow_width_switch: false,
            candidate_opacity_percent: 30,
            typing_sound_enabled: true,
            typing_sound_volume_percent: 70,
            excluded_process_patterns: vec![r#"  C:\測試\"我的程式"\client.exe  "#.to_owned()],
            excluded_window_title_patterns: vec!["  remote desktop  ".to_owned()],
        }
    );
    assert_eq!(runtime.engine.mode(), Mode::Chinese);
    assert_eq!(runtime.saved_settings, reloaded.settings);
    assert_eq!(runtime.settings_warning, None);
    assert_eq!(runtime.engine.code(), None);
    assert_eq!(runtime.pending_commits.pop_front(), None);

    let mut restarted = test_runtime();
    apply_startup_settings(&mut restarted, &reloaded.settings);
    assert!(!restarted.engine.enabled());
}

#[test]
fn unchanged_preferences_do_not_create_a_settings_file() {
    let directory = ReloadTestDirectory::new();
    let executable = directory.path().join("liuflow.exe");
    let loaded = super::super::settings_files::load(&executable);
    let settings_path = loaded.file.path().to_path_buf();
    let mut runtime = test_runtime();
    runtime.settings_file = loaded.file;
    runtime.saved_settings = loaded.settings.clone();
    apply_startup_settings(&mut runtime, &loaded.settings);

    persist_preferences(&mut runtime);

    assert!(!settings_path.exists());
}

#[test]
fn external_settings_edit_is_preserved_and_failed_save_keeps_session_preferences() {
    let directory = ReloadTestDirectory::new();
    let executable = directory.path().join("liuflow.exe");
    let loaded = super::super::settings_files::load(&executable);
    let settings_path = loaded.file.path().to_path_buf();
    let mut runtime = test_runtime();
    runtime.settings_file = loaded.file;
    runtime.saved_settings = loaded.settings.clone();
    apply_startup_settings(&mut runtime, &loaded.settings);
    let external_contents = br#"{"version":1,"startup_mode":"english"}"#;
    fs::write(&settings_path, external_contents).unwrap();
    runtime.startup_mode = Mode::English;
    runtime.engine.set_mixed_input(true);

    persist_preferences(&mut runtime);

    assert_eq!(fs::read(&settings_path).unwrap(), external_contents);
    assert!(runtime.engine.mixed_input());
    assert_eq!(runtime.startup_mode, Mode::English);
    assert_eq!(runtime.saved_settings, Settings::default());
    let warning = runtime
        .settings_warning
        .as_deref()
        .expect("failed saves should remain visible");
    assert!(warning.contains("僅在本次工作階段生效"));
    assert!(warning.contains(&settings_path.display().to_string()));
}

#[test]
fn invalid_startup_settings_are_preserved_and_preferences_remain_session_only() {
    let directory = ReloadTestDirectory::new();
    let executable = directory.path().join("liuflow.exe");
    let settings_path = directory.path().join("liuflow.json");
    let original_contents = b"{not-json";
    fs::write(&settings_path, original_contents).unwrap();
    let loaded = super::super::settings_files::load(&executable);
    let mut runtime = test_runtime();
    runtime.settings_file = loaded.file;
    runtime.saved_settings = loaded.settings.clone();
    runtime.settings_warning = loaded.warning;
    apply_startup_settings(&mut runtime, &loaded.settings);
    runtime.startup_mode = Mode::English;

    persist_preferences(&mut runtime);

    assert_eq!(fs::read(&settings_path).unwrap(), original_contents);
    assert_eq!(runtime.startup_mode, Mode::English);
    let warning = runtime
        .settings_warning
        .as_deref()
        .expect("invalid startup settings should keep a visible warning");
    assert!(warning.contains("僅在本次工作階段生效"));
    assert!(warning.contains(&settings_path.display().to_string()));
}

#[test]
fn a_successful_preference_save_clears_the_settings_warning() {
    let directory = ReloadTestDirectory::new();
    let executable = directory.path().join("liuflow.exe");
    let loaded = super::super::settings_files::load(&executable);
    let mut runtime = test_runtime();
    runtime.settings_file = loaded.file;
    runtime.saved_settings = loaded.settings.clone();
    runtime.settings_warning = Some("previous transient save warning".to_owned());
    runtime.startup_mode = Mode::English;

    persist_preferences(&mut runtime);

    assert_eq!(runtime.settings_warning, None);
    assert_eq!(
        super::super::settings_files::load(&executable)
            .settings
            .startup_mode,
        Mode::English
    );
}

#[test]
fn candidate_hint_preferences_toggle_without_clearing_composition_or_queue() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    let focus = FocusTarget::win32(4, 5, 6);
    runtime.target = Some(focus);
    let queued = PendingCommit {
        target: focus,
        text: "保留佇列".to_owned(),
    };
    runtime
        .pending_commits
        .enqueue(queued, || Ok(()))
        .expect("test commit should be queued");

    toggle_short_code_state(&mut runtime);
    toggle_pronunciation_state(&mut runtime);

    assert_eq!(
        runtime.display_options,
        candidate::DisplayOptions {
            show_short_code: false,
            show_pronunciation: true,
        }
    );
    assert!(runtime.engine.enabled());
    assert_eq!(runtime.engine.mode(), Mode::Chinese);
    assert_eq!(runtime.engine.code(), Some("a"));
    assert_eq!(runtime.target, Some(focus));
    assert_eq!(runtime.hook, 0);
    assert_eq!(
        runtime.pending_commits.pop_front(),
        Some(PendingCommit {
            target: focus,
            text: "保留佇列".to_owned(),
        })
    );
}

#[test]
fn character_width_toggle_preserves_composition_page_target_queue_and_mode() {
    let dictionary =
        Dictionary::from_json_str(r#"{"chardefs":{"a":["啊","阿","吖","呵","錒","嗄","腌"]}}"#)
            .expect("multi-page dictionary should be valid");
    let mut runtime = test_runtime();
    runtime.engine = Engine::new(dictionary);
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    assert_eq!(runtime.engine.candidate_page_info(), (0, 2));
    assert_eq!(runtime.engine.process(Key::NextPage), Action::Updated);
    assert_eq!(runtime.engine.candidate_page_info(), (1, 2));
    let focus = FocusTarget::win32(7, 8, 9);
    runtime.target = Some(focus);
    let pending = PendingCommit {
        target: focus,
        text: "待送文字".to_owned(),
    };
    runtime
        .pending_commits
        .enqueue(pending, || Ok(()))
        .expect("test commit should be queued");
    let selected_cancelled = seed_selected_operation(&mut runtime);
    let code = runtime.engine.code().map(str::to_owned);
    let mode = runtime.engine.mode();

    toggle_character_width_state(&mut runtime);

    assert!(selected_cancelled.load(Ordering::Acquire));
    assert_eq!(runtime.character_width, CharacterWidth::Full);
    assert!(runtime.engine.enabled());
    assert_eq!(runtime.engine.mode(), mode);
    assert_eq!(runtime.engine.code(), code.as_deref());
    assert_eq!(runtime.engine.candidate_page_info(), (1, 2));
    assert_eq!(runtime.target, Some(focus));
    assert_eq!(
        runtime.pending_commits.pop_front(),
        Some(PendingCommit {
            target: focus,
            text: "待送文字".to_owned(),
        })
    );
    assert_eq!(capture_preferences(&runtime), Settings::default());
}

#[test]
fn width_shortcut_permission_persists_while_current_width_stays_session_only() {
    let directory = ReloadTestDirectory::new();
    let executable = directory.path().join("liuflow.exe");
    let loaded = super::super::settings_files::load(&executable);
    let mut runtime = test_runtime();
    runtime.settings_file = loaded.file;
    runtime.saved_settings = loaded.settings.clone();
    apply_startup_settings(&mut runtime, &loaded.settings);

    runtime.character_width = CharacterWidth::Full;
    let selected_cancelled = seed_selected_operation(&mut runtime);
    toggle_width_shortcut_state(&mut runtime);
    assert!(selected_cancelled.load(Ordering::Acquire));
    persist_preferences(&mut runtime);

    let reloaded = super::super::settings_files::load(&executable);
    assert!(!reloaded.settings.allow_width_switch);
    assert_eq!(runtime.character_width, CharacterWidth::Full);
    assert_eq!(runtime.saved_settings.allow_width_switch, false);
    assert_eq!(capture_preferences(&runtime).allow_width_switch, false);
}

#[test]
fn input_state_shows_current_script_and_fits_the_longest_combination() {
    let mut runtime = test_runtime();

    assert_eq!(
        format_input_state(&runtime),
        "模式：中文／半形｜繁體｜混合：關｜切換：Shift"
    );
    assert_eq!(
        output_script_status(runtime.engine.output_script()),
        "輸出字形已切換為繁體。"
    );
    let _discarded_raw_code = runtime.engine.toggle_mode();
    runtime.engine.set_mixed_input(true);
    runtime.engine.set_output_script(OutputScript::Simplified);
    runtime.mode_switch = ModeSwitchShortcut::CtrlSpace;
    runtime.character_width = CharacterWidth::Full;
    let longest_input_state = format_input_state(&runtime);
    assert_eq!(
        longest_input_state,
        "模式：英文／全形｜簡體｜混合：開｜切換：Ctrl+Space"
    );
    assert_eq!(longest_input_state.chars().count(), 30);
    assert_eq!(
        output_script_status(runtime.engine.output_script()),
        "輸出字形已切換為簡體。"
    );
}

#[test]
fn changing_output_script_clears_stale_input_state_and_preserves_queued_text() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    let focus = FocusTarget::win32(1, 2, 3);
    runtime.target = Some(focus);
    runtime.focus_passthrough.block_after_passthrough(
        super::super::input::focus::FocusObservation::Editable(focus),
        0,
    );
    assert!(runtime.game_mode_commands.begin_lock_suffix(
        1,
        Some(focus),
        Key::Character('l'),
        'L' as u16,
    ));
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target: focus,
                text: "already converted".to_owned(),
            },
            || Ok(()),
        )
        .expect("test commit should be queued");
    let selected_cancelled = seed_selected_operation(&mut runtime);

    select_output_script_state(&mut runtime, OutputScript::Simplified);

    assert!(selected_cancelled.load(Ordering::Acquire));
    assert_eq!(runtime.engine.output_script(), OutputScript::Simplified);
    assert_eq!(runtime.status, "輸出字形已切換為簡體。");
    assert_eq!(runtime.engine.code(), None);
    assert_eq!(runtime.target, None);
    assert!(!runtime.game_mode_commands.is_lock_pending());
    assert!(!runtime.focus_passthrough.must_pass_through(
        super::super::input::focus::FocusObservation::Editable(focus)
    ));
    let queued = runtime
        .pending_commits
        .pop_front()
        .expect("script changes must preserve queued commits");
    assert_eq!(queued.target, focus);
    assert_eq!(queued.text, "already converted");
    assert_eq!(runtime.engine.mode(), Mode::Chinese);
    assert!(!runtime.game_mode);
}

#[test]
fn selecting_the_current_output_script_preserves_composition_and_target() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    let focus = FocusTarget::win32(1, 2, 3);
    runtime.target = Some(focus);
    runtime.focus_passthrough.block_after_passthrough(
        super::super::input::focus::FocusObservation::Editable(focus),
        0,
    );
    assert!(runtime.game_mode_commands.begin_lock_suffix(
        1,
        Some(focus),
        Key::Character('l'),
        'L' as u16,
    ));

    select_output_script_state(&mut runtime, OutputScript::Traditional);

    assert_eq!(runtime.engine.output_script(), OutputScript::Traditional);
    assert_eq!(runtime.engine.code(), Some("a"));
    assert_eq!(runtime.target, Some(focus));
    assert!(runtime.game_mode_commands.is_lock_pending());
    assert!(runtime.focus_passthrough.must_pass_through(
        super::super::input::focus::FocusObservation::Editable(focus)
    ));
}

#[test]
fn game_mode_transition_clears_input_state_and_unlocks_in_english() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    let focus = FocusTarget::win32(1, 2, 3);
    runtime.target = Some(focus);
    runtime.focus_passthrough.block_after_passthrough(
        super::super::input::focus::FocusObservation::Editable(focus),
        0,
    );
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target: focus,
                text: "queued".to_owned(),
            },
            || Ok(()),
        )
        .expect("test commit should be queued");
    runtime.pending_commit_warning = Some("warning".to_owned());

    assert!(set_game_mode(&mut runtime, true));
    assert!(runtime.game_mode);
    assert_eq!(runtime.engine.mode(), Mode::English);
    assert_eq!(runtime.engine.code(), None);
    assert_eq!(runtime.target, None);
    assert_eq!(runtime.pending_commits.pop_front(), None);
    assert_eq!(runtime.pending_commit_warning, None);
    assert!(!runtime.focus_passthrough.must_pass_through(
        super::super::input::focus::FocusObservation::Editable(focus)
    ));

    assert!(!set_game_mode(&mut runtime, true));
    assert!(set_game_mode(&mut runtime, false));
    assert!(!runtime.game_mode);
    assert_eq!(runtime.engine.mode(), Mode::English);
    assert!(!set_game_mode(&mut runtime, false));
}

#[test]
fn explicit_mode_selection_exits_game_mode_and_applies_the_selected_mode() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    assert!(set_game_mode(&mut runtime, true));

    select_input_mode_state(&mut runtime, Mode::Chinese);
    assert!(!runtime.game_mode);
    assert_eq!(runtime.engine.mode(), Mode::Chinese);

    assert!(set_game_mode(&mut runtime, true));
    select_input_mode_state(&mut runtime, Mode::English);
    assert!(!runtime.game_mode);
    assert_eq!(runtime.engine.mode(), Mode::English);
}

#[test]
fn disabling_input_resets_game_mode_without_changing_english_mode() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    set_game_mode(&mut runtime, true);

    reset_game_mode(&mut runtime);

    assert!(!runtime.game_mode);
    assert_eq!(runtime.engine.mode(), Mode::English);
}

#[test]
fn repeated_unlock_does_not_change_an_explicitly_selected_chinese_mode() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    assert!(!set_game_mode(&mut runtime, false));
    assert_eq!(runtime.engine.mode(), Mode::Chinese);
    assert!(!runtime.game_mode);
}

#[test]
fn command_repeat_state_swallow_finishing_key_until_its_key_up() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_OEM_MINUS, VK_OEM_PLUS};

    for finishing_key in [VK_OEM_PLUS as usize, VK_OEM_MINUS as usize] {
        let mut state = CommandKeyRepeatState::default();
        state.begin(finishing_key);

        assert!(state.swallows_keydown(finishing_key));
        assert!(!state.swallows_keydown(0x41));
        assert!(!state.release(0x41));
        assert!(state.swallows_keydown(finishing_key));
        assert!(state.release(finishing_key));
        assert!(!state.swallows_keydown(finishing_key));
    }
}

#[test]
fn dictionary_defaults_to_file_beside_executable() {
    let executable = PathBuf::from(r"C:\Portable App\liuflow.exe");

    assert_eq!(
        dictionary_path_from(&executable, None),
        PathBuf::from(r"C:\Portable App\liu.json")
    );
}

#[test]
fn explicit_dictionary_path_overrides_adjacent_file() {
    let executable = PathBuf::from(r"C:\Portable App\liuflow.exe");
    let dictionary = PathBuf::from(r"D:\字庫\custom.json");

    assert_eq!(
        dictionary_path_from(&executable, Some(dictionary.clone())),
        dictionary
    );
}

#[test]
fn custom_dictionary_warning_includes_the_path_and_reason_only_when_ignored() {
    let path = PathBuf::from(r"C:\Portable App\custom.json");
    let warning = custom_dictionary_warning(&dictionary_files::CustomJsonLoad::Ignored {
        path: path.clone(),
        reason: "invalid schema".to_owned(),
    })
    .expect("ignored custom dictionaries should produce a startup warning");

    assert!(warning.contains(&path.display().to_string()));
    assert!(warning.contains("invalid schema"));
    assert!(warning.contains("程式將繼續啟動"));
    assert_eq!(
        custom_dictionary_warning(&dictionary_files::CustomJsonLoad::Absent { path: path.clone() }),
        None
    );
    assert_eq!(
        custom_dictionary_warning(&dictionary_files::CustomJsonLoad::Loaded { path }),
        None
    );
}

#[test]
fn button_command_requires_click_notification_and_matching_window() {
    let button = 123 as HWND;
    let click_command = ((BN_CLICKED as WPARAM) << 16) | settings_ui::ID_INPUT_MODE as WPARAM;

    assert!(is_button_click(click_command, button as LPARAM, button));
    assert!(!is_button_click(click_command, 0, button));
    assert!(!is_button_click(
        click_command,
        (button + 1) as LPARAM,
        button
    ));
    assert!(!is_button_click(
        click_command | (1 << 16),
        button as LPARAM,
        button
    ));
    assert!(!is_button_click(
        settings_ui::ID_INPUT_MODE as WPARAM,
        0,
        button
    ));
    assert!(!is_button_click(click_command, button as LPARAM, 0));
}

#[test]
fn tray_failure_is_first_and_status_stays_within_three_lines() {
    let status = format_window_status(
        "已啟用。",
        "模式：中文；混合輸入：關閉",
        true,
        Some("系統匣圖示新增失敗（Windows 錯誤碼 5）。"),
    );

    let lines: Vec<_> = status.lines().collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0], "系統匣圖示新增失敗（Windows 錯誤碼 5）。");
    assert_eq!(lines[1], "模式：中文；混合輸入：關閉");
    assert_eq!(lines[2], "已啟用。");
    assert!(!status.contains("空白提交首候選"));
}

#[test]
fn tray_and_settings_warnings_share_the_first_status_line() {
    let warning = merge_visible_warnings(
        Some("系統匣圖示新增失敗（Windows 錯誤碼 5）。"),
        Some("偏好設定僅在本次工作階段生效；無法保存設定檔 C:\\LiuFlow\\liuflow.json。"),
        Some("initialization warning"),
        Some("候選視窗不透明度套用失敗：Windows 錯誤碼 5。"),
        Some("打字音播放失敗。"),
    )
    .expect("either warning should be visible");
    let status = format_window_status(
        "已啟用。",
        "模式：中文；混合輸入：關閉",
        true,
        Some(&warning),
    );
    let lines: Vec<_> = status.lines().collect();

    assert_eq!(lines.len(), 3);
    assert!(lines[0].contains("系統匣圖示新增失敗"));
    assert!(lines[0].contains("initialization warning"));
    assert!(lines[0].contains("偏好設定僅在本次工作階段生效"));
    assert!(lines[0].contains("候選視窗不透明度套用失敗"));
    assert!(lines[0].contains("打字音播放失敗"));
    assert_eq!(lines[1], "模式：中文；混合輸入：關閉");
    assert_eq!(lines[2], "已啟用。");
}

#[test]
fn typing_sound_controls_preview_cancel_requests_save_and_preserve_input_state() {
    let dictionary =
        Dictionary::from_json_str(r#"{"chardefs":{"a":["啊","阿","吖","呵","錒","嗄","腌"]}}"#)
            .expect("multi-page dictionary should be valid");
    let directory = ReloadTestDirectory::new();
    let executable = directory.path().join("liuflow.exe");
    let loaded = super::super::settings_files::load(&executable);
    let mut runtime = test_runtime();
    runtime.engine = Engine::new(dictionary);
    runtime.engine.set_enabled(true);
    runtime.settings_file = loaded.file;
    runtime.saved_settings = loaded.settings.clone();
    runtime.settings_warning = loaded.warning;
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    assert_eq!(runtime.engine.process(Key::NextPage), Action::Updated);
    let target = FocusTarget::win32(7, 8, 9);
    runtime.target = Some(target);
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target,
                text: "待送文字".to_owned(),
            },
            || Ok(()),
        )
        .expect("test commit should be queued");
    let before = (
        runtime.engine.enabled(),
        runtime.engine.mode(),
        runtime.engine.code().map(str::to_owned),
        runtime.engine.candidate_page_info(),
        runtime.target,
    );
    assert!(runtime.typing_sound_queue.observe_key(65, true, true, 30));

    let mut played = Vec::new();
    let mut stopped = 0;
    assert!(apply_typing_sound_setting(
        &mut runtime,
        TypingSoundSetting::ToggleEnabled,
        |volume| {
            played.push(volume);
            Ok(())
        },
        || {
            stopped += 1;
            Ok(())
        },
    ));
    assert_eq!(played, [30]);
    assert!(runtime.typing_sound_enabled);
    assert!(runtime.status.contains("試播"));
    assert!(!service_typing_sound_request(&mut runtime, |_| {
        panic!("a cancelled old key notification must not play")
    }));

    assert!(apply_typing_sound_setting(
        &mut runtime,
        TypingSoundSetting::ToggleEnabled,
        |_| panic!("turning sound off should stop, not preview"),
        || {
            stopped += 1;
            Ok(())
        },
    ));
    assert!(!runtime.typing_sound_enabled);
    assert!(runtime.status.contains("30%"));
    assert!(apply_typing_sound_setting(
        &mut runtime,
        TypingSoundSetting::SetVolume(70),
        |volume| {
            played.push(volume);
            Ok(())
        },
        || {
            stopped += 1;
            Ok(())
        },
    ));
    assert_eq!(played, [30, 70]);
    assert!(!runtime.typing_sound_enabled);
    assert_eq!(runtime.typing_sound_volume_percent, 70);
    assert!(runtime.status.contains("試播"));
    assert!(apply_typing_sound_setting(
        &mut runtime,
        TypingSoundSetting::SetVolume(0),
        |_| panic!("zero volume should stop, not preview"),
        || {
            stopped += 1;
            Ok(())
        },
    ));
    assert_eq!(stopped, 2);
    assert_eq!(runtime.typing_sound_volume_percent, 0);
    assert!(runtime.status.contains("靜音"));

    assert_eq!(
        (
            runtime.engine.enabled(),
            runtime.engine.mode(),
            runtime.engine.code().map(str::to_owned),
            runtime.engine.candidate_page_info(),
            runtime.target,
        ),
        before
    );
    let queued = runtime
        .pending_commits
        .pop_front()
        .expect("sound settings must preserve queued commits");
    assert_eq!(queued.target, target);
    assert_eq!(queued.text, "待送文字");
    assert_eq!(runtime.pending_commits.pop_front(), None);
    let reloaded = super::super::settings_files::load(&executable);
    assert!(!reloaded.settings.typing_sound_enabled);
    assert_eq!(reloaded.settings.typing_sound_volume_percent, 0);
}

#[test]
fn typing_sound_preview_failure_is_warned_but_saved_and_settings_io_failure_keeps_intent() {
    let directory = ReloadTestDirectory::new();
    let executable = directory.path().join("liuflow.exe");
    let loaded = super::super::settings_files::load(&executable);
    let mut runtime = test_runtime();
    runtime.settings_file = loaded.file;
    runtime.saved_settings = loaded.settings.clone();
    runtime.settings_warning = loaded.warning;

    assert!(apply_typing_sound_setting(
        &mut runtime,
        TypingSoundSetting::SetVolume(60),
        |_| Err("播放打字音失敗（測試系統未接受請求）".to_owned()),
        || Ok(()),
    ));
    assert_eq!(runtime.typing_sound_volume_percent, 60);
    assert!(
        runtime
            .typing_sound_warning
            .as_deref()
            .is_some_and(|warning| warning.contains("測試系統未接受請求"))
    );
    assert!(runtime.status.contains("試播失敗"));
    let reloaded = super::super::settings_files::load(&executable);
    assert_eq!(reloaded.settings.typing_sound_volume_percent, 60);

    let mut blocked_runtime = test_runtime();
    assert!(apply_typing_sound_setting(
        &mut blocked_runtime,
        TypingSoundSetting::ToggleEnabled,
        |_| Err("試播被拒絕".to_owned()),
        || Ok(()),
    ));
    assert!(blocked_runtime.typing_sound_enabled);
    assert!(blocked_runtime.settings_warning.is_some());
    assert!(blocked_runtime.typing_sound_warning.is_some());
}

#[test]
fn typing_sound_message_rechecks_enable_and_volume_before_playing() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    runtime.typing_sound_enabled = true;
    runtime.typing_sound_volume_percent = 70;
    runtime.typing_sound_warning = Some("previous sound failure".to_owned());
    assert!(runtime.typing_sound_queue.observe_key(65, true, true, 70));
    let mut played = Vec::new();

    assert!(service_typing_sound_request(&mut runtime, |volume| {
        played.push(volume);
        Ok(())
    }));
    assert_eq!(played, [70]);
    assert_eq!(runtime.typing_sound_warning, None);
    assert!(!service_typing_sound_request(&mut runtime, |_| {
        panic!("a notification without a request must not play")
    }));

    assert!(runtime.typing_sound_queue.observe_key(66, true, true, 70));
    runtime.engine.set_enabled(false);
    assert!(!service_typing_sound_request(&mut runtime, |_| {
        panic!("a request must be rechecked against IME state")
    }));
    assert_eq!(played, [70]);
}

#[test]
fn disabling_input_resets_sound_keys_and_stops_without_startup_replay() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    runtime.typing_sound_enabled = true;
    assert!(runtime.typing_sound_queue.observe_key(65, true, true, 30));
    let mut stopped = 0;

    stop_typing_sound_for_ime_disable(&mut runtime, || {
        stopped += 1;
        Ok(())
    });

    assert_eq!(stopped, 1);
    assert_eq!(runtime.typing_sound_warning, None);
    assert!(!service_typing_sound_request(&mut runtime, |_| {
        panic!("IME disable should cancel the pending sound request")
    }));
    runtime.engine.set_enabled(true);
    assert!(runtime.typing_sound_queue.observe_key(65, true, true, 30));
    assert!(runtime.typing_sound_queue.take_requested());
}

#[test]
fn focus_event_recovery_checks_current_foreground_and_preserves_input_state() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    let target = FocusTarget::win32(1, 2, 3);
    let queued = PendingCommit {
        target,
        text: "already queued".to_owned(),
    };
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target: queued.target,
                text: queued.text.clone(),
            },
            || Ok(()),
        )
        .expect("test commit should be queued");
    runtime.status = "焦點探測逾時或不可用；字元已交由前景程式。".to_owned();
    runtime.focus_passthrough.block_after_passthrough(
        super::super::input::focus::FocusObservation::Timeout { foreground: 1 },
        100,
    );

    assert!(!recover_focus_after_event(&mut runtime, 1, 2, 101));
    assert_eq!(runtime.status, "焦點探測逾時或不可用；字元已交由前景程式。");
    assert!(runtime.focus_passthrough.must_pass_through(
        super::super::input::focus::FocusObservation::Editable(target)
    ));

    assert!(recover_focus_after_event(&mut runtime, 1, 1, 101));
    assert_eq!(
        runtime.status,
        "焦點探測已恢復；下一個字元會重新檢查目前欄位。"
    );
    assert_eq!(runtime.engine.code(), Some("a"));
    assert_eq!(runtime.pending_commits.pop_front(), Some(queued));
    assert!(!runtime.focus_passthrough.must_pass_through(
        super::super::input::focus::FocusObservation::Editable(target)
    ));
}

#[test]
fn idle_allowed_focus_event_skips_probe_and_recovers_blocked_foreground() {
    let mut runtime = test_runtime();
    let target = FocusTarget::win32(1, 2, 3);
    runtime.status = "waiting for a newer focus event".to_owned();
    runtime.focus_passthrough.block_after_passthrough(
        super::super::input::focus::FocusObservation::Timeout { foreground: 1 },
        100,
    );
    let mut probe_calls = 0;

    let (decision, current_target) = focus_target_for_focus_event(
        || super::super::input::exclusions::ExclusionDecision::Allowed,
        || runtime_needs_focus_target_validation(&runtime),
        || {
            probe_calls += 1;
            Some(target)
        },
    );

    assert_eq!(probe_calls, 0);
    assert_eq!(current_target, None);
    assert!(handle_focus_changed(
        &mut runtime,
        1,
        1,
        101,
        decision,
        current_target
    ));
    assert_ne!(runtime.status, "waiting for a newer focus event");
    assert!(!runtime.focus_passthrough.must_pass_through(
        super::super::input::focus::FocusObservation::Editable(target)
    ));
}

#[test]
fn allowed_focus_event_probes_for_composition_target_or_queued_commit() {
    let target = FocusTarget::win32(1, 2, 3);

    let mut composition_runtime = test_runtime();
    composition_runtime.engine.set_enabled(true);
    assert_eq!(
        composition_runtime.engine.process(Key::Character('a')),
        Action::Updated
    );

    let mut target_runtime = test_runtime();
    target_runtime.target = Some(target);

    let mut queued_runtime = test_runtime();
    queued_runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target,
                text: "queued".to_owned(),
            },
            || Ok(()),
        )
        .expect("test commit should be queued");

    for runtime in [&composition_runtime, &target_runtime, &queued_runtime] {
        let mut probe_calls = 0;
        let (decision, current_target) = focus_target_for_focus_event(
            || super::super::input::exclusions::ExclusionDecision::Allowed,
            || runtime_needs_focus_target_validation(runtime),
            || {
                probe_calls += 1;
                Some(target)
            },
        );

        assert_eq!(
            decision,
            super::super::input::exclusions::ExclusionDecision::Allowed
        );
        assert_eq!(current_target, Some(target));
        assert_eq!(probe_calls, 1);
    }
}

#[test]
fn excluded_or_unavailable_focus_event_skips_probe_even_with_active_input() {
    let mut runtime = test_runtime();
    runtime.target = Some(FocusTarget::win32(1, 2, 3));
    let decisions = [
        super::super::input::exclusions::ExclusionDecision::Excluded(
            liuflow::core::exclusions::ExclusionReason::WindowTitle,
        ),
        super::super::input::exclusions::ExclusionDecision::Unavailable,
    ];

    for decision in decisions {
        let mut state_checks = 0;
        let mut probe_calls = 0;
        let (actual_decision, current_target) = focus_target_for_focus_event(
            || decision,
            || {
                state_checks += 1;
                runtime_needs_focus_target_validation(&runtime)
            },
            || {
                probe_calls += 1;
                runtime.target
            },
        );

        assert_eq!(actual_decision, decision);
        assert_eq!(current_target, None);
        assert_eq!(state_checks, 0);
        assert_eq!(probe_calls, 0);
    }
}

#[test]
fn focus_state_created_during_exclusion_check_still_triggers_probe() {
    let runtime = std::cell::RefCell::new(test_runtime());
    let target = FocusTarget::win32(1, 2, 3);
    let mut probe_calls = 0;

    let (decision, current_target) = focus_target_for_focus_event(
        || {
            runtime
                .borrow_mut()
                .pending_commits
                .enqueue(
                    PendingCommit {
                        target,
                        text: "created during exclusion check".to_owned(),
                    },
                    || Ok(()),
                )
                .expect("test commit should be queued");
            super::super::input::exclusions::ExclusionDecision::Allowed
        },
        || {
            let runtime = runtime.borrow();
            runtime_needs_focus_target_validation(&runtime)
        },
        || {
            runtime.borrow_mut().target = Some(target);
            probe_calls += 1;
            Some(target)
        },
    );

    assert_eq!(
        decision,
        super::super::input::exclusions::ExclusionDecision::Allowed
    );
    assert_eq!(current_target, Some(target));
    assert_eq!(runtime.borrow().target, Some(target));
    assert_eq!(probe_calls, 1);
}

#[test]
fn exclusion_cancels_composition_and_pending_text_without_changing_preferences() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    runtime.engine.set_mixed_input(true);
    runtime.engine.set_output_script(OutputScript::Simplified);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    runtime.game_mode = true;
    runtime.character_width = CharacterWidth::Full;
    runtime.excluded_process_patterns = vec!["blocked-app.exe".to_owned()];
    runtime.excluded_window_title_patterns = vec!["remote desktop".to_owned()];
    runtime.exclusion_rules = liuflow::core::exclusions::ExclusionRules::new(
        &runtime.excluded_process_patterns,
        &runtime.excluded_window_title_patterns,
    );
    let target = FocusTarget::win32(1, 2, 3);
    runtime.target = Some(target);
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target,
                text: "queued text".to_owned(),
            },
            || Ok(()),
        )
        .expect("test commit should be queued");
    runtime.pending_commit_warning = Some("prior warning".to_owned());
    let selected_cancelled = seed_selected_operation(&mut runtime);
    assert!(runtime.game_mode_commands.begin_lock_suffix(
        1,
        Some(target),
        Key::Character('l'),
        b'L' as u16,
    ));
    let shift = 0xA0;
    runtime
        .shift_taps
        .update(shift, true, 100, &mut runtime.modifier_keys_down);
    assert_eq!(
        runtime.ctrl_space_keys.update(true, true, true),
        super::super::input::keyboard::CtrlSpaceAction::ToggleMode
    );

    assert!(apply_exclusion_decision(
        &mut runtime,
        super::super::input::exclusions::ExclusionDecision::Excluded(
            liuflow::core::exclusions::ExclusionReason::Process
        ),
    ));

    assert!(runtime.engine.enabled());
    assert!(selected_cancelled.load(Ordering::Acquire));
    assert_eq!(runtime.engine.mode(), Mode::Chinese);
    assert_eq!(runtime.engine.output_script(), OutputScript::Simplified);
    assert!(runtime.engine.mixed_input());
    assert_eq!(runtime.engine.code(), None);
    assert_eq!(runtime.target, None);
    assert_eq!(runtime.pending_commits.pop_front(), None);
    assert_eq!(runtime.pending_commit_warning, None);
    assert!(!runtime.game_mode_commands.is_lock_pending());
    assert!(runtime.game_mode);
    assert_eq!(runtime.character_width, CharacterWidth::Full);
    assert!(
        !runtime
            .shift_taps
            .update(shift, false, 110, &mut runtime.modifier_keys_down,)
    );
    assert_eq!(
        runtime.ctrl_space_keys.update(false, false, false),
        super::super::input::keyboard::CtrlSpaceAction::Consume
    );
    assert_eq!(runtime.excluded_process_patterns, ["blocked-app.exe"]);
    assert_eq!(runtime.excluded_window_title_patterns, ["remote desktop"]);

    runtime.status = "status changed elsewhere".to_owned();
    assert!(!apply_exclusion_decision(
        &mut runtime,
        super::super::input::exclusions::ExclusionDecision::Excluded(
            liuflow::core::exclusions::ExclusionReason::Process
        ),
    ));
    assert_eq!(runtime.status, "status changed elsewhere");
    assert!(apply_exclusion_decision(
        &mut runtime,
        super::super::input::exclusions::ExclusionDecision::Allowed,
    ));
    assert_eq!(
        runtime.status,
        "排除檢查已通過；若仍無法輸入，請重新點選文字欄位。"
    );

    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    runtime.target = Some(target);
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target,
                text: "uncertain foreground".to_owned(),
            },
            || Ok(()),
        )
        .expect("test commit should be queued");
    assert!(apply_exclusion_decision(
        &mut runtime,
        super::super::input::exclusions::ExclusionDecision::Unavailable,
    ));
    assert!(runtime.engine.enabled());
    assert_eq!(runtime.engine.code(), None);
    assert_eq!(runtime.target, None);
    assert_eq!(runtime.pending_commits.pop_front(), None);
}

#[test]
fn unavailable_passthrough_survives_allowed_key_until_newer_focus_event() {
    let mut runtime = test_runtime();
    let target = FocusTarget::win32(1, 2, 3);
    runtime.focus_passthrough.block_after_passthrough(
        super::super::input::focus::FocusObservation::Unavailable { foreground: 1 },
        10,
    );

    assert!(apply_exclusion_decision(
        &mut runtime,
        super::super::input::exclusions::ExclusionDecision::Unavailable,
    ));
    assert!(apply_exclusion_decision(
        &mut runtime,
        super::super::input::exclusions::ExclusionDecision::Allowed,
    ));
    assert!(runtime.focus_passthrough.must_pass_through(
        super::super::input::focus::FocusObservation::Editable(target)
    ));
    assert!(handle_focus_changed(
        &mut runtime,
        1,
        1,
        11,
        super::super::input::exclusions::ExclusionDecision::Allowed,
        None,
    ));
    assert!(!runtime.focus_passthrough.must_pass_through(
        super::super::input::focus::FocusObservation::Editable(target)
    ));
}

#[test]
fn stale_focus_event_cannot_cancel_current_composition() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    let target = FocusTarget::win32(1, 3, 4);
    runtime.target = Some(target);
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target,
                text: "current field text".to_owned(),
            },
            || Ok(()),
        )
        .expect("test commit should be queued");

    assert!(!handle_focus_changed(
        &mut runtime,
        2,
        1,
        12,
        super::super::input::exclusions::ExclusionDecision::Excluded(
            liuflow::core::exclusions::ExclusionReason::Process
        ),
        Some(target),
    ));
    assert_eq!(runtime.engine.code(), Some("a"));
    assert_eq!(runtime.target, Some(target));
    assert_eq!(
        runtime.pending_commits.pop_front(),
        Some(PendingCommit {
            target,
            text: "current field text".to_owned(),
        })
    );
}

#[test]
fn allowed_focus_change_cancels_composition_and_queued_commit() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    runtime.engine.set_output_script(OutputScript::Simplified);
    runtime.engine.set_mixed_input(true);
    let mode = runtime.engine.mode();
    let output_script = runtime.engine.output_script();
    let mixed_input = runtime.engine.mixed_input();
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);

    let old_target = FocusTarget::win32(1, 2, 3);
    runtime.target = Some(old_target);
    runtime.last_exclusion_decision =
        Some(super::super::input::exclusions::ExclusionDecision::Allowed);
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target: old_target,
                text: "old foreground text".to_owned(),
            },
            || Ok(()),
        )
        .expect("test commit should be queued");

    let changed = handle_focus_changed(
        &mut runtime,
        4,
        4,
        200,
        super::super::input::exclusions::ExclusionDecision::Allowed,
        Some(FocusTarget::win32(4, 5, 6)),
    );

    assert!(changed);
    assert_eq!(runtime.engine.code(), None);
    assert_eq!(runtime.target, None);
    assert_eq!(runtime.pending_commits.pop_front(), None);
    assert!(runtime.engine.enabled());
    assert_eq!(runtime.engine.mode(), mode);
    assert_eq!(runtime.engine.output_script(), output_script);
    assert_eq!(runtime.engine.mixed_input(), mixed_input);
    assert_eq!(runtime.status, "焦點已切換；舊欄位組字與待送內容已取消。");
}

#[test]
fn allowed_focus_notification_for_same_foreground_preserves_composition_and_commit() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);

    let target = FocusTarget::win32(4, 2, 3);
    runtime.target = Some(target);
    runtime.last_exclusion_decision =
        Some(super::super::input::exclusions::ExclusionDecision::Allowed);
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target,
                text: "current foreground text".to_owned(),
            },
            || Ok(()),
        )
        .expect("test commit should be queued");

    let changed = handle_focus_changed(
        &mut runtime,
        4,
        4,
        201,
        super::super::input::exclusions::ExclusionDecision::Allowed,
        Some(target),
    );

    assert!(!changed);
    assert_eq!(runtime.engine.code(), Some("a"));
    assert_eq!(runtime.target, Some(target));
    assert_eq!(
        runtime.pending_commits.pop_front(),
        Some(PendingCommit {
            target,
            text: "current foreground text".to_owned(),
        })
    );
    assert!(runtime.status.is_empty());
}

#[test]
fn same_foreground_different_win32_focus_cancels_old_composition_and_commit() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);

    let old_target = FocusTarget::win32(4, 2, 3);
    let current_target = FocusTarget::win32(4, 7, 3);
    runtime.target = Some(old_target);
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target: old_target,
                text: "old field text".to_owned(),
            },
            || Ok(()),
        )
        .expect("test commit should be queued");

    let changed = handle_focus_changed(
        &mut runtime,
        4,
        4,
        204,
        super::super::input::exclusions::ExclusionDecision::Allowed,
        Some(current_target),
    );

    assert!(changed);
    assert_eq!(runtime.engine.code(), None);
    assert_eq!(runtime.target, None);
    assert_eq!(runtime.pending_commits.pop_front(), None);
}

#[test]
fn same_foreground_different_uia_token_cancels_old_composition_and_commit() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);

    let old_target = FocusTarget::uia(4, 2, 3, browser_focus::test_element_token(10));
    let current_target = FocusTarget::uia(4, 2, 3, browser_focus::test_element_token(11));
    runtime.target = Some(old_target);
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target: old_target,
                text: "old browser field text".to_owned(),
            },
            || Ok(()),
        )
        .expect("test commit should be queued");

    let changed = handle_focus_changed(
        &mut runtime,
        4,
        4,
        205,
        super::super::input::exclusions::ExclusionDecision::Allowed,
        Some(current_target),
    );

    assert!(changed);
    assert_eq!(runtime.engine.code(), None);
    assert_eq!(runtime.target, None);
    assert_eq!(runtime.pending_commits.pop_front(), None);
}

#[test]
fn unavailable_editable_target_cancels_all_ordinary_input() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);

    let old_target = FocusTarget::win32(4, 2, 3);
    let other_target = FocusTarget::win32(5, 8, 9);
    runtime.target = Some(old_target);
    for target in [old_target, other_target] {
        runtime
            .pending_commits
            .enqueue(
                PendingCommit {
                    target,
                    text: "queued field text".to_owned(),
                },
                || Ok(()),
            )
            .expect("test commit should be queued");
    }

    let changed = handle_focus_changed(
        &mut runtime,
        4,
        4,
        206,
        super::super::input::exclusions::ExclusionDecision::Allowed,
        None,
    );

    assert!(changed);
    assert_eq!(runtime.engine.code(), None);
    assert_eq!(runtime.target, None);
    assert_eq!(runtime.pending_commits.pop_front(), None);
}

#[test]
fn editable_target_from_another_foreground_is_treated_as_unavailable() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);

    let old_target = FocusTarget::win32(4, 2, 3);
    runtime.target = Some(old_target);
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target: old_target,
                text: "old field text".to_owned(),
            },
            || Ok(()),
        )
        .expect("test commit should be queued");

    let changed = handle_focus_changed(
        &mut runtime,
        4,
        4,
        207,
        super::super::input::exclusions::ExclusionDecision::Allowed,
        Some(FocusTarget::win32(5, 9, 3)),
    );

    assert!(changed);
    assert_eq!(runtime.engine.code(), None);
    assert_eq!(runtime.target, None);
    assert_eq!(runtime.pending_commits.pop_front(), None);
}

#[test]
fn untracked_composition_is_canceled_even_when_a_current_target_is_available() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);

    let current_target = FocusTarget::win32(4, 7, 3);
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target: current_target,
                text: "current field text".to_owned(),
            },
            || Ok(()),
        )
        .expect("test commit should be queued");

    assert!(handle_focus_changed(
        &mut runtime,
        4,
        4,
        208,
        super::super::input::exclusions::ExclusionDecision::Allowed,
        Some(current_target),
    ));

    assert_eq!(runtime.engine.code(), None);
    assert_eq!(runtime.target, None);
    assert_eq!(
        runtime.pending_commits.pop_front(),
        Some(PendingCommit {
            target: current_target,
            text: "current field text".to_owned(),
        })
    );
}

#[test]
fn same_uia_token_preserves_composition_and_fifo_for_matching_commits() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    runtime.engine.set_output_script(OutputScript::Simplified);
    runtime.engine.set_mixed_input(true);
    let mode = runtime.engine.mode();
    let output_script = runtime.engine.output_script();
    let mixed_input = runtime.engine.mixed_input();
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);

    let token = browser_focus::test_element_token(14);
    let original_target = FocusTarget::uia(4, 2, 3, token);
    let current_target = FocusTarget::uia(4, 9, 3, token);
    let other_target = FocusTarget::uia(4, 9, 3, browser_focus::test_element_token(15));
    runtime.target = Some(original_target);
    for commit in [
        PendingCommit {
            target: original_target,
            text: "first current field text".to_owned(),
        },
        PendingCommit {
            target: other_target,
            text: "different UIA element text".to_owned(),
        },
        PendingCommit {
            target: current_target,
            text: "second current field text".to_owned(),
        },
    ] {
        runtime
            .pending_commits
            .enqueue(commit, || Ok(()))
            .expect("test commit should be queued");
    }

    assert!(handle_focus_changed(
        &mut runtime,
        4,
        4,
        209,
        super::super::input::exclusions::ExclusionDecision::Allowed,
        Some(current_target),
    ));
    assert!(!handle_focus_changed(
        &mut runtime,
        4,
        4,
        210,
        super::super::input::exclusions::ExclusionDecision::Allowed,
        Some(current_target),
    ));

    assert_eq!(runtime.engine.code(), Some("a"));
    assert_eq!(runtime.target, Some(current_target));
    assert_eq!(runtime.engine.mode(), mode);
    assert_eq!(runtime.engine.output_script(), output_script);
    assert_eq!(runtime.engine.mixed_input(), mixed_input);
    assert_eq!(
        runtime.pending_commits.pop_front(),
        Some(PendingCommit {
            target: original_target,
            text: "first current field text".to_owned(),
        })
    );
    assert_eq!(
        runtime.pending_commits.pop_front(),
        Some(PendingCommit {
            target: current_target,
            text: "second current field text".to_owned(),
        })
    );
    assert_eq!(runtime.pending_commits.pop_front(), None);
}

#[test]
fn stale_allowed_focus_notification_preserves_current_composition_and_commit() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);

    let target = FocusTarget::win32(5, 2, 3);
    runtime.target = Some(target);
    runtime.last_exclusion_decision =
        Some(super::super::input::exclusions::ExclusionDecision::Allowed);
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target,
                text: "current foreground text".to_owned(),
            },
            || Ok(()),
        )
        .expect("test commit should be queued");

    let changed = handle_focus_changed(
        &mut runtime,
        4,
        5,
        202,
        super::super::input::exclusions::ExclusionDecision::Allowed,
        Some(target),
    );

    assert!(!changed);
    assert_eq!(runtime.engine.code(), Some("a"));
    assert_eq!(runtime.target, Some(target));
    assert_eq!(
        runtime.pending_commits.pop_front(),
        Some(PendingCommit {
            target,
            text: "current foreground text".to_owned(),
        })
    );
    assert!(runtime.status.is_empty());
}

#[test]
fn allowed_focus_change_prunes_stale_commits_without_composition() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    runtime.engine.set_output_script(OutputScript::Simplified);
    runtime.engine.set_mixed_input(true);
    let mode = runtime.engine.mode();
    let output_script = runtime.engine.output_script();
    let mixed_input = runtime.engine.mixed_input();
    let stale_target = FocusTarget::win32(1, 2, 3);
    let current_target = FocusTarget::win32(4, 5, 6);

    for commit in [
        PendingCommit {
            target: stale_target,
            text: "stale foreground text".to_owned(),
        },
        PendingCommit {
            target: current_target,
            text: "current foreground text".to_owned(),
        },
    ] {
        runtime
            .pending_commits
            .enqueue(commit, || Ok(()))
            .expect("test commit should be queued");
    }

    let changed = handle_focus_changed(
        &mut runtime,
        4,
        4,
        203,
        super::super::input::exclusions::ExclusionDecision::Allowed,
        Some(current_target),
    );

    assert!(changed);
    assert_eq!(runtime.engine.code(), None);
    assert_eq!(runtime.target, None);
    assert_eq!(
        runtime.pending_commits.pop_front(),
        Some(PendingCommit {
            target: current_target,
            text: "current foreground text".to_owned(),
        })
    );
    assert_eq!(runtime.pending_commits.pop_front(), None);
    assert!(runtime.engine.enabled());
    assert_eq!(runtime.engine.mode(), mode);
    assert_eq!(runtime.engine.output_script(), output_script);
    assert_eq!(runtime.engine.mixed_input(), mixed_input);
    assert_eq!(runtime.status, "焦點已切換；舊欄位組字與待送內容已取消。");
}

#[test]
fn focus_event_cancels_only_selected_operations_not_newer_than_the_event() {
    let mut runtime = test_runtime();
    let cancelled = seed_selected_operation(&mut runtime);

    assert!(!runtime.selected_text.cancel_for_focus_event(41));
    assert!(!cancelled.load(Ordering::Acquire));

    assert!(runtime.selected_text.cancel_for_focus_event(43));
    assert!(cancelled.load(Ordering::Acquire));
}

#[test]
fn current_foreground_excluded_focus_event_cancels_composition_immediately() {
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    let mode_before = runtime.engine.mode();
    let target = FocusTarget::win32(1, 2, 3);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    runtime.target = Some(target);
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target,
                text: "queued text".to_owned(),
            },
            || Ok(()),
        )
        .expect("test commit should be queued");

    assert!(handle_focus_changed(
        &mut runtime,
        1,
        1,
        12,
        super::super::input::exclusions::ExclusionDecision::Excluded(
            liuflow::core::exclusions::ExclusionReason::WindowTitle
        ),
        None,
    ));

    assert!(runtime.engine.enabled());
    assert_eq!(runtime.engine.mode(), mode_before);
    assert_eq!(runtime.engine.code(), None);
    assert_eq!(runtime.target, None);
    assert_eq!(runtime.pending_commits.pop_front(), None);
}

#[test]
fn ime_lifecycle_resets_only_the_non_saved_exclusion_observation() {
    let mut runtime = test_runtime();
    runtime.excluded_process_patterns = vec!["blocked-app.exe".to_owned()];
    runtime.excluded_window_title_patterns = vec!["remote desktop".to_owned()];
    runtime.exclusion_rules = liuflow::core::exclusions::ExclusionRules::new(
        &runtime.excluded_process_patterns,
        &runtime.excluded_window_title_patterns,
    );
    runtime.last_exclusion_decision = Some(
        super::super::input::exclusions::ExclusionDecision::Excluded(
            liuflow::core::exclusions::ExclusionReason::WindowTitle,
        ),
    );

    reset_exclusion_observation(&mut runtime);

    assert_eq!(runtime.last_exclusion_decision, None);
    assert_eq!(runtime.excluded_process_patterns, ["blocked-app.exe"]);
    assert_eq!(runtime.excluded_window_title_patterns, ["remote desktop"]);
    assert!(!runtime.exclusion_rules.is_empty());
}
