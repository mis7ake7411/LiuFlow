use std::{
    cell::RefCell,
    mem::zeroed,
    path::{Path, PathBuf},
    ptr::null,
};

use windows_sys::Win32::{
    Foundation::{GetLastError, HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::{COLOR_WINDOW, HFONT, UpdateWindow},
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetDlgItem, GetMessageW,
        HHOOK, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, SW_SHOWNORMAL,
        SetForegroundWindow, SetWindowTextW, ShowWindow, WM_APP, WM_CLOSE, WM_COMMAND, WM_DESTROY,
        WNDCLASSW, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    },
};

use liuflow::core::{
    dictionary::Dictionary,
    engine::{Command, Engine, Mode},
};

use super::{
    browser_focus, candidate,
    commit_queue::{EnqueueError, MAX_PENDING_COMMITS, PendingCommit, PendingCommitQueue},
    hook,
    input::{
        game_mode::GameModeCommandRecognizer,
        keyboard::{CtrlSpaceKeyTracker, ShiftTapTracker, current_modifier_keys},
    },
    tray::{self, TrayCommand},
};

const ID_TOGGLE: usize = 1001;
const ID_EXIT: usize = 1002;
const ID_MODE: usize = 1003;
const ID_MIXED_INPUT: usize = 1004;
const ID_MODE_SWITCH_SHORTCUT: usize = 1005;
const BN_CLICKED: usize = 0;
pub(super) const WM_REFRESH: u32 = WM_APP + 1;
pub(super) const WM_SUBMIT: u32 = WM_APP + 2;
pub(super) const WM_TRAY_CALLBACK: u32 = WM_APP + 3;
pub(super) const WM_RUN_COMMAND: u32 = WM_APP + 4;
pub(super) const WM_SET_GAME_MODE: u32 = WM_APP + 5;

const COMMAND_ID_ABOUT: usize = 1;
const COMMAND_ID_SHORT_WINDOW: usize = 2;
const COMMAND_ID_LONG_WINDOW: usize = 3;
const COMMAND_ID_INCREASE_ZOOM: usize = 4;
const COMMAND_ID_DECREASE_ZOOM: usize = 5;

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
        Command::ShortWindow => COMMAND_ID_SHORT_WINDOW,
        Command::LongWindow => COMMAND_ID_LONG_WINDOW,
        Command::IncreaseZoom => COMMAND_ID_INCREASE_ZOOM,
        Command::DecreaseZoom => COMMAND_ID_DECREASE_ZOOM,
    }
}

fn command_from_message_id(message_id: WPARAM) -> Option<Command> {
    match message_id {
        COMMAND_ID_ABOUT => Some(Command::About),
        COMMAND_ID_SHORT_WINDOW => Some(Command::ShortWindow),
        COMMAND_ID_LONG_WINDOW => Some(Command::LongWindow),
        COMMAND_ID_INCREASE_ZOOM => Some(Command::IncreaseZoom),
        COMMAND_ID_DECREASE_ZOOM => Some(Command::DecreaseZoom),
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

#[derive(Clone, Copy, Debug)]
pub(super) struct FocusTarget {
    pub(super) foreground: HWND,
    pub(super) focus: HWND,
    pub(super) process_id: u32,
    pub(super) uia_token: Option<super::browser_focus::ElementToken>,
}

impl PartialEq for FocusTarget {
    fn eq(&self, other: &Self) -> bool {
        if self.foreground != other.foreground || self.process_id != other.process_id {
            return false;
        }

        match (self.uia_token, other.uia_token) {
            (Some(left), Some(right)) => left == right,
            (None, None) => self.focus == other.focus,
            _ => false,
        }
    }
}

impl Eq for FocusTarget {}

impl FocusTarget {
    pub(super) fn win32(foreground: HWND, focus: HWND, process_id: u32) -> Self {
        Self {
            foreground,
            focus,
            process_id,
            uia_token: None,
        }
    }

    pub(super) fn uia(
        foreground: HWND,
        focus: HWND,
        process_id: u32,
        token: super::browser_focus::ElementToken,
    ) -> Self {
        Self {
            foreground,
            focus,
            process_id,
            uia_token: Some(token),
        }
    }
}

pub(super) struct Runtime {
    pub(super) engine: Engine,
    pub(super) game_mode: bool,
    pub(super) game_mode_commands: GameModeCommandRecognizer,
    pub(super) main_window: HWND,
    pub(super) status_label: HWND,
    pub(super) toggle_button: HWND,
    pub(super) mode_button: HWND,
    pub(super) mixed_input_button: HWND,
    pub(super) mode_switch_button: HWND,
    pub(super) candidate_window: HWND,
    pub(super) candidate_label: HWND,
    pub(super) hook: HHOOK,
    pub(super) target: Option<FocusTarget>,
    pub(super) focus_passthrough: hook::FocusPassThroughGuard,
    pub(super) pending_commits: PendingCommitQueue<FocusTarget>,
    pub(super) pending_commit_warning: Option<String>,
    pub(super) swallowed_keys: [bool; 256],
    pub(super) command_key_repeat: CommandKeyRepeatState,
    pub(super) candidate_width: i32,
    pub(super) candidate_default_font: HFONT,
    pub(super) candidate_zoom_steps: i32,
    pub(super) candidate_zoom_font: HFONT,
    pub(super) modifier_keys_down: [bool; 256],
    pub(super) shift_taps: ShiftTapTracker,
    pub(super) ctrl_space_keys: CtrlSpaceKeyTracker,
    pub(super) mode_switch: ModeSwitchShortcut,
    pub(super) status: String,
    pub(super) tray: tray::TrayIcon,
    pub(super) tray_status: Option<String>,
}

thread_local! {
    pub(super) static RUNTIME: RefCell<Option<Runtime>> = const { RefCell::new(None) };
}

fn dictionary_path_from(executable: &Path, supplied_path: Option<PathBuf>) -> PathBuf {
    supplied_path.unwrap_or_else(|| executable.with_file_name("liu.json"))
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

    let dictionary = match Dictionary::from_path(&dictionary_path) {
        Ok(dictionary) => dictionary,
        Err(error) => {
            let message = format!(
                "無法載入字庫：{}\n{error}\n請將有權使用的 liu.json 放在 liuflow.exe 旁，或在啟動時指定字庫路徑。",
                dictionary_path.display()
            );
            unsafe { show_message(&message, "LiuFlow：字庫載入失敗") };
            return;
        }
    };

    unsafe {
        let instance = GetModuleHandleW(null());
        if instance == 0 {
            show_message("無法取得程式執行個體。", "LiuFlow：啟動失敗");
            return;
        }
        let _ = tray::taskbar_created_message();

        let window_class = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: 0,
            hCursor: LoadCursorW(0, windows_sys::Win32::UI::WindowsAndMessaging::IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as _,
            lpszMenuName: null(),
            lpszClassName: MAIN_CLASS.as_ptr(),
        };
        if RegisterClassW(&window_class) == 0 {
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
            300,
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
        let (candidate_window, candidate_label) = candidate::create(instance, main_window);
        if status_label == 0
            || toggle_button == 0
            || mode_button == 0
            || mixed_input_button == 0
            || exit_button == 0
            || mode_switch_button == 0
            || candidate_window == 0
            || candidate_label == 0
        {
            show_message("無法建立 LiuFlow 視窗控制項。", "LiuFlow：啟動失敗");
            DestroyWindow(main_window);
            return;
        }

        let runtime = Runtime {
            engine: Engine::new(dictionary),
            game_mode: false,
            game_mode_commands: GameModeCommandRecognizer::default(),
            main_window,
            status_label,
            toggle_button,
            mode_button,
            mixed_input_button,
            mode_switch_button,
            candidate_window,
            candidate_label,
            hook: 0,
            target: None,
            focus_passthrough: hook::FocusPassThroughGuard::default(),
            pending_commits: PendingCommitQueue::default(),
            pending_commit_warning: None,
            swallowed_keys: [false; 256],
            command_key_repeat: CommandKeyRepeatState::default(),
            candidate_width: candidate::DEFAULT_POPUP_WIDTH,
            candidate_default_font: candidate::initial_font(candidate_label),
            candidate_zoom_steps: candidate::DEFAULT_ZOOM_STEPS,
            candidate_zoom_font: 0,
            modifier_keys_down: [false; 256],
            shift_taps: ShiftTapTracker::default(),
            ctrl_space_keys: CtrlSpaceKeyTracker::default(),
            mode_switch: ModeSwitchShortcut::default(),
            status: format!(
                "已載入字庫：{} 筆字碼。按「啟用」開始。",
                dictionary_path.display()
            ),
            tray: tray::TrayIcon::new(main_window),
            tray_status: None,
        };
        RUNTIME.with(|state| *state.borrow_mut() = Some(runtime));
        add_tray_icon();
        refresh_window();
        ShowWindow(main_window, SW_SHOWNORMAL);
        UpdateWindow(main_window);

        let mut message = zeroed();
        loop {
            let result = GetMessageW(&mut message, 0, 0, 0);
            if result <= 0 {
                break;
            }
            DispatchMessageW(&message);
        }
    }
}

pub(super) fn refresh_window() {
    RUNTIME.with(|state| {
        let mut binding = state.borrow_mut();
        let Some(runtime) = binding.as_mut() else {
            return;
        };
        let tooltip = tray::tooltip(
            runtime.engine.enabled(),
            runtime.engine.mode(),
            runtime.engine.mixed_input(),
        );
        match runtime.tray.update_tooltip(&tooltip) {
            Ok(true) => runtime.tray_status = None,
            Ok(false) => {}
            Err(error) => {
                runtime.tray_status =
                    Some(format!("系統匣圖示更新失敗（Windows 錯誤碼 {error}）。"));
            }
        }
        let mode = match runtime.engine.mode() {
            Mode::Chinese => "中文",
            Mode::English => "英文",
        };
        let mixed_input = if runtime.engine.mixed_input() {
            "開啟"
        } else {
            "關閉"
        };
        let input_state = format!(
            "模式：{mode}；混合輸入：{mixed_input}；切換鍵：{}",
            runtime.mode_switch.label()
        );
        let status = format_window_status(
            &runtime.status,
            &input_state,
            runtime.engine.enabled(),
            runtime.tray_status.as_deref(),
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
        unsafe {
            SetWindowTextW(runtime.status_label, status.as_ptr());
            SetWindowTextW(runtime.toggle_button, toggle.as_ptr());
            SetWindowTextW(runtime.mode_button, mode_button.as_ptr());
            SetWindowTextW(runtime.mixed_input_button, mixed_input_button.as_ptr());
            SetWindowTextW(runtime.mode_switch_button, mode_switch_button.as_ptr());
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

fn add_tray_icon() {
    update_tray_icon(false);
}

fn readd_tray_icon() {
    update_tray_icon(true);
}

fn update_tray_icon(readding: bool) {
    RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let Some(runtime) = state.as_mut() else {
            return;
        };
        let tooltip = tray::tooltip(
            runtime.engine.enabled(),
            runtime.engine.mode(),
            runtime.engine.mixed_input(),
        );
        let result = if readding {
            runtime.tray.readd(&tooltip)
        } else {
            runtime.tray.add(&tooltip)
        };
        runtime.tray_status = result.err().map(|error| {
            let action = if readding { "重新加入" } else { "新增" };
            format!("系統匣圖示{action}失敗（Windows 錯誤碼 {error}）。")
        });
    });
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
        readd_tray_icon();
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
                    ID_EXIT => unsafe {
                        DestroyWindow(window);
                    },
                    _ => {}
                }
            }
            0
        }
        WM_TRAY_CALLBACK => {
            if tray::is_context_menu_notification(lparam) {
                if let Some((enabled, mode, mixed_input, game_mode)) = tray_menu_state() {
                    if let Some(command) =
                        tray::show_context_menu(window, enabled, mode, mixed_input, game_mode)
                    {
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
        WM_SUBMIT => {
            submit_pending();
            0
        }
        WM_RUN_COMMAND => {
            if let Some(command) = command_from_message_id(wparam) {
                execute_command(command);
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
        WM_SET_GAME_MODE => {
            RUNTIME.with(|state| {
                if let Some(runtime) = state.borrow_mut().as_mut() {
                    set_game_mode(runtime, wparam != 0);
                }
            });
            refresh_window();
            0
        }
        WM_CLOSE => {
            unsafe { DestroyWindow(window) };
            0
        }
        WM_DESTROY => {
            RUNTIME.with(|state| {
                if let Some(mut runtime) = state.borrow_mut().take() {
                    clear_pending_commits(&mut runtime);
                    runtime.tray.remove();
                    hook::uninstall(runtime.hook);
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

fn execute_command(command: Command) {
    let mut show_about = false;
    RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let Some(runtime) = state.as_mut() else {
            return;
        };
        runtime.target = None;
        match command {
            Command::About => {
                runtime.status = "LiuFlow 0.1.0".to_owned();
                show_about = true;
            }
            Command::ShortWindow | Command::LongWindow => {
                if let Some(width) = candidate::candidate_width_for_command(command) {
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
                    runtime.status = format!(
                        "候選視窗縮放已設為 {}%。",
                        runtime.candidate_zoom_steps * 10
                    );
                } else {
                    runtime.status = "候選視窗字型建立失敗，縮放維持原設定。".to_owned();
                }
            }
        }
    });
    refresh_window();
    if show_about {
        unsafe {
            show_message("LiuFlow 0.1.0\nWindows 中文輸入輔助工具。", "關於 LiuFlow");
        }
    }
}

fn tray_menu_state() -> Option<(bool, Mode, bool, bool)> {
    RUNTIME.with(|state| {
        state.borrow().as_ref().map(|runtime| {
            (
                runtime.engine.enabled(),
                runtime.engine.mode(),
                runtime.engine.mixed_input(),
                runtime.game_mode,
            )
        })
    })
}

fn dispatch_tray_command(command: TrayCommand, window: HWND) {
    match command {
        TrayCommand::ShowMainWindow => unsafe {
            ShowWindow(window, SW_SHOWNORMAL);
            SetForegroundWindow(window);
        },
        TrayCommand::ToggleEnabled => toggle_enabled(),
        TrayCommand::ToggleGameMode => toggle_game_mode(),
        TrayCommand::SelectChinese => select_input_mode(Mode::Chinese),
        TrayCommand::SelectEnglish => select_input_mode(Mode::English),
        TrayCommand::ToggleMixedInput => toggle_mixed_input(),
        TrayCommand::Exit => unsafe {
            DestroyWindow(window);
        },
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

        let result = super::send_text::send_text(pending.target, &pending.text);
        final_status = Some(match result {
            Ok(()) => "文字已送出。".to_owned(),
            Err(super::send_text::SendError::Partial(count, expected)) => {
                format!("送字結果不完整（{count}/{expected} 個輸入事件）；未自動重送。")
            }
            Err(super::send_text::SendError::StaleTarget) => {
                "送字前焦點已變更，已取消且未重送。".to_owned()
            }
        });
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
            reset_game_mode(runtime);
            runtime.engine.set_enabled(false);
            runtime.target = None;
            runtime.focus_passthrough.reset();
            hook::set_uia_ready(false);
            clear_pending_commits(runtime);
            runtime.status = "已停用。".to_owned();
            hook::uninstall(runtime.hook);
            runtime.hook = 0;
        } else {
            let uia_ready = browser_focus::warm_up();
            hook::set_uia_ready(uia_ready);
            match hook::install() {
                Ok(hook) => {
                    runtime.hook = hook;
                    runtime.modifier_keys_down = current_modifier_keys();
                    runtime.engine.set_enabled(true);
                    runtime.target = None;
                    runtime.focus_passthrough.reset();
                    runtime.status = if uia_ready {
                        "已啟用。請在可編輯文字欄位輸入英文字碼。".to_owned()
                    } else {
                        "已啟用；瀏覽器欄位探測不可用，一般文字欄仍可輸入。".to_owned()
                    };
                }
                Err(error) => {
                    hook::set_uia_ready(false);
                    runtime.status = format!("安裝鍵盤 hook 失敗，Windows 錯誤碼 {error}。");
                }
            }
        }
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

        let mixed_input = !runtime.engine.mixed_input();
        runtime.engine.set_mixed_input(mixed_input);
        runtime.target = None;
        clear_pending_commits(runtime);
        runtime.status = if mixed_input {
            "混合輸入已開啟。".to_owned()
        } else {
            "混合輸入已關閉。".to_owned()
        };
    });
    refresh_window();
}

fn toggle_mode_switch_shortcut() {
    RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let Some(runtime) = state.as_mut() else {
            return;
        };

        runtime.shift_taps.invalidate_pending();
        clear_shortcut_change_state(
            &mut runtime.engine,
            &mut runtime.target,
            &mut runtime.pending_commits,
            &mut runtime.pending_commit_warning,
        );
        runtime.mode_switch = runtime.mode_switch.toggle();
        runtime.status = match runtime.mode_switch {
            ModeSwitchShortcut::ShiftTap => {
                "模式切換鍵已設為 Shift；組字與待送文字已清除。".to_owned()
            }
            ModeSwitchShortcut::CtrlSpace => {
                "模式切換鍵已設為 Ctrl+Space；組字與待送文字已清除。".to_owned()
            }
        };
    });
    refresh_window();
}

fn is_button_click(wparam: WPARAM, lparam: LPARAM, button: HWND) -> bool {
    let notification = (wparam >> 16) & 0xffff;
    button != 0 && lparam != 0 && lparam as HWND == button && notification == BN_CLICKED
}

#[cfg(test)]
mod tests {
    use super::*;
    use liuflow::core::{
        dictionary::Dictionary,
        engine::{Action, Key},
    };

    fn test_runtime() -> Runtime {
        let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"a":["啊"]}}"#)
            .expect("test dictionary should be valid");
        Runtime {
            engine: Engine::new(dictionary),
            game_mode: false,
            game_mode_commands: GameModeCommandRecognizer::default(),
            main_window: 0,
            status_label: 0,
            toggle_button: 0,
            mode_button: 0,
            mixed_input_button: 0,
            mode_switch_button: 0,
            candidate_window: 0,
            candidate_label: 0,
            hook: 0,
            target: None,
            focus_passthrough: hook::FocusPassThroughGuard::default(),
            pending_commits: PendingCommitQueue::default(),
            pending_commit_warning: None,
            swallowed_keys: [false; 256],
            command_key_repeat: CommandKeyRepeatState::default(),
            candidate_width: candidate::DEFAULT_POPUP_WIDTH,
            candidate_default_font: 0,
            candidate_zoom_steps: candidate::DEFAULT_ZOOM_STEPS,
            candidate_zoom_font: 0,
            modifier_keys_down: [false; 256],
            shift_taps: ShiftTapTracker::default(),
            ctrl_space_keys: CtrlSpaceKeyTracker::default(),
            mode_switch: ModeSwitchShortcut::default(),
            status: String::new(),
            tray: tray::TrayIcon::new(0),
            tray_status: None,
        }
    }

    #[test]
    fn mode_switch_shortcut_defaults_to_shift_and_can_be_changed_to_ctrl_space() {
        let shortcut = ModeSwitchShortcut::default();

        assert_eq!(shortcut, ModeSwitchShortcut::ShiftTap);
        assert!(shortcut.shift_enabled());
        assert_eq!(shortcut.toggle_button_label(), "改用 Ctrl+Space");
        assert_eq!(shortcut.toggle(), ModeSwitchShortcut::CtrlSpace);
        assert!(!shortcut.toggle().shift_enabled());
        assert_eq!(shortcut.toggle().toggle_button_label(), "改用短按 Shift");
        assert_eq!(shortcut.toggle().toggle(), ModeSwitchShortcut::ShiftTap);
    }

    #[test]
    fn changing_shortcut_clears_composition_target_and_queued_commits() {
        let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"a":["啊"]}}"#)
            .expect("test dictionary should be valid");
        let mut engine = Engine::new(dictionary);
        engine.set_enabled(true);
        assert_eq!(engine.process(Key::Character('a')), Action::Updated);
        let focus = FocusTarget {
            foreground: 1,
            focus: 2,
            process_id: 3,
            uia_token: None,
        };
        let mut target = Some(focus);
        let mut pending_commits = PendingCommitQueue::default();
        pending_commits
            .enqueue(
                PendingCommit {
                    target: focus,
                    text: "a".to_owned(),
                },
                || Ok(()),
            )
            .expect("test commit should be queued");
        let mut pending_commit_warning = Some("old warning".to_owned());

        clear_shortcut_change_state(
            &mut engine,
            &mut target,
            &mut pending_commits,
            &mut pending_commit_warning,
        );

        assert!(engine.enabled());
        assert_eq!(engine.mode(), Mode::Chinese);
        assert_eq!(engine.code(), None);
        assert_eq!(target, None);
        assert_eq!(pending_commits.pop_front(), None);
        assert_eq!(pending_commit_warning, None);
    }

    #[test]
    fn window_title_is_liu_flow_wu_xia_mi_input_method() {
        let title = String::from_utf16(&WINDOW_TITLE[..WINDOW_TITLE.len() - 1])
            .expect("window title should be valid UTF-16");

        assert_eq!(title, "LiuFlow - 嘸蝦米輸入法");
    }

    #[test]
    fn app_command_message_ids_round_trip_without_accepting_unknown_ids() {
        for (command, id) in [
            (Command::About, 1),
            (Command::ShortWindow, 2),
            (Command::LongWindow, 3),
            (Command::IncreaseZoom, 4),
            (Command::DecreaseZoom, 5),
        ] {
            assert_eq!(command_message_id(command), id);
            assert_eq!(command_from_message_id(id), Some(command));
        }
        for unknown_id in [0, 6, 7, 8] {
            assert_eq!(command_from_message_id(unknown_id), None);
        }
    }

    #[test]
    fn game_mode_transition_clears_input_state_and_unlocks_in_english() {
        let mut runtime = test_runtime();
        runtime.engine.set_enabled(true);
        assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
        let focus = FocusTarget::win32(1, 2, 3);
        runtime.target = Some(focus);
        runtime
            .focus_passthrough
            .block_after_passthrough(hook::FocusObservation::Editable(focus));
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
        assert!(
            !runtime
                .focus_passthrough
                .must_pass_through(hook::FocusObservation::Editable(focus))
        );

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
    fn button_command_requires_click_notification_and_matching_window() {
        let button = 123 as HWND;
        let click_command = ((BN_CLICKED as WPARAM) << 16) | ID_MODE as WPARAM;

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
        assert!(!is_button_click(ID_MODE as WPARAM, 0, button));
        assert!(!is_button_click(click_command, button as LPARAM, 0));
    }

    #[test]
    fn queue_rejection_warning_takes_precedence_over_last_send_result() {
        let warning = "送字佇列已滿；本次已取消且未重送。".to_owned();

        assert_eq!(
            commit_batch_status("文字已送出。".to_owned(), Some(warning.clone())),
            warning
        );
        assert_eq!(
            commit_batch_status("送字結果不完整。".to_owned(), None),
            "送字結果不完整。"
        );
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
}
