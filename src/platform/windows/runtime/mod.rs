use std::{
    cell::{Cell, RefCell},
    mem::{size_of, zeroed},
    path::{Path, PathBuf},
    ptr::null,
    time::{Duration, Instant},
};

use windows_sys::Win32::{
    Foundation::{GetLastError, HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::{COLOR_WINDOW, HFONT, UpdateWindow},
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetDlgItem,
        GetForegroundWindow, GetMessageW, HHOOK, IsWindowVisible, KillTimer, LoadCursorW,
        PostMessageW, PostQuitMessage, RegisterClassExW, SW_SHOWNORMAL, SetForegroundWindow,
        SetTimer, SetWindowTextW, ShowWindow, TranslateMessage, WM_APP, WM_CLOSE, WM_COMMAND,
        WM_DESTROY, WM_TIMER, WNDCLASSEXW, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    },
};

use liuflow::core::{
    dictionary::Dictionary,
    engine::{Command, Engine, Mode, OutputScript},
    exclusions::{ExclusionReason, ExclusionRules},
    settings::{ModeSwitchKey, Settings},
    width::CharacterWidth,
};

use super::{
    browser_focus, candidate,
    commit_queue::{EnqueueError, MAX_PENDING_COMMITS, PendingCommit, PendingCommitQueue},
    custom_dictionary_editor,
    dictionary_files::{self, CustomJsonLoad},
    hook, icon,
    input::{
        exclusions::{ExclusionDecision, current_exclusion_decision},
        focus::{FocusPassThroughGuard, FocusTarget, current_focus_target, set_uia_ready},
        focus_events::{self, FocusEventHook},
        game_mode::GameModeCommandRecognizer,
        keyboard::{CtrlSpaceKeyTracker, ShiftTapTracker, current_modifier_keys},
    },
    pinyin_files::{self, PinyinLoad},
    settings_files::{self, SettingsFile},
    tray::{self, TrayCommand},
    typing_sound::{self, KeySoundQueue},
};

pub(in crate::platform::windows) mod compatibility;
mod diagnostic_controls;
pub(super) mod selected_text;

const ID_TOGGLE: usize = 1001;
const ID_EXIT: usize = 1002;
const ID_MODE: usize = 1003;
const ID_MIXED_INPUT: usize = 1004;
const ID_MODE_SWITCH_SHORTCUT: usize = 1005;
const ID_TOGGLE_COMPATIBILITY_INPUT: usize = 1006;
const BN_CLICKED: usize = 0;
pub(super) const WM_REFRESH: u32 = WM_APP + 1;
pub(super) const WM_SUBMIT: u32 = WM_APP + 2;
pub(super) const WM_TRAY_CALLBACK: u32 = WM_APP + 3;
pub(super) const WM_RUN_COMMAND: u32 = WM_APP + 4;
pub(super) const WM_SET_GAME_MODE: u32 = WM_APP + 5;
pub(super) const WM_FOCUS_CHANGED: u32 = WM_APP + 6;
pub(super) const WM_TYPING_SOUND: u32 = WM_APP + 7;
pub(super) const WM_FOREGROUND_CHANGED: u32 = WM_APP + 9;
const SELECTED_TEXT_TIMER_ID: usize = 0x5345;
const SELECTED_TEXT_POLL_INTERVAL_MS: u32 = 20;

const COMMAND_ID_ABOUT: usize = 1;
const COMMAND_ID_TOGGLE_DIAGNOSTICS: usize = 12;
const COMMAND_ID_SHORT_WINDOW: usize = 2;
const COMMAND_ID_LONG_WINDOW: usize = 3;
const COMMAND_ID_INCREASE_ZOOM: usize = 4;
const COMMAND_ID_DECREASE_ZOOM: usize = 5;
const COMMAND_ID_SIMPLIFIED_OUTPUT: usize = 6;
const COMMAND_ID_TRADITIONAL_OUTPUT: usize = 7;
const COMMAND_ID_OPEN_CUSTOM_DICTIONARY: usize = 8;
const COMMAND_ID_SELECTED_CODES_TO_TEXT: usize = 9;
const COMMAND_ID_SELECTED_TEXT_TO_CODES: usize = 10;
const COMMAND_ID_TOGGLE_COMPATIBILITY_INPUT: usize = 11;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ModeSwitchShortcut {
    ShiftTap,
    CtrlSpace,
}

impl Default for ModeSwitchShortcut {
    fn default() -> Self {
        Self::ShiftTap
    }
}

impl ModeSwitchShortcut {
    fn toggle(self) -> Self {
        match self {
            Self::ShiftTap => Self::CtrlSpace,
            Self::CtrlSpace => Self::ShiftTap,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::ShiftTap => "Shift",
            Self::CtrlSpace => "Ctrl+Space",
        }
    }

    fn toggle_button_label(self) -> &'static str {
        match self {
            Self::ShiftTap => "改用 Ctrl+Space",
            Self::CtrlSpace => "改用短按 Shift",
        }
    }

    pub(super) fn shift_enabled(self) -> bool {
        self == Self::ShiftTap
    }
}

pub(super) fn command_message_id(command: Command) -> WPARAM {
    match command {
        Command::About => COMMAND_ID_ABOUT,
        Command::ToggleDiagnostics => COMMAND_ID_TOGGLE_DIAGNOSTICS,
        Command::ShortWindow => COMMAND_ID_SHORT_WINDOW,
        Command::LongWindow => COMMAND_ID_LONG_WINDOW,
        Command::IncreaseZoom => COMMAND_ID_INCREASE_ZOOM,
        Command::DecreaseZoom => COMMAND_ID_DECREASE_ZOOM,
        Command::SimplifiedOutput => COMMAND_ID_SIMPLIFIED_OUTPUT,
        Command::TraditionalOutput => COMMAND_ID_TRADITIONAL_OUTPUT,
        Command::OpenCustomDictionary => COMMAND_ID_OPEN_CUSTOM_DICTIONARY,
        Command::SelectedCodesToText => COMMAND_ID_SELECTED_CODES_TO_TEXT,
        Command::SelectedTextToCodes => COMMAND_ID_SELECTED_TEXT_TO_CODES,
        Command::ToggleCompatibilityInput => COMMAND_ID_TOGGLE_COMPATIBILITY_INPUT,
    }
}

fn command_from_message_id(message_id: WPARAM) -> Option<Command> {
    match message_id {
        COMMAND_ID_ABOUT => Some(Command::About),
        COMMAND_ID_TOGGLE_DIAGNOSTICS => Some(Command::ToggleDiagnostics),
        COMMAND_ID_SHORT_WINDOW => Some(Command::ShortWindow),
        COMMAND_ID_LONG_WINDOW => Some(Command::LongWindow),
        COMMAND_ID_INCREASE_ZOOM => Some(Command::IncreaseZoom),
        COMMAND_ID_DECREASE_ZOOM => Some(Command::DecreaseZoom),
        COMMAND_ID_SIMPLIFIED_OUTPUT => Some(Command::SimplifiedOutput),
        COMMAND_ID_TRADITIONAL_OUTPUT => Some(Command::TraditionalOutput),
        COMMAND_ID_OPEN_CUSTOM_DICTIONARY => Some(Command::OpenCustomDictionary),
        COMMAND_ID_SELECTED_CODES_TO_TEXT => Some(Command::SelectedCodesToText),
        COMMAND_ID_SELECTED_TEXT_TO_CODES => Some(Command::SelectedTextToCodes),
        COMMAND_ID_TOGGLE_COMPATIBILITY_INPUT => Some(Command::ToggleCompatibilityInput),
        _ => None,
    }
}

#[derive(Default)]
pub(super) struct CommandKeyRepeatState {
    finishing_key: Option<usize>,
}

impl CommandKeyRepeatState {
    pub(super) fn begin(&mut self, virtual_key: usize) {
        self.finishing_key = Some(virtual_key);
    }

    pub(super) fn swallows_keydown(&self, virtual_key: usize) -> bool {
        self.finishing_key == Some(virtual_key)
    }

    pub(super) fn release(&mut self, virtual_key: usize) -> bool {
        if self.finishing_key == Some(virtual_key) {
            self.finishing_key = None;
            true
        } else {
            false
        }
    }
}

const MAIN_CLASS: &[u16] = &[76, 105, 117, 70, 108, 111, 119, 77, 97, 105, 110, 0];
const WINDOW_TITLE: &[u16] = &[
    76, 105, 117, 70, 108, 111, 119, 32, 45, 32, 22072, 34662, 31859, 36664, 20837, 27861, 0,
];

fn should_show_startup_window(tray_available: bool, input_enabled: bool) -> bool {
    !tray_available || !input_enabled
}

fn should_reveal_main_window_after_tray_readd(tray_added: bool, window_visible: bool) -> bool {
    !tray_added && !window_visible
}

pub(super) struct Runtime {
    pub(super) diagnostics: Option<super::diagnostics::Session>,
    last_diagnostic_modes: Option<[super::diagnostics::ModeState; 4]>,
    pub(super) engine: Engine,
    pub(super) selected_text: selected_text::State,
    pub(super) executable_path: PathBuf,
    pub(super) dictionary_path: PathBuf,
    pub(super) startup_mode: Mode,
    pub(super) compatibility_input: bool,
    pub(super) observed_compatibility_epoch: Option<u64>,
    pub(super) display_options: candidate::DisplayOptions,
    pub(super) allow_width_switch: bool,
    pub(super) candidate_opacity_percent: i32,
    pub(super) candidate_applied_opacity_percent: Option<i32>,
    pub(super) candidate_opacity_warning: Option<String>,
    pub(super) typing_sound_enabled: bool,
    pub(super) typing_sound_volume_percent: i32,
    pub(super) excluded_process_patterns: Vec<String>,
    pub(super) excluded_window_title_patterns: Vec<String>,
    pub(super) exclusion_rules: ExclusionRules,
    pub(super) last_exclusion_decision: Option<super::input::exclusions::ExclusionDecision>,
    pub(super) typing_sound_queue: KeySoundQueue,
    pub(super) typing_sound_warning: Option<String>,
    pub(super) character_width: CharacterWidth,
    pub(super) full_width_keys: [bool; 256],
    pub(super) game_mode: bool,
    pub(super) game_mode_commands: GameModeCommandRecognizer,
    pub(super) main_window: HWND,
    pub(super) status_label: HWND,
    pub(super) compatibility_label: HWND,
    pub(super) toggle_button: HWND,
    pub(super) mode_button: HWND,
    pub(super) mixed_input_button: HWND,
    pub(super) mode_switch_button: HWND,
    pub(super) candidate_window: HWND,
    pub(super) candidate_label: HWND,
    pub(super) hook: HHOOK,
    pub(super) target: Option<FocusTarget>,
    pub(super) focus_passthrough: FocusPassThroughGuard,
    pub(super) pending_commits: PendingCommitQueue<FocusTarget>,
    pub(super) pending_commit_warning: Option<String>,
    pub(super) swallowed_keys: [bool; 256],
    pub(super) command_key_repeat: CommandKeyRepeatState,
    pub(super) candidate_width: i32,
    pub(super) candidate_default_font: HFONT,
    pub(super) candidate_zoom_steps: i32,
    pub(super) candidate_zoom_preference_steps: i32,
    pub(super) candidate_zoom_font: HFONT,
    pub(super) focus_event_hook: FocusEventHook,
    pub(super) modifier_keys_down: [bool; 256],
    pub(super) shift_taps: ShiftTapTracker,
    pub(super) ctrl_space_keys: CtrlSpaceKeyTracker,
    pub(super) mode_switch: ModeSwitchShortcut,
    pub(super) status: String,
    pub(super) tray: tray::TrayIcon,
    pub(super) tray_status: Option<String>,
    pub(super) initialization_warning: Option<String>,
    pub(super) settings_file: SettingsFile,
    pub(super) saved_settings: Settings,
    pub(super) settings_warning: Option<String>,
}

impl Runtime {
    pub(super) fn active_diagnostics(&self) -> Option<&super::diagnostics::Session> {
        self.diagnostics
            .as_ref()
            .filter(|session| session.is_accepting())
    }
}

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

thread_local! {
    pub(super) static RUNTIME: RefCell<Option<Runtime>> = const { RefCell::new(None) };
    static ABOUT_DIALOG_OPEN: Cell<bool> = const { Cell::new(false) };
}

struct AboutDialogGuard;

impl AboutDialogGuard {
    fn enter() -> Option<Self> {
        ABOUT_DIALOG_OPEN.with(|open| if open.replace(true) { None } else { Some(Self) })
    }
}

impl Drop for AboutDialogGuard {
    fn drop(&mut self) {
        ABOUT_DIALOG_OPEN.with(|open| open.set(false));
    }
}

fn dictionary_path_from(executable: &Path, supplied_path: Option<PathBuf>) -> PathBuf {
    supplied_path.unwrap_or_else(|| executable.with_file_name("liu.json"))
}

fn custom_dictionary_warning(load: &CustomJsonLoad) -> Option<String> {
    match load {
        CustomJsonLoad::Ignored { path, reason } => Some(format!(
            "自訂字庫載入失敗：{}\n{}\n基本字庫仍可使用，程式將繼續啟動。",
            path.display(),
            reason
        )),
        CustomJsonLoad::Absent { .. } | CustomJsonLoad::Loaded { .. } => None,
    }
}

fn pinyin_warning(load: &PinyinLoad) -> Option<String> {
    match load {
        PinyinLoad::Ignored { path, reason } => Some(format!(
            "注音字庫載入失敗：{}\n{}\n同音與注音查詢無法使用，一般嘸蝦米輸入仍可使用。",
            path.display(),
            reason
        )),
        PinyinLoad::Absent { .. } | PinyinLoad::Loaded { .. } => None,
    }
}

fn engine_with_optional_pinyin(
    dictionary: Dictionary,
    executable: &Path,
) -> (Engine, Option<String>) {
    let loaded = pinyin_files::load_optional(executable);
    let warning = pinyin_warning(&loaded.status);
    let mut engine = Engine::new(dictionary);
    engine.set_pinyin_dictionary(loaded.dictionary);
    (engine, warning)
}

pub fn run() {
    let executable_path = match std::env::current_exe() {
        Ok(path) => path,
        Err(error) => {
            let message = format!("無法取得 LiuFlow 執行檔位置。\n{error}");
            unsafe { show_message(&message, "LiuFlow：啟動失敗") };
            return;
        }
    };
    let dictionary_path = dictionary_path_from(
        &executable_path,
        std::env::args_os().nth(1).map(PathBuf::from),
    );

    let loaded_dictionary = match dictionary_files::load_with_custom_json(
        &dictionary_path,
        &executable_path,
    ) {
        Ok(loaded_dictionary) => loaded_dictionary,
        Err(error) => {
            let message = format!(
                "無法載入字庫：{}\n{error}\n請將有權使用的 liu.json 放在 liuflow.exe 旁，或在啟動時指定字庫路徑。",
                dictionary_path.display()
            );
            unsafe { show_message(&message, "LiuFlow：字庫載入失敗") };
            return;
        }
    };
    if let Some(warning) = custom_dictionary_warning(&loaded_dictionary.custom_json) {
        unsafe { show_message(&warning, "LiuFlow：自訂字庫警告") };
    }
    let (engine, pinyin_warning) =
        engine_with_optional_pinyin(loaded_dictionary.dictionary, &executable_path);
    if let Some(warning) = pinyin_warning {
        unsafe { show_message(&warning, "LiuFlow：注音字庫警告") };
    }
    let loaded_settings = settings_files::load(&executable_path);
    if let Some(warning) = loaded_settings.warning.as_deref() {
        unsafe { show_message(warning, "LiuFlow：設定檔警告") };
    }
    let settings = loaded_settings.settings;

    unsafe {
        let instance = GetModuleHandleW(null());
        if instance == 0 {
            show_message("無法取得程式執行個體。", "LiuFlow：啟動失敗");
            return;
        }
        let _ = tray::taskbar_created_message();

        let class_big_icon = icon::load(instance, icon::IconSize::Big).ok();
        let class_small_icon = icon::load(instance, icon::IconSize::Small).ok();

        let window_class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: class_big_icon.as_ref().map_or(0, icon::OwnedIcon::handle),
            hCursor: LoadCursorW(0, windows_sys::Win32::UI::WindowsAndMessaging::IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as _,
            lpszMenuName: null(),
            lpszClassName: MAIN_CLASS.as_ptr(),
            hIconSm: class_small_icon.as_ref().map_or(0, icon::OwnedIcon::handle),
        };
        if RegisterClassExW(&window_class) == 0 {
            show_message("無法建立 LiuFlow 主視窗。", "LiuFlow：啟動失敗");
            return;
        }

        let main_window = CreateWindowExW(
            0,
            MAIN_CLASS.as_ptr(),
            WINDOW_TITLE.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            200,
            200,
            460,
            350,
            0,
            0,
            instance,
            null(),
        );
        if main_window == 0 {
            show_message("無法建立 LiuFlow 主視窗。", "LiuFlow：啟動失敗");
            return;
        }

        let status_label = create_control(
            instance,
            main_window,
            "STATIC",
            "",
            WS_CHILD | WS_VISIBLE,
            18,
            18,
            410,
            70,
            0,
        );
        let toggle_button = create_control(
            instance,
            main_window,
            "BUTTON",
            "啟用",
            WS_CHILD | WS_VISIBLE,
            18,
            100,
            120,
            34,
            ID_TOGGLE,
        );
        let mode_button = create_control(
            instance,
            main_window,
            "BUTTON",
            "切換至英文",
            WS_CHILD | WS_VISIBLE,
            154,
            100,
            130,
            34,
            ID_MODE,
        );
        let mixed_input_button = create_control(
            instance,
            main_window,
            "BUTTON",
            "混合輸入：關閉",
            WS_CHILD | WS_VISIBLE,
            18,
            146,
            180,
            34,
            ID_MIXED_INPUT,
        );
        let exit_button = create_control(
            instance,
            main_window,
            "BUTTON",
            "退出",
            WS_CHILD | WS_VISIBLE,
            218,
            146,
            120,
            34,
            ID_EXIT,
        );
        let mode_switch_button = create_control(
            instance,
            main_window,
            "BUTTON",
            "改用 Ctrl+Space",
            WS_CHILD | WS_VISIBLE,
            18,
            192,
            220,
            34,
            ID_MODE_SWITCH_SHORTCUT,
        );
        let compatibility_label = create_control(
            instance,
            main_window,
            "STATIC",
            "",
            WS_CHILD | WS_VISIBLE,
            18,
            238,
            410,
            50,
            ID_TOGGLE_COMPATIBILITY_INPUT,
        );
        let (candidate_window, candidate_label) = candidate::create(instance, main_window);
        if status_label == 0
            || toggle_button == 0
            || mode_button == 0
            || mixed_input_button == 0
            || exit_button == 0
            || mode_switch_button == 0
            || compatibility_label == 0
            || candidate_window == 0
            || candidate_label == 0
        {
            show_message("無法建立 LiuFlow 視窗控制項。", "LiuFlow：啟動失敗");
            DestroyWindow(main_window);
            return;
        }

        let mut runtime = Runtime {
            diagnostics: None,
            last_diagnostic_modes: None,
            engine,
            selected_text: selected_text::State::default(),
            executable_path,
            dictionary_path: dictionary_path.clone(),
            startup_mode: Mode::Chinese,
            compatibility_input: false,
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
            exclusion_rules: ExclusionRules::new(&[], &[]),
            last_exclusion_decision: None,
            typing_sound_queue: KeySoundQueue::default(),
            typing_sound_warning: None,
            character_width: CharacterWidth::Half,
            full_width_keys: [false; 256],
            game_mode: false,
            game_mode_commands: GameModeCommandRecognizer::default(),
            main_window,
            status_label,
            compatibility_label,
            toggle_button,
            mode_button,
            mixed_input_button,
            mode_switch_button,
            candidate_window,
            candidate_label,
            hook: 0,
            target: None,
            focus_passthrough: FocusPassThroughGuard::default(),
            pending_commits: PendingCommitQueue::default(),
            pending_commit_warning: None,
            swallowed_keys: [false; 256],
            command_key_repeat: CommandKeyRepeatState::default(),
            candidate_width: candidate::DEFAULT_POPUP_WIDTH,
            candidate_default_font: candidate::initial_font(candidate_label),
            candidate_zoom_steps: candidate::DEFAULT_ZOOM_STEPS,
            candidate_zoom_preference_steps: candidate::DEFAULT_ZOOM_STEPS,
            candidate_zoom_font: 0,
            focus_event_hook: FocusEventHook::default(),
            modifier_keys_down: [false; 256],
            shift_taps: ShiftTapTracker::default(),
            ctrl_space_keys: CtrlSpaceKeyTracker::default(),
            mode_switch: ModeSwitchShortcut::default(),
            status: format!(
                "已載入字庫：{}。按「啟用」開始。",
                dictionary_path.display()
            ),
            tray: tray::TrayIcon::new(main_window, instance),
            tray_status: None,
            initialization_warning: None,
            settings_file: loaded_settings.file,
            saved_settings: settings.clone(),
            settings_warning: loaded_settings.warning,
        };
        let requested_zoom_steps = apply_startup_settings(&mut runtime, &settings);
        if runtime.selected_text.start_worker().is_err() {
            runtime.status = "選取轉換背景工作未啟動；一般文字輸入仍可使用。".to_owned();
        }
        RUNTIME.with(|state| *state.borrow_mut() = Some(runtime));
        super::input::compatibility::set_notification_window(main_window);
        RUNTIME.with(|state| {
            if let Some(runtime) = state.borrow_mut().as_mut() {
                let requested_opacity = runtime.candidate_opacity_percent;
                apply_candidate_opacity(runtime, requested_opacity, candidate::set_opacity);
            }
        });
        let zoom_applied = RUNTIME.with(|state| {
            let mut state = state.borrow_mut();
            state
                .as_mut()
                .is_some_and(|runtime| candidate::set_zoom(runtime, requested_zoom_steps).is_ok())
        });
        if !zoom_applied {
            RUNTIME.with(|state| {
                if let Some(runtime) = state.borrow_mut().as_mut() {
                    runtime.status =
                        "無法套用設定的候選視窗縮放；本次使用預設縮放，設定值仍保留。".to_owned();
                    append_current_initialization_warning(runtime);
                }
            });
        }
        match focus_events::install(main_window) {
            Ok(focus_event_hook) => {
                RUNTIME.with(|state| {
                    if let Some(runtime) = state.borrow_mut().as_mut() {
                        runtime.focus_event_hook = focus_event_hook;
                    }
                });
            }
            Err(error) => {
                RUNTIME.with(|state| {
                    if let Some(runtime) = state.borrow_mut().as_mut() {
                        runtime.status = format!(
                            "焦點變更通知無法安裝（Windows 錯誤碼 {error}）；焦點探測逾時後需切換視窗才能恢復。"
                        );
                        append_current_initialization_warning(runtime);
                    }
                });
            }
        }
        let tray_added = add_tray_icon();
        toggle_enabled();
        let (tray_available, input_enabled) = RUNTIME.with(|state| {
            state.borrow().as_ref().map_or((false, false), |runtime| {
                (
                    tray_added && runtime.tray_status.is_none(),
                    runtime.engine.enabled(),
                )
            })
        });
        if should_show_startup_window(tray_available, input_enabled) {
            show_main_window(main_window);
        }

        let mut message = zeroed();
        loop {
            let result = GetMessageW(&mut message, 0, 0, 0);
            if result <= 0 {
                break;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn current_tooltip(runtime: &Runtime) -> String {
    let mut tooltip = tray::tooltip(
        runtime.engine.enabled(),
        runtime.engine.mode(),
        runtime.character_width,
        runtime.engine.mixed_input(),
        runtime.engine.output_script(),
        compatibility::short_status(
            runtime.compatibility_input,
            runtime.engine.enabled(),
            super::input::compatibility::is_enabled(),
        ),
    );
    match diagnostic_controls::recording_state(runtime) {
        tray::RecordingState::Off => {}
        tray::RecordingState::Recording => tooltip.push_str("｜診斷記錄中"),
        tray::RecordingState::Interrupted => tooltip.push_str("｜診斷記錄已中斷"),
    }
    tooltip
}

pub(super) fn refresh_window() {
    RUNTIME.with(|state| {
        let mut binding = state.borrow_mut();
        let Some(runtime) = binding.as_mut() else {
            return;
        };
        diagnostic_controls::observe_modes(runtime);
        let tooltip = current_tooltip(runtime);
        match runtime.tray.update_tooltip(&tooltip) {
            Ok(true) => runtime.tray_status = None,
            Ok(false) => {}
            Err(error) => {
                runtime.tray_status =
                    Some(format!("系統匣圖示更新失敗（Windows 錯誤碼 {error}）。"));
            }
        }
        let input_state = format_input_state(runtime);
        let visible_warning = merge_visible_warnings(
            runtime.tray_status.as_deref(),
            runtime.settings_warning.as_deref(),
            runtime.initialization_warning.as_deref(),
            runtime.candidate_opacity_warning.as_deref(),
            runtime.typing_sound_warning.as_deref(),
        );
        let status = format_window_status(
            &runtime.status,
            &input_state,
            runtime.engine.enabled(),
            visible_warning.as_deref(),
        );
        let status = wide(&status);
        let toggle = wide(if runtime.engine.enabled() {
            "停用"
        } else {
            "啟用"
        });
        let mode_button = wide(match runtime.engine.mode() {
            Mode::Chinese => "切換至英文",
            Mode::English => "切換至中文",
        });
        let mixed_input_button = wide(if runtime.engine.mixed_input() {
            "混合輸入：開啟"
        } else {
            "混合輸入：關閉"
        });
        let mode_switch_button = wide(runtime.mode_switch.toggle_button_label());
        let compatibility_status = wide(&compatibility::status_label(
            runtime.compatibility_input,
            runtime.engine.enabled(),
            super::input::compatibility::is_enabled(),
        ));
        unsafe {
            SetWindowTextW(runtime.status_label, status.as_ptr());
            SetWindowTextW(runtime.toggle_button, toggle.as_ptr());
            SetWindowTextW(runtime.mode_button, mode_button.as_ptr());
            SetWindowTextW(runtime.mixed_input_button, mixed_input_button.as_ptr());
            SetWindowTextW(runtime.mode_switch_button, mode_switch_button.as_ptr());
            SetWindowTextW(runtime.compatibility_label, compatibility_status.as_ptr());
        }
        candidate::refresh(runtime);
    });
}

fn format_window_status(
    runtime_status: &str,
    input_state: &str,
    enabled: bool,
    tray_status: Option<&str>,
) -> String {
    if let Some(tray_status) = tray_status {
        // Keep tray failures in the visible top line and limit the label to three lines.
        format!("{tray_status}\n{input_state}\n{runtime_status}")
    } else if enabled {
        format!("{runtime_status}\n{input_state}\n空白提交首候選；Enter 提交原碼；Esc 取消。")
    } else {
        format!("{runtime_status}\n{input_state}")
    }
}

fn append_initialization_warning(runtime: &mut Runtime, warning: &str) {
    match runtime.initialization_warning.as_mut() {
        Some(existing) => {
            existing.push_str("；");
            existing.push_str(warning);
        }
        None => runtime.initialization_warning = Some(warning.to_owned()),
    }
}

fn append_current_initialization_warning(runtime: &mut Runtime) {
    let warning = runtime.status.clone();
    append_initialization_warning(runtime, &warning);
}

fn merge_visible_warnings(
    tray_warning: Option<&str>,
    settings_warning: Option<&str>,
    initialization_warning: Option<&str>,
    candidate_opacity_warning: Option<&str>,
    typing_sound_warning: Option<&str>,
) -> Option<String> {
    let warnings = [
        tray_warning,
        settings_warning,
        initialization_warning,
        candidate_opacity_warning,
        typing_sound_warning,
    ];
    let combined = warnings
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("；");
    (!combined.is_empty()).then_some(combined)
}

fn apply_candidate_opacity(
    runtime: &mut Runtime,
    percent: i32,
    apply: impl FnOnce(HWND, i32) -> Result<(), String>,
) -> bool {
    if runtime.candidate_applied_opacity_percent == Some(percent) {
        return true;
    }

    match apply(runtime.candidate_window, percent) {
        Ok(()) => {
            runtime.candidate_opacity_percent = percent;
            runtime.candidate_applied_opacity_percent = Some(percent);
            runtime.candidate_opacity_warning = None;
            true
        }
        Err(error) => {
            runtime.candidate_applied_opacity_percent = None;
            runtime.candidate_opacity_warning = Some(format!(
                "候選視窗不透明度套用失敗：{error}；目前候選窗透明度可能無法確認。"
            ));
            false
        }
    }
}

fn select_candidate_opacity(
    runtime: &mut Runtime,
    percent: i32,
    apply: impl FnOnce(HWND, i32) -> Result<(), String>,
) -> bool {
    if !apply_candidate_opacity(runtime, percent, apply) {
        return false;
    }
    runtime.status = format!("候選視窗不透明度已設為 {percent}%。");
    persist_preferences(runtime);
    true
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TypingSoundSetting {
    ToggleEnabled,
    SetVolume(i32),
}

fn service_typing_sound_request(
    runtime: &mut Runtime,
    play: impl FnOnce(i32) -> Result<(), String>,
) -> bool {
    if !runtime.typing_sound_queue.take_requested()
        || !runtime.engine.enabled()
        || !runtime.typing_sound_enabled
        || runtime.typing_sound_volume_percent <= 0
    {
        return false;
    }

    match play(runtime.typing_sound_volume_percent) {
        Ok(()) => runtime.typing_sound_warning = None,
        Err(error) => runtime.typing_sound_warning = Some(error),
    }
    true
}

fn stop_typing_sound(runtime: &mut Runtime, stop: impl FnOnce() -> Result<(), String>) -> bool {
    match stop() {
        Ok(()) => {
            runtime.typing_sound_warning = None;
            true
        }
        Err(error) => {
            runtime.typing_sound_warning = Some(error);
            false
        }
    }
}

fn stop_typing_sound_for_ime_disable(
    runtime: &mut Runtime,
    stop: impl FnOnce() -> Result<(), String>,
) {
    runtime.typing_sound_queue.reset_keys();
    stop_typing_sound(runtime, stop);
}

fn apply_typing_sound_setting(
    runtime: &mut Runtime,
    setting: TypingSoundSetting,
    mut play: impl FnMut(i32) -> Result<(), String>,
    mut stop: impl FnMut() -> Result<(), String>,
) -> bool {
    if let TypingSoundSetting::SetVolume(volume) = setting
        && (!(0..=100).contains(&volume) || volume % 10 != 0)
    {
        return false;
    }

    runtime.typing_sound_queue.cancel_requested();
    if let TypingSoundSetting::SetVolume(volume) = setting {
        runtime.typing_sound_volume_percent = volume;
    } else {
        runtime.typing_sound_enabled = !runtime.typing_sound_enabled;
    }

    let volume = runtime.typing_sound_volume_percent;
    let should_play = match setting {
        TypingSoundSetting::ToggleEnabled => runtime.typing_sound_enabled && volume > 0,
        TypingSoundSetting::SetVolume(volume) => volume > 0,
    };
    let operation_result = if should_play { play(volume) } else { stop() };
    let succeeded = operation_result.is_ok();
    runtime.typing_sound_warning = operation_result.err();

    runtime.status = match (setting, succeeded) {
        (TypingSoundSetting::ToggleEnabled, true) if runtime.typing_sound_enabled && volume > 0 => {
            format!("打字音已啟用並試播（{volume}%）。")
        }
        (TypingSoundSetting::ToggleEnabled, false)
            if runtime.typing_sound_enabled && volume > 0 =>
        {
            format!("打字音已啟用；試播失敗（{volume}%）。")
        }
        (TypingSoundSetting::ToggleEnabled, true) if runtime.typing_sound_enabled => {
            "打字音已啟用，音量 0%（靜音），未試播。".to_owned()
        }
        (TypingSoundSetting::ToggleEnabled, false) if runtime.typing_sound_enabled => {
            "打字音已啟用，音量 0%（靜音），停止播放失敗。".to_owned()
        }
        (TypingSoundSetting::ToggleEnabled, true) => {
            format!("打字音已停用，音量保留 {volume}%，未試播。")
        }
        (TypingSoundSetting::ToggleEnabled, false) => "打字音已停用，但停止播放失敗。".to_owned(),
        (TypingSoundSetting::SetVolume(0), true) => {
            "打字音音量已設為 0%（靜音），未試播。".to_owned()
        }
        (TypingSoundSetting::SetVolume(0), false) => {
            "打字音音量已設為 0%（靜音），停止播放失敗。".to_owned()
        }
        (TypingSoundSetting::SetVolume(_), true) => {
            format!("打字音音量已設為 {volume}%，已試播。")
        }
        (TypingSoundSetting::SetVolume(_), false) => {
            format!("打字音音量已設為 {volume}%，試播失敗。")
        }
    };
    persist_preferences(runtime);
    true
}

fn apply_startup_settings(runtime: &mut Runtime, settings: &Settings) -> i32 {
    if runtime.engine.mode() != settings.startup_mode {
        let _discarded_raw_code = runtime.engine.toggle_mode();
    }
    runtime.engine.set_output_script(settings.output_script);
    runtime.engine.set_mixed_input(settings.mixed_input);
    runtime.startup_mode = settings.startup_mode;
    runtime.compatibility_input = settings.compatibility_input;
    runtime.mode_switch = match settings.mode_switch {
        ModeSwitchKey::ShiftTap => ModeSwitchShortcut::ShiftTap,
        ModeSwitchKey::CtrlSpace => ModeSwitchShortcut::CtrlSpace,
    };
    runtime.candidate_width = settings.candidate_width;
    runtime.candidate_zoom_preference_steps = settings.candidate_zoom_steps;
    runtime.display_options = candidate::DisplayOptions {
        show_short_code: settings.show_short_code,
        show_pronunciation: settings.show_pronunciation,
    };
    runtime.allow_width_switch = settings.allow_width_switch;
    runtime.candidate_opacity_percent = settings.candidate_opacity_percent;
    runtime.typing_sound_enabled = settings.typing_sound_enabled;
    runtime.typing_sound_volume_percent = settings.typing_sound_volume_percent;
    runtime
        .excluded_process_patterns
        .clone_from(&settings.excluded_process_patterns);
    runtime
        .excluded_window_title_patterns
        .clone_from(&settings.excluded_window_title_patterns);
    runtime.exclusion_rules = ExclusionRules::new(
        &runtime.excluded_process_patterns,
        &runtime.excluded_window_title_patterns,
    );
    settings.candidate_zoom_steps
}

fn capture_preferences(runtime: &Runtime) -> Settings {
    Settings {
        startup_mode: runtime.startup_mode,
        compatibility_input: runtime.compatibility_input,
        output_script: runtime.engine.output_script(),
        mixed_input: runtime.engine.mixed_input(),
        mode_switch: match runtime.mode_switch {
            ModeSwitchShortcut::ShiftTap => ModeSwitchKey::ShiftTap,
            ModeSwitchShortcut::CtrlSpace => ModeSwitchKey::CtrlSpace,
        },
        candidate_width: runtime.candidate_width,
        candidate_zoom_steps: runtime.candidate_zoom_preference_steps,
        show_short_code: runtime.display_options.show_short_code,
        show_pronunciation: runtime.display_options.show_pronunciation,
        allow_width_switch: runtime.allow_width_switch,
        candidate_opacity_percent: runtime.candidate_opacity_percent,
        typing_sound_enabled: runtime.typing_sound_enabled,
        typing_sound_volume_percent: runtime.typing_sound_volume_percent,
        excluded_process_patterns: runtime.excluded_process_patterns.clone(),
        excluded_window_title_patterns: runtime.excluded_window_title_patterns.clone(),
    }
}

fn persist_preferences(runtime: &mut Runtime) {
    let settings = capture_preferences(runtime);
    if settings == runtime.saved_settings {
        return;
    }

    match runtime.settings_file.save(&settings) {
        Ok(()) => {
            runtime.saved_settings = settings;
            runtime.settings_warning = None;
        }
        Err(error) => runtime.settings_warning = Some(error),
    }
}

fn format_input_state(runtime: &Runtime) -> String {
    let mode = match runtime.engine.mode() {
        Mode::Chinese => "中文",
        Mode::English => "英文",
    };
    let output_script = match runtime.engine.output_script() {
        OutputScript::Traditional => "繁體",
        OutputScript::Simplified => "簡體",
    };
    let character_width = match runtime.character_width {
        CharacterWidth::Half => "半形",
        CharacterWidth::Full => "全形",
    };
    let mixed_input = if runtime.engine.mixed_input() {
        "開"
    } else {
        "關"
    };
    format!(
        "模式：{mode}／{character_width}｜{output_script}｜混合：{mixed_input}｜切換：{}",
        runtime.mode_switch.label()
    )
}

fn add_tray_icon() -> bool {
    update_tray_icon(false)
}

fn readd_tray_icon() -> bool {
    update_tray_icon(true)
}

fn update_tray_icon(readding: bool) -> bool {
    RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let Some(runtime) = state.as_mut() else {
            return false;
        };
        let tooltip = current_tooltip(runtime);
        let result = if readding {
            runtime.tray.readd(&tooltip)
        } else {
            runtime.tray.add(&tooltip)
        };
        record_tray_update_result(runtime, readding, result)
    })
}

fn record_tray_update_result(
    runtime: &mut Runtime,
    readding: bool,
    result: Result<(), u32>,
) -> bool {
    let added = result.is_ok();
    runtime.tray_status = result.err().map(|error| {
        let action = if readding { "重新加入" } else { "新增" };
        format!("系統匣圖示{action}失敗（Windows 錯誤碼 {error}）。")
    });
    added
}

fn show_main_window(window: HWND) {
    unsafe {
        ShowWindow(window, SW_SHOWNORMAL);
        UpdateWindow(window);
    }
}

unsafe fn create_control(
    instance: windows_sys::Win32::Foundation::HINSTANCE,
    parent: HWND,
    class: &str,
    text: &str,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    id: usize,
) -> HWND {
    let class = wide(class);
    let text = wide(text);
    unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            text.as_ptr(),
            style,
            x,
            y,
            width,
            height,
            parent,
            id as _,
            instance,
            null(),
        )
    }
}

fn about_status() -> String {
    format!("LiuFlow {APP_VERSION}")
}

fn show_about_dialog() {
    let Some(_guard) = AboutDialogGuard::enter() else {
        return;
    };
    let message = wide(&format!("{}\nWindows 中文輸入輔助工具。", about_status()));
    let title = wide("關於 LiuFlow");
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
            0,
            message.as_ptr(),
            title.as_ptr(),
            windows_sys::Win32::UI::WindowsAndMessaging::MB_OK
                | windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION,
        );
    }
}

unsafe fn show_message(message: &str, title: &str) {
    let message = wide(message);
    let title = wide(title);
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
            0,
            message.as_ptr(),
            title.as_ptr(),
            0x0000_0010,
        );
    }
}

pub(super) fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let taskbar_created_message = tray::taskbar_created_message();
    if taskbar_created_message != 0 && message == taskbar_created_message {
        let tray_added = readd_tray_icon();
        let window_visible = unsafe { IsWindowVisible(window) != 0 };
        if should_reveal_main_window_after_tray_readd(tray_added, window_visible) {
            show_main_window(window);
        }
        refresh_window();
        return 0;
    }

    match message {
        WM_COMMAND => {
            let command_id = (wparam & 0xffff) as usize;
            let button = unsafe { GetDlgItem(window, command_id as i32) };
            if is_button_click(wparam, lparam, button) {
                match command_id {
                    ID_TOGGLE => toggle_enabled(),
                    ID_MODE => toggle_input_mode(),
                    ID_MIXED_INPUT => toggle_mixed_input(),
                    ID_MODE_SWITCH_SHORTCUT => toggle_mode_switch_shortcut(),
                    ID_EXIT => request_exit(window),
                    _ => {}
                }
            }
            0
        }
        WM_TRAY_CALLBACK => {
            if tray::is_context_menu_notification(lparam) {
                if let Some(state) = tray_menu_state() {
                    if let Some(command) = tray::show_context_menu(window, state) {
                        dispatch_tray_command(command, window);
                    }
                }
            }
            0
        }
        WM_REFRESH => {
            refresh_window();
            0
        }
        super::input::compatibility::WM_COMPATIBILITY_CHANGED => {
            RUNTIME.with(|state| {
                if let Some(runtime) = state.borrow_mut().as_mut() {
                    compatibility::synchronize_epoch(runtime);
                    if runtime.compatibility_input
                        && runtime.engine.enabled()
                        && !super::input::compatibility::is_enabled()
                    {
                        runtime.status =
                            "相容輸入監測已停止；按鍵已交回目前使用中的程式。".to_owned();
                    }
                }
            });
            refresh_window();
            0
        }
        WM_SUBMIT => {
            submit_pending();
            0
        }
        WM_TYPING_SOUND => {
            let attempted = RUNTIME.with(|state| {
                state.borrow_mut().as_mut().is_some_and(|runtime| {
                    service_typing_sound_request(runtime, typing_sound::play)
                })
            });
            if attempted {
                refresh_window();
            }
            0
        }
        WM_RUN_COMMAND => {
            if let Some(command) = command_from_message_id(wparam) {
                if selected_text::conversion_kind(command).is_some() {
                    if let Some(id) = selected_text::decode_operation_id(lparam) {
                        run_selected_command(window, command, id);
                    } else {
                        set_status("選取轉換序號無效；命令文字未送出。");
                        refresh_window();
                    }
                } else if lparam == 0 {
                    execute_command(command);
                } else {
                    set_status("快速命令資料無效；命令文字未送出。");
                    refresh_window();
                }
            } else {
                RUNTIME.with(|state| {
                    if let Some(runtime) = state.borrow_mut().as_mut() {
                        runtime.status = "無法辨識快速命令；沒有送出命令文字。".to_owned();
                    }
                });
                refresh_window();
            }
            0
        }
        WM_TIMER if wparam == SELECTED_TEXT_TIMER_ID => {
            poll_selected_text(window);
            0
        }
        WM_SET_GAME_MODE => {
            RUNTIME.with(|state| {
                if let Some(runtime) = state.borrow_mut().as_mut() {
                    set_game_mode(runtime, wparam != 0);
                }
            });
            refresh_window();
            0
        }
        WM_FOCUS_CHANGED | WM_FOREGROUND_CHANGED => {
            let event_time = wparam as u32;
            RUNTIME.with(|state| {
                if let Some(runtime) = state.borrow_mut().as_mut() {
                    runtime.selected_text.cancel_for_focus_event(event_time);
                }
            });
            let source_foreground = lparam as HWND;
            let current_foreground = unsafe { GetForegroundWindow() };
            if source_foreground == 0 || source_foreground != current_foreground {
                return 0;
            }
            let rules = RUNTIME.with(|state| {
                state
                    .borrow()
                    .as_ref()
                    .map(|runtime| runtime.exclusion_rules.clone())
            });
            let Some(rules) = rules else {
                return 0;
            };
            let (decision, editable_target) = focus_target_for_focus_event(
                || current_exclusion_decision(&rules),
                || {
                    RUNTIME.with(|state| {
                        state
                            .borrow()
                            .as_ref()
                            .map(runtime_needs_focus_target_validation)
                            .unwrap_or(false)
                    })
                },
                current_focus_target,
            );
            let verified_foreground = unsafe { GetForegroundWindow() };
            if verified_foreground != source_foreground || verified_foreground != current_foreground
            {
                return 0;
            }
            let editable_target =
                editable_target.filter(|target| target.foreground == verified_foreground);
            let changed = RUNTIME.with(|state| {
                let mut state = state.borrow_mut();
                let Some(runtime) = state.as_mut() else {
                    return false;
                };
                let changed = handle_focus_changed(
                    runtime,
                    source_foreground,
                    current_foreground,
                    event_time,
                    decision,
                    editable_target,
                );
                if message == WM_FOREGROUND_CHANGED {
                    record_foreground_transition(
                        runtime,
                        source_foreground,
                        decision,
                        editable_target,
                    );
                }
                changed
            });
            if changed {
                refresh_window();
            }
            0
        }
        WM_CLOSE => {
            cancel_selected_text_for_close(window);
            if custom_dictionary_editor::close() {
                unsafe { DestroyWindow(window) };
            }
            0
        }
        WM_DESTROY => {
            unsafe { KillTimer(window, SELECTED_TEXT_TIMER_ID) };
            super::input::compatibility::set_notification_window(0);
            RUNTIME.with(|state| {
                if let Some(mut runtime) = state.borrow_mut().take() {
                    compatibility::disable(&mut runtime);
                    clear_pending_commits(&mut runtime);
                    let _ = runtime.selected_text.stop_mouse_guard();
                    runtime.typing_sound_queue.reset_keys();
                    let _ = typing_sound::stop();
                    runtime.tray.remove();
                    hook::uninstall(runtime.hook);
                    focus_events::uninstall(runtime.focus_event_hook);
                    if let Some(session) = runtime.diagnostics.take() {
                        session.finish();
                    }
                    candidate::destroy_zoom_font(
                        runtime.candidate_label,
                        runtime.candidate_default_font,
                        runtime.candidate_zoom_font,
                    );
                }
            });
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

fn recover_focus_after_event(
    runtime: &mut Runtime,
    source_foreground: HWND,
    current_foreground: HWND,
    event_time: u32,
) -> bool {
    if source_foreground != current_foreground
        || !runtime
            .focus_passthrough
            .recover_after_focus_event(source_foreground, event_time)
    {
        return false;
    }

    runtime.status = "焦點探測已恢復；下一個字元會重新檢查目前欄位。".to_owned();
    if let Some(session) = runtime.active_diagnostics() {
        let (foreground_pid, focus_pid) =
            super::input::focus::diagnostic_process_ids_for_foreground(source_foreground);
        session.observe(
            super::diagnostics::Event::Focus(super::diagnostics::FocusState::Recovered),
            foreground_pid,
            focus_pid,
            Duration::ZERO,
        );
    }
    true
}

fn cancel_stale_foreground_input(
    runtime: &mut Runtime,
    current_foreground: HWND,
    current_target: Option<FocusTarget>,
) -> bool {
    let current_target = current_target.filter(|target| target.foreground == current_foreground);
    let stale_composition = runtime
        .target
        .map(|target| Some(target) != current_target)
        .unwrap_or_else(|| runtime.engine.code().is_some());
    let removed_commits = runtime
        .pending_commits
        .retain_targets(|target| Some(*target) == current_target);

    if stale_composition {
        let enabled = runtime.engine.enabled();
        runtime.engine.set_enabled(enabled);
        runtime.target = None;
        runtime.shift_taps.invalidate_pending();
        runtime.game_mode_commands.reset();
    }

    let changed = stale_composition || removed_commits > 0;
    if changed {
        runtime.status = "焦點已切換；舊欄位組字與待送內容已取消。".to_owned();
    }
    changed
}

fn runtime_needs_focus_target_validation(runtime: &Runtime) -> bool {
    runtime.target.is_some()
        || runtime.engine.code().is_some()
        || !runtime.pending_commits.is_empty()
}

fn focus_target_for_focus_event(
    decision: impl FnOnce() -> ExclusionDecision,
    needs_focus_validation: impl FnOnce() -> bool,
    probe: impl FnOnce() -> Option<FocusTarget>,
) -> (ExclusionDecision, Option<FocusTarget>) {
    let decision = decision();
    let target = match decision {
        ExclusionDecision::Allowed if needs_focus_validation() => probe(),
        ExclusionDecision::Allowed
        | ExclusionDecision::Excluded(_)
        | ExclusionDecision::Unavailable => None,
    };
    (decision, target)
}

fn handle_focus_changed(
    runtime: &mut Runtime,
    source_foreground: HWND,
    current_foreground: HWND,
    event_time: u32,
    decision: ExclusionDecision,
    current_target: Option<FocusTarget>,
) -> bool {
    if source_foreground == 0 || source_foreground != current_foreground {
        return false;
    }
    let changed = apply_exclusion_decision(runtime, decision);
    match decision {
        ExclusionDecision::Allowed => {
            let recovered = recover_focus_after_event(
                runtime,
                source_foreground,
                current_foreground,
                event_time,
            );
            let stale_input =
                cancel_stale_foreground_input(runtime, current_foreground, current_target);
            recovered || stale_input || changed
        }
        ExclusionDecision::Excluded(_) | ExclusionDecision::Unavailable => changed,
    }
}

fn record_foreground_transition(
    runtime: &Runtime,
    source_foreground: HWND,
    decision: ExclusionDecision,
    current_target: Option<FocusTarget>,
) {
    let Some(session) = runtime.active_diagnostics() else {
        return;
    };

    let (foreground_pid, focus_pid) = current_target.map_or_else(
        || super::input::focus::diagnostic_process_ids_for_foreground(source_foreground),
        |target| target.diagnostic_process_ids(),
    );
    let foreground_state = super::diagnostics::instrumentation::foreground_state(decision);
    session.observe(
        super::diagnostics::Event::Foreground(foreground_state),
        foreground_pid,
        focus_pid,
        Duration::ZERO,
    );
    match decision {
        ExclusionDecision::Allowed => {}
        ExclusionDecision::Excluded(_) => {
            session.observe(
                super::diagnostics::Event::Focus(super::diagnostics::FocusState::Excluded),
                foreground_pid,
                focus_pid,
                Duration::ZERO,
            );
        }
        ExclusionDecision::Unavailable => {
            session.observe(
                super::diagnostics::Event::Focus(super::diagnostics::FocusState::Unknown),
                foreground_pid,
                focus_pid,
                Duration::ZERO,
            );
        }
    }
}

fn set_status(message: &str) {
    RUNTIME.with(|state| {
        if let Some(runtime) = state.borrow_mut().as_mut() {
            runtime.status = message.to_owned();
        }
    });
}

fn run_selected_command(window: HWND, command: Command, id: usize) {
    let (readiness, timer_needed) = RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let Some(runtime) = state.as_mut() else {
            return (selected_text::SubmissionReadiness::Stale, false);
        };
        let readiness = runtime.selected_text.submission_readiness(id, command);
        if readiness == selected_text::SubmissionReadiness::Expired {
            runtime.selected_text.finish_matching(id);
            runtime.status =
                selected_text::message_error(selected_text::CompletionStatus::Expired).to_owned();
        }
        (readiness, runtime.selected_text.timer_needed())
    });
    match readiness {
        selected_text::SubmissionReadiness::Ready => {}
        selected_text::SubmissionReadiness::Expired => {
            if !timer_needed {
                unsafe { KillTimer(window, SELECTED_TEXT_TIMER_ID) };
            }
            refresh_window();
            return;
        }
        selected_text::SubmissionReadiness::AlreadyStarted
        | selected_text::SubmissionReadiness::Stale => return,
    }

    if unsafe {
        SetTimer(
            window,
            SELECTED_TEXT_TIMER_ID,
            SELECTED_TEXT_POLL_INTERVAL_MS,
            None,
        )
    } == 0
    {
        let (cancelled, timer_needed) = RUNTIME.with(|state| {
            let mut state = state.borrow_mut();
            let Some(runtime) = state.as_mut() else {
                return (false, false);
            };
            let cancelled = runtime.selected_text.cancel_matching(id);
            if cancelled {
                runtime.status = "選取轉換無法排程；原文未變更。".to_owned();
            }
            (cancelled, runtime.selected_text.timer_needed())
        });
        if !timer_needed {
            unsafe { KillTimer(window, SELECTED_TEXT_TIMER_ID) };
        }
        if cancelled {
            refresh_window();
        }
        return;
    }

    let (timer_needed, status_changed) = RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let Some(runtime) = state.as_mut() else {
            return (false, false);
        };
        let result = runtime.selected_text.submit(id, command);
        let status_changed = match result {
            selected_text::SubmissionResult::Expired => {
                runtime.status =
                    selected_text::message_error(selected_text::CompletionStatus::Expired)
                        .to_owned();
                true
            }
            selected_text::SubmissionResult::Failed(error) => {
                runtime.status = selected_text::submit_error(error).to_owned();
                true
            }
            selected_text::SubmissionResult::Started
            | selected_text::SubmissionResult::AlreadyStarted
            | selected_text::SubmissionResult::Stale => false,
        };
        (runtime.selected_text.timer_needed(), status_changed)
    });

    if !timer_needed {
        unsafe { KillTimer(window, SELECTED_TEXT_TIMER_ID) };
    }
    if status_changed {
        refresh_window();
    }
}

fn poll_selected_text(window: HWND) {
    let (action, rules) = RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let Some(runtime) = state.as_mut() else {
            return (selected_text::CompletionAction::Ignored, None);
        };
        let action = runtime.selected_text.poll();
        if let selected_text::CompletionAction::Finished(status) = &action {
            runtime.status = selected_text::message_error(*status).to_owned();
        }
        (action, Some(runtime.exclusion_rules.clone()))
    });

    let mut status_changed = matches!(&action, selected_text::CompletionAction::Finished(_));
    if let selected_text::CompletionAction::Commit(task) = action {
        let Some(rules) = rules else {
            return;
        };
        let mouse = task.mouse.clone();
        let result = selected_text::send_commit_with(
            &task,
            &rules,
            |id, activity_current| {
                RUNTIME.with(|state| {
                    state.borrow().as_ref().is_some_and(|runtime| {
                        runtime
                            .selected_text
                            .gate_is_committing(id, activity_current)
                            && runtime.engine.enabled()
                            && runtime.engine.mode() == Mode::Chinese
                            && !runtime.game_mode
                    })
                })
            },
            || {
                mouse.as_ref().is_some_and(
                    crate::platform::windows::input::mouse_guard::MouseStamp::is_current,
                )
            },
            |target, prepared, rules, still_current| {
                super::send_text::send_prepared_text(target, prepared, rules, || still_current())
            },
        );
        let message = match result {
            Ok(()) => "選取轉換結果已送出。".to_owned(),
            Err(error) => selected_text::send_error_message(&error),
        };
        let (finished, timer_needed) = RUNTIME.with(|state| {
            let mut state = state.borrow_mut();
            let Some(runtime) = state.as_mut() else {
                return (false, false);
            };
            let finished = runtime.selected_text.finish_matching(task.id);
            if finished {
                runtime.status = message;
            }
            (finished, runtime.selected_text.timer_needed())
        });
        status_changed |= finished;
        if !timer_needed {
            unsafe { KillTimer(window, SELECTED_TEXT_TIMER_ID) };
        }
    } else {
        let timer_needed = RUNTIME.with(|state| {
            state
                .borrow()
                .as_ref()
                .is_some_and(|runtime| runtime.selected_text.timer_needed())
        });
        if !timer_needed {
            unsafe { KillTimer(window, SELECTED_TEXT_TIMER_ID) };
        }
    }
    if status_changed {
        refresh_window();
    }
}

fn cancel_selected_text_for_close(window: HWND) {
    RUNTIME.with(|state| {
        if let Some(runtime) = state.borrow_mut().as_mut() {
            runtime.selected_text.cancel();
        }
    });
    unsafe { KillTimer(window, SELECTED_TEXT_TIMER_ID) };
}

fn execute_command(command: Command) {
    let mut show_about = false;
    let mut toggle_diagnostics = false;
    let mut open_custom_dictionary = false;
    let mut toggle_compatibility = false;
    RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let Some(runtime) = state.as_mut() else {
            return;
        };
        let mut save_preferences = false;
        runtime.target = None;
        match command {
            Command::About => {
                runtime.status = about_status();
                show_about = true;
            }
            Command::ShortWindow | Command::LongWindow => {
                if let Some(width) = candidate::candidate_width_for_command(command) {
                    save_preferences = width != runtime.candidate_width;
                    runtime.candidate_width = width;
                    runtime.status = format!("候選視窗寬度已設為 {width} px。");
                }
            }
            Command::IncreaseZoom | Command::DecreaseZoom => {
                let current = runtime.candidate_zoom_steps;
                let next = candidate::zoom_steps_after_command(current, command)
                    .expect("zoom command should have a zoom step");
                if next == current {
                    let bound = if command == Command::IncreaseZoom {
                        candidate::MAX_ZOOM_STEPS * 10
                    } else {
                        candidate::MIN_ZOOM_STEPS * 10
                    };
                    runtime.status = format!("候選視窗縮放已達 {bound}% 邊界。");
                } else if candidate::set_zoom(runtime, next).is_ok() {
                    runtime.candidate_zoom_preference_steps = runtime.candidate_zoom_steps;
                    save_preferences = true;
                    runtime.status = format!(
                        "候選視窗縮放已設為 {}%。",
                        runtime.candidate_zoom_steps * 10
                    );
                } else {
                    runtime.status = "候選視窗字型建立失敗，縮放維持原設定。".to_owned();
                }
            }
            Command::SimplifiedOutput | Command::TraditionalOutput => {
                runtime.status = output_script_status(runtime.engine.output_script()).to_owned();
                save_preferences = true;
            }
            Command::OpenCustomDictionary => {
                open_custom_dictionary = true;
            }
            Command::ToggleCompatibilityInput => toggle_compatibility = true,
            Command::SelectedCodesToText | Command::SelectedTextToCodes => {}
            Command::ToggleDiagnostics => toggle_diagnostics = true,
        }
        if save_preferences {
            persist_preferences(runtime);
        }
    });
    if toggle_compatibility {
        return toggle_compatibility_input();
    }
    if toggle_diagnostics {
        return diagnostic_controls::toggle();
    }
    refresh_window();
    if show_about {
        show_about_dialog();
    }
    if open_custom_dictionary {
        open_custom_dictionary_editor();
    }
}

fn tray_menu_state() -> Option<tray::MenuState> {
    RUNTIME.with(|state| {
        state.borrow().as_ref().map(|runtime| tray::MenuState {
            recording: diagnostic_controls::recording_state(runtime),
            enabled: runtime.engine.enabled(),
            compatibility_input: runtime.compatibility_input,
            mode: runtime.engine.mode(),
            mixed_input: runtime.engine.mixed_input(),
            game_mode: runtime.game_mode,
            output_script: runtime.engine.output_script(),
            startup_mode: runtime.startup_mode,
            display_options: runtime.display_options,
            character_width: runtime.character_width,
            allow_width_switch: runtime.allow_width_switch,
            candidate_opacity_percent: runtime.candidate_opacity_percent,
            typing_sound_enabled: runtime.typing_sound_enabled,
            typing_sound_volume_percent: runtime.typing_sound_volume_percent,
        })
    })
}

fn dispatch_tray_command(command: TrayCommand, window: HWND) {
    match command {
        TrayCommand::ToggleDiagnostics => diagnostic_controls::toggle(),
        TrayCommand::ShowMainWindow => unsafe {
            ShowWindow(window, SW_SHOWNORMAL);
            SetForegroundWindow(window);
        },
        TrayCommand::ToggleEnabled => toggle_enabled(),
        TrayCommand::ToggleCompatibilityInput => toggle_compatibility_input(),
        TrayCommand::ToggleGameMode => toggle_game_mode(),
        TrayCommand::SelectChinese => select_input_mode(Mode::Chinese),
        TrayCommand::SelectEnglish => select_input_mode(Mode::English),
        TrayCommand::SelectSimplifiedOutput => select_output_script(OutputScript::Simplified),
        TrayCommand::SelectTraditionalOutput => select_output_script(OutputScript::Traditional),
        TrayCommand::ToggleMixedInput => toggle_mixed_input(),
        TrayCommand::ToggleStartupMode => toggle_startup_mode(),
        TrayCommand::ToggleShortCode => toggle_short_code(),
        TrayCommand::TogglePronunciation => toggle_pronunciation(),
        TrayCommand::ToggleCharacterWidth => toggle_character_width(),
        TrayCommand::ToggleWidthShortcut => toggle_width_shortcut(),
        TrayCommand::SetCandidateOpacity(percent) => set_candidate_opacity(percent),
        TrayCommand::ToggleTypingSound => toggle_typing_sound(),
        TrayCommand::SetTypingSoundVolume(percent) => set_typing_sound_volume(percent),
        TrayCommand::OpenCustomDictionary => open_custom_dictionary_editor(),
        TrayCommand::About => show_about_dialog(),
        TrayCommand::Exit => request_exit(window),
    }
}

fn set_candidate_opacity(percent: i32) {
    RUNTIME.with(|state| {
        if let Some(runtime) = state.borrow_mut().as_mut() {
            select_candidate_opacity(runtime, percent, candidate::set_opacity);
        }
    });
    refresh_window();
}

fn toggle_typing_sound() {
    RUNTIME.with(|state| {
        if let Some(runtime) = state.borrow_mut().as_mut() {
            apply_typing_sound_setting(
                runtime,
                TypingSoundSetting::ToggleEnabled,
                typing_sound::play,
                typing_sound::stop,
            );
        }
    });
    refresh_window();
}

fn set_typing_sound_volume(percent: i32) {
    RUNTIME.with(|state| {
        if let Some(runtime) = state.borrow_mut().as_mut() {
            apply_typing_sound_setting(
                runtime,
                TypingSoundSetting::SetVolume(percent),
                typing_sound::play,
                typing_sound::stop,
            );
        }
    });
    refresh_window();
}

fn request_exit(window: HWND) {
    cancel_selected_text_for_close(window);
    unsafe {
        PostMessageW(window, WM_CLOSE, 0, 0);
    }
}

fn open_custom_dictionary_editor() {
    let paths = RUNTIME.with(|state| {
        state
            .borrow()
            .as_ref()
            .map(|runtime| (runtime.main_window, runtime.executable_path.clone()))
    });
    let Some((owner, executable_path)) = paths else {
        return;
    };
    let path = dictionary_files::custom_dictionary_path(&executable_path);
    if let Err(error) =
        custom_dictionary_editor::open(owner, &path, reload_custom_dictionary_after_save)
    {
        let message = format!("無法開啟自定詞庫編輯器：{error}");
        RUNTIME.with(|state| {
            if let Some(runtime) = state.borrow_mut().as_mut() {
                runtime.status = message.clone();
            }
        });
        refresh_window();
        unsafe { show_message(&message, "LiuFlow：自定詞庫") };
    }
}

fn reload_custom_dictionary_after_save() -> Result<(), String> {
    let result = RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let runtime = state
            .as_mut()
            .ok_or_else(|| "LiuFlow 已結束，無法重新載入字庫".to_owned())?;
        reload_dictionary_state(runtime)
    });
    if let Err(error) = &result {
        RUNTIME.with(|state| {
            if let Some(runtime) = state.borrow_mut().as_mut() {
                runtime.status = format!("自定詞庫已儲存，但未能即時套用：{error}");
            }
        });
    }
    refresh_window();
    result
}

fn reload_dictionary_state(runtime: &mut Runtime) -> Result<(), String> {
    runtime.selected_text.cancel();
    let loaded =
        dictionary_files::load_with_custom_json(&runtime.dictionary_path, &runtime.executable_path)
            .map_err(|error| format!("重新載入基本字庫失敗：{error}"))?;
    match loaded.custom_json {
        CustomJsonLoad::Loaded { .. } => {}
        CustomJsonLoad::Absent { path } => {
            return Err(format!("儲存後找不到自定詞庫：{}", path.display()));
        }
        CustomJsonLoad::Ignored { path, reason } => {
            return Err(format!(
                "重新載入自定詞庫失敗：{}：{reason}",
                path.display()
            ));
        }
    }
    runtime.engine.replace_dictionary(loaded.dictionary);
    runtime.target = None;
    runtime.focus_passthrough.reset();
    runtime.game_mode_commands.reset();
    runtime.status = "自定詞庫已儲存並即時套用。".to_owned();
    Ok(())
}

fn select_output_script(script: OutputScript) {
    RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let Some(runtime) = state.as_mut() else {
            return;
        };
        let changed = runtime.engine.output_script() != script;
        select_output_script_state(runtime, script);
        if changed {
            persist_preferences(runtime);
        }
    });
    refresh_window();
}

fn select_output_script_state(runtime: &mut Runtime, script: OutputScript) {
    if runtime.engine.output_script() == script {
        return;
    }

    runtime.selected_text.cancel();
    runtime.engine.set_output_script(script);
    runtime.target = None;
    runtime.focus_passthrough.reset();
    runtime.game_mode_commands.reset();
    runtime.status = output_script_status(script).to_owned();
}

fn output_script_status(script: OutputScript) -> &'static str {
    match script {
        OutputScript::Traditional => "輸出字形已切換為繁體。",
        OutputScript::Simplified => "輸出字形已切換為簡體。",
    }
}

fn select_input_mode(mode: Mode) {
    RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let Some(runtime) = state.as_mut() else {
            return;
        };
        select_input_mode_state(runtime, mode);
    });
    refresh_window();
}

fn select_input_mode_state(runtime: &mut Runtime, mode: Mode) {
    runtime.game_mode_commands.reset();
    let was_game_mode = runtime.game_mode;
    if was_game_mode {
        set_game_mode(runtime, false);
    }
    if runtime.engine.mode() != mode {
        runtime.shift_taps.invalidate_pending();
        let _discarded_raw_code = runtime.engine.toggle_mode();
        runtime.target = None;
        runtime.focus_passthrough.reset();
        clear_pending_commits(runtime);
        runtime.status = match mode {
            Mode::Chinese => "已切換至中文模式。".to_owned(),
            Mode::English => "已切換至英文模式。".to_owned(),
        };
    }
}

fn submit_pending() {
    let mut final_status = None;
    let rules = RUNTIME.with(|state| {
        state
            .borrow()
            .as_ref()
            .map(|runtime| runtime.exclusion_rules.clone())
    });
    let Some(rules) = rules else {
        return;
    };
    loop {
        let pending = RUNTIME.with(|state| {
            state
                .borrow_mut()
                .as_mut()
                .and_then(|runtime| runtime.pending_commits.pop_front())
        });
        let Some(pending) = pending else {
            break;
        };

        let diagnostic_started = RUNTIME.with(|state| {
            state
                .borrow()
                .as_ref()
                .and_then(Runtime::active_diagnostics)
                .map(|_| Instant::now())
        });
        let result = super::send_text::send_text(pending.target, &pending.text, &rules);
        if let Some(started) = diagnostic_started {
            let elapsed = started.elapsed();
            let (foreground_pid, focus_pid) = pending.target.diagnostic_process_ids();
            let send_state = super::diagnostics::instrumentation::send_state(&result);
            RUNTIME.with(|state| {
                if let Some(session) = state
                    .borrow()
                    .as_ref()
                    .and_then(Runtime::active_diagnostics)
                {
                    session.observe(
                        super::diagnostics::Event::Send(send_state),
                        foreground_pid,
                        focus_pid,
                        elapsed,
                    );
                }
            });
        }
        match result {
            Ok(()) => final_status = Some("文字已送出。".to_owned()),
            Err(super::send_text::SendError::Preparation(
                super::send_text::PreparationError::TooLarge,
            )) => final_status = Some("文字內容過長，無法送出。".to_owned()),
            Err(super::send_text::SendError::Preparation(
                super::send_text::PreparationError::AllocationFailed,
            )) => final_status = Some("記憶體不足，無法準備文字輸入。".to_owned()),
            Err(super::send_text::SendError::Cancelled) => {
                final_status = Some("目標內容已變更，文字未送出。".to_owned());
            }
            Err(super::send_text::SendError::Partial(count, expected)) => {
                final_status = Some(format!(
                    "送字結果不完整（{count}/{expected} 個輸入事件）；未自動重送。"
                ));
            }
            Err(super::send_text::SendError::StaleTarget) => {
                final_status = Some("送字前焦點已變更，已取消且未重送。".to_owned());
            }
            Err(super::send_text::SendError::Excluded(reason)) => {
                let decision = ExclusionDecision::Excluded(reason);
                RUNTIME.with(|state| {
                    if let Some(runtime) = state.borrow_mut().as_mut() {
                        apply_exclusion_decision(runtime, decision);
                        clear_pending_commits(runtime);
                    }
                });
                final_status = Some(exclusion_status(decision));
                break;
            }
            Err(super::send_text::SendError::ExclusionUnavailable) => {
                let decision = ExclusionDecision::Unavailable;
                RUNTIME.with(|state| {
                    if let Some(runtime) = state.borrow_mut().as_mut() {
                        apply_exclusion_decision(runtime, decision);
                        clear_pending_commits(runtime);
                    }
                });
                final_status = Some(exclusion_status(decision));
                break;
            }
        }
    }
    if let Some(final_status) = final_status {
        RUNTIME.with(|state| {
            let mut state = state.borrow_mut();
            if let Some(runtime) = state.as_mut() {
                runtime.status =
                    commit_batch_status(final_status, runtime.pending_commit_warning.take());
            }
        });
    }
    refresh_window();
}

fn commit_batch_status(final_status: String, warning: Option<String>) -> String {
    warning.unwrap_or(final_status)
}

pub(super) fn enqueue_commit(
    runtime: &mut Runtime,
    target: FocusTarget,
    text: String,
    queued_status: &str,
) {
    let result = runtime
        .pending_commits
        .enqueue(PendingCommit { target, text }, || {
            let posted = unsafe { PostMessageW(runtime.main_window, WM_SUBMIT, 0, 0) };
            if posted == 0 {
                Err(unsafe { GetLastError() })
            } else {
                Ok(())
            }
        });
    runtime.status = match result {
        Ok(()) => queued_status.to_owned(),
        Err(EnqueueError::Full) => {
            let message =
                format!("送字佇列已滿（最多 {MAX_PENDING_COMMITS} 筆）；本次已取消且未重送。");
            runtime.pending_commit_warning = Some(message.clone());
            message
        }
        Err(EnqueueError::PostFailed(error)) => {
            let message = format!("無法排入送字作業（Windows 錯誤碼 {error}）；已取消且未重送。");
            runtime.pending_commit_warning = Some(message.clone());
            message
        }
    };
}

pub(super) fn clear_pending_commits(runtime: &mut Runtime) {
    runtime.pending_commits.clear();
    runtime.pending_commit_warning = None;
    runtime.selected_text.cancel();
}

pub(super) fn apply_exclusion_decision(runtime: &mut Runtime, decision: ExclusionDecision) -> bool {
    let previous = runtime.last_exclusion_decision;
    let changed = previous != Some(decision);
    let was_blocked = matches!(
        previous,
        Some(ExclusionDecision::Excluded(_) | ExclusionDecision::Unavailable)
    );
    runtime.last_exclusion_decision = Some(decision);
    let mut status_changed = false;

    match decision {
        ExclusionDecision::Allowed => {
            if changed && was_blocked {
                runtime.status = "排除檢查已通過；若仍無法輸入，請重新點選文字欄位。".to_owned();
                status_changed = true;
            }
        }
        ExclusionDecision::Excluded(_) | ExclusionDecision::Unavailable => {
            let enabled = runtime.engine.enabled();
            runtime.engine.set_enabled(enabled);
            runtime.target = None;
            clear_pending_commits(runtime);
            runtime.game_mode_commands.reset();
            runtime.shift_taps.invalidate_pending();
            if changed {
                runtime.status = exclusion_status(decision);
                status_changed = true;
            }
        }
    }
    status_changed
}

fn reset_exclusion_observation(runtime: &mut Runtime) {
    runtime.last_exclusion_decision = None;
}

fn exclusion_status(decision: ExclusionDecision) -> String {
    match decision {
        ExclusionDecision::Allowed => String::new(),
        ExclusionDecision::Excluded(ExclusionReason::Process) => {
            "目前前景程式符合排除設定；組字已取消。".to_owned()
        }
        ExclusionDecision::Excluded(ExclusionReason::WindowTitle) => {
            "目前前景視窗標題符合排除設定；組字已取消。".to_owned()
        }
        ExclusionDecision::Unavailable => "無法確認目前前景程式；組字已取消。".to_owned(),
    }
}

fn clear_shortcut_change_state(
    engine: &mut Engine,
    target: &mut Option<FocusTarget>,
    pending_commits: &mut PendingCommitQueue<FocusTarget>,
    pending_commit_warning: &mut Option<String>,
) {
    let enabled = engine.enabled();
    engine.set_enabled(enabled);
    *target = None;
    pending_commits.clear();
    *pending_commit_warning = None;
}

pub(super) fn set_game_mode(runtime: &mut Runtime, game_mode: bool) -> bool {
    if game_mode && !runtime.engine.enabled() {
        return false;
    }
    if !game_mode && !runtime.game_mode {
        return false;
    }

    let needs_english = runtime.engine.mode() != Mode::English;
    if runtime.game_mode == game_mode && !needs_english {
        return false;
    }

    runtime.game_mode = game_mode;
    let enabled = runtime.engine.enabled();
    runtime.engine.set_enabled(enabled);
    if needs_english {
        let _discarded_raw_code = runtime.engine.toggle_mode();
    }
    runtime.target = None;
    runtime.focus_passthrough.reset();
    clear_pending_commits(runtime);
    runtime.shift_taps.reset();
    runtime.ctrl_space_keys.reset();
    runtime.game_mode_commands.reset();
    runtime.status = if game_mode {
        "已進入遊戲模式；按鍵將直接送至目前視窗。".to_owned()
    } else {
        "遊戲模式已解除；目前為英文模式。".to_owned()
    };
    true
}

fn reset_game_mode(runtime: &mut Runtime) {
    runtime.game_mode = false;
    runtime.game_mode_commands.reset();
    runtime.shift_taps.reset();
    runtime.ctrl_space_keys.reset();
}

fn toggle_game_mode() {
    RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        if let Some(runtime) = state.as_mut() {
            set_game_mode(runtime, !runtime.game_mode);
        }
    });
    refresh_window();
}

fn toggle_enabled() {
    RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let Some(runtime) = state.as_mut() else {
            return;
        };
        runtime.shift_taps.invalidate_pending();

        if runtime.engine.enabled() {
            compatibility::disable(runtime);
            reset_game_mode(runtime);
            reset_exclusion_observation(runtime);
            runtime.engine.set_enabled(false);
            stop_typing_sound_for_ime_disable(runtime, typing_sound::stop);
            runtime.target = None;
            runtime.focus_passthrough.reset();
            set_uia_ready(false);
            clear_pending_commits(runtime);
            let mouse_stop_failed = runtime.selected_text.stop_mouse_guard().is_some();
            unsafe { KillTimer(runtime.main_window, SELECTED_TEXT_TIMER_ID) };
            runtime.status = if mouse_stop_failed {
                "已停用；滑鼠選取監測停止時發生錯誤。".to_owned()
            } else {
                "已停用。".to_owned()
            };
            hook::uninstall(runtime.hook);
            runtime.hook = 0;
        } else {
            let uia_ready = browser_focus::warm_up();
            set_uia_ready(uia_ready);
            match hook::install() {
                Ok(hook) => {
                    runtime.hook = hook;
                    runtime.modifier_keys_down = current_modifier_keys();
                    reset_exclusion_observation(runtime);
                    runtime.engine.set_enabled(true);
                    runtime.target = None;
                    runtime.focus_passthrough.reset();
                    let mouse_ready = runtime.selected_text.start_mouse_guard().is_ok();
                    let compatibility_active = compatibility::apply_preference(runtime);
                    runtime.status = if runtime.compatibility_input && !compatibility_active {
                        "已啟用；相容輸入監測不可用，請確認焦點與滑鼠監測。".to_owned()
                    } else if !mouse_ready {
                        "已啟用；滑鼠選取監測不可用，選取轉換無法使用。一般文字輸入仍可使用。"
                            .to_owned()
                    } else if !runtime.selected_text.worker_available() {
                        "已啟用；選取轉換背景工作不可用。一般文字輸入仍可使用。".to_owned()
                    } else if uia_ready {
                        "已啟用。請在可編輯文字欄位輸入英文字碼。".to_owned()
                    } else {
                        "已啟用；瀏覽器欄位探測不可用，一般文字欄仍可輸入。".to_owned()
                    };
                }
                Err(error) => {
                    set_uia_ready(false);
                    runtime.status = format!("安裝鍵盤 hook 失敗，Windows 錯誤碼 {error}。");
                }
            }
        }
    });
    refresh_window();
}

fn toggle_compatibility_input() {
    RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let Some(runtime) = state.as_mut() else {
            return;
        };
        compatibility::toggle_preference_state(runtime);
        let active = compatibility::apply_preference(runtime);
        persist_preferences(runtime);
        runtime.status = if !runtime.compatibility_input {
            "相容輸入已關閉。".to_owned()
        } else if runtime.engine.enabled() && active {
            "相容輸入已啟用。".to_owned()
        } else if runtime.engine.enabled() {
            "相容輸入監測不可用；設定已保留，按鍵暫時直接交給目前使用中的程式。".to_owned()
        } else {
            "相容輸入已設定；啟用 LiuFlow 後套用。".to_owned()
        };
    });
    refresh_window();
}

fn toggle_input_mode() {
    RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let Some(runtime) = state.as_mut() else {
            return;
        };

        if runtime.game_mode {
            set_game_mode(runtime, false);
        }
        runtime.game_mode_commands.reset();
        runtime.shift_taps.invalidate_pending();
        let _discarded_raw_code = runtime.engine.toggle_mode();
        runtime.target = None;
        runtime.focus_passthrough.reset();
        clear_pending_commits(runtime);
        runtime.status = match runtime.engine.mode() {
            Mode::Chinese => "已切換至中文模式。".to_owned(),
            Mode::English => "已切換至英文模式。".to_owned(),
        };
    });
    refresh_window();
}

fn toggle_mixed_input() {
    RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let Some(runtime) = state.as_mut() else {
            return;
        };

        toggle_mixed_input_state(runtime);
        persist_preferences(runtime);
    });
    refresh_window();
}

fn toggle_mixed_input_state(runtime: &mut Runtime) {
    let mixed_input = !runtime.engine.mixed_input();
    runtime.engine.set_mixed_input(mixed_input);
    runtime.target = None;
    clear_pending_commits(runtime);
    runtime.status = if mixed_input {
        "混合輸入已開啟。".to_owned()
    } else {
        "混合輸入已關閉。".to_owned()
    };
}

fn toggle_startup_mode() {
    RUNTIME.with(|state| {
        if let Some(runtime) = state.borrow_mut().as_mut() {
            toggle_startup_mode_state(runtime);
            persist_preferences(runtime);
        }
    });
    refresh_window();
}

fn toggle_startup_mode_state(runtime: &mut Runtime) {
    runtime.startup_mode = match runtime.startup_mode {
        Mode::Chinese => Mode::English,
        Mode::English => Mode::Chinese,
    };
    runtime.status = match runtime.startup_mode {
        Mode::Chinese => "下次啟動使用中文模式。".to_owned(),
        Mode::English => "下次啟動使用英文模式。".to_owned(),
    };
}

fn toggle_short_code() {
    RUNTIME.with(|state| {
        if let Some(runtime) = state.borrow_mut().as_mut() {
            toggle_short_code_state(runtime);
            persist_preferences(runtime);
        }
    });
    refresh_window();
}

fn toggle_short_code_state(runtime: &mut Runtime) {
    runtime.display_options.show_short_code = !runtime.display_options.show_short_code;
    runtime.status = if runtime.display_options.show_short_code {
        "候選字列已顯示短根。".to_owned()
    } else {
        "候選字列已隱藏短根。".to_owned()
    };
}

fn toggle_pronunciation() {
    RUNTIME.with(|state| {
        if let Some(runtime) = state.borrow_mut().as_mut() {
            toggle_pronunciation_state(runtime);
            persist_preferences(runtime);
        }
    });
    refresh_window();
}

fn toggle_pronunciation_state(runtime: &mut Runtime) {
    runtime.display_options.show_pronunciation = !runtime.display_options.show_pronunciation;
    runtime.status = if runtime.display_options.show_pronunciation {
        "候選字列已顯示提示注音。".to_owned()
    } else {
        "候選字列已隱藏提示注音。".to_owned()
    };
}

fn toggle_character_width() {
    RUNTIME.with(|state| {
        if let Some(runtime) = state.borrow_mut().as_mut() {
            toggle_character_width_state(runtime);
        }
    });
    refresh_window();
}

pub(super) fn toggle_character_width_state(runtime: &mut Runtime) {
    runtime.selected_text.cancel();
    runtime.character_width = match runtime.character_width {
        CharacterWidth::Half => CharacterWidth::Full,
        CharacterWidth::Full => CharacterWidth::Half,
    };
    runtime.status = match runtime.character_width {
        CharacterWidth::Half => "輸入寬度已切換為半形。".to_owned(),
        CharacterWidth::Full => "輸入寬度已切換為全形。".to_owned(),
    };
}

fn toggle_width_shortcut() {
    RUNTIME.with(|state| {
        if let Some(runtime) = state.borrow_mut().as_mut() {
            toggle_width_shortcut_state(runtime);
            persist_preferences(runtime);
        }
    });
    refresh_window();
}

fn toggle_width_shortcut_state(runtime: &mut Runtime) {
    runtime.selected_text.cancel();
    runtime.allow_width_switch = !runtime.allow_width_switch;
    runtime.status = if runtime.allow_width_switch {
        "已允許使用 Shift+Space 切換全半形。".to_owned()
    } else {
        "已停用 Shift+Space 全半形切換。".to_owned()
    };
}

fn toggle_mode_switch_shortcut() {
    RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let Some(runtime) = state.as_mut() else {
            return;
        };
        toggle_mode_switch_shortcut_state(runtime);
        persist_preferences(runtime);
    });
    refresh_window();
}

fn toggle_mode_switch_shortcut_state(runtime: &mut Runtime) {
    runtime.shift_taps.invalidate_pending();
    runtime.selected_text.cancel();
    clear_shortcut_change_state(
        &mut runtime.engine,
        &mut runtime.target,
        &mut runtime.pending_commits,
        &mut runtime.pending_commit_warning,
    );
    runtime.mode_switch = runtime.mode_switch.toggle();
    runtime.status = match runtime.mode_switch {
        ModeSwitchShortcut::ShiftTap => "模式切換鍵已設為 Shift；組字與待送文字已清除。".to_owned(),
        ModeSwitchShortcut::CtrlSpace => {
            "模式切換鍵已設為 Ctrl+Space；組字與待送文字已清除。".to_owned()
        }
    };
}

fn is_button_click(wparam: WPARAM, lparam: LPARAM, button: HWND) -> bool {
    let notification = (wparam >> 16) & 0xffff;
    button != 0 && lparam != 0 && lparam as HWND == button && notification == BN_CLICKED
}

#[cfg(test)]
mod tests;
