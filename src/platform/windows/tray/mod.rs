use std::{mem::zeroed, ptr::null, sync::OnceLock};

use windows_sys::Win32::{
    Foundation::{GetLastError, HINSTANCE, HWND, POINT},
    UI::{
        Shell::{
            NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
            NIM_SETVERSION, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
        },
        WindowsAndMessaging::{
            AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, HMENU, MF_CHECKED, MF_GRAYED,
            MF_POPUP, MF_SEPARATOR, MF_STRING, PostMessageW, SetForegroundWindow, TPM_RETURNCMD,
            TPM_RIGHTBUTTON, TrackPopupMenu, WM_CONTEXTMENU, WM_NULL, WM_RBUTTONUP,
        },
    },
};

use liuflow::core::engine::{Mode, OutputScript};
use liuflow::core::width::CharacterWidth;

use super::icon;
use super::runtime::WM_TRAY_CALLBACK;

const ICON_ID: u32 = 1;
const ID_SHOW_MAIN_WINDOW: u32 = 4001;
const ID_TOGGLE_ENABLED: u32 = 4002;
const ID_SELECT_CHINESE: u32 = 4003;
const ID_SELECT_ENGLISH: u32 = 4004;
const ID_TOGGLE_MIXED_INPUT: u32 = 4005;
const ID_EXIT: u32 = 4006;
const ID_TOGGLE_GAME_MODE: u32 = 4007;
const ID_SELECT_SIMPLIFIED_OUTPUT: u32 = 4008;
const ID_SELECT_TRADITIONAL_OUTPUT: u32 = 4009;
const ID_OPEN_CUSTOM_DICTIONARY: u32 = 4010;
const ID_TOGGLE_STARTUP_MODE: u32 = 4011;
const ID_TOGGLE_SHORT_CODE: u32 = 4012;
const ID_TOGGLE_PRONUNCIATION: u32 = 4013;
const ID_TOGGLE_CHARACTER_WIDTH: u32 = 4014;
const ID_TOGGLE_WIDTH_SHORTCUT: u32 = 4015;
const ID_TOGGLE_TYPING_SOUND: u32 = 4016;
const ID_TOGGLE_COMPATIBILITY_INPUT: u32 = 4017;
const ID_SHOW_ABOUT: u32 = 4018;
const ID_TOGGLE_DIAGNOSTICS: u32 = 4019;
const ID_SET_CANDIDATE_OPACITY_BASE: u32 = 4100;
const ID_SET_CANDIDATE_OPACITY_LAST: u32 = 4110;
const ID_SET_TYPING_SOUND_VOLUME_BASE: u32 = 4200;
const ID_SET_TYPING_SOUND_VOLUME_LAST: u32 = 4210;
const TASKBAR_CREATED: &[u16] = &[
    84, 97, 115, 107, 98, 97, 114, 67, 114, 101, 97, 116, 101, 100, 0,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum TrayCommand {
    ToggleDiagnostics,
    ShowMainWindow,
    ToggleEnabled,
    ToggleGameMode,
    SelectChinese,
    SelectEnglish,
    SelectSimplifiedOutput,
    SelectTraditionalOutput,
    ToggleMixedInput,
    ToggleStartupMode,
    ToggleShortCode,
    TogglePronunciation,
    ToggleCharacterWidth,
    ToggleWidthShortcut,
    ToggleCompatibilityInput,
    SetCandidateOpacity(i32),
    ToggleTypingSound,
    SetTypingSoundVolume(i32),
    OpenCustomDictionary,
    About,
    Exit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RecordingState {
    Off,
    Recording,
    Interrupted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct MenuState {
    pub(super) recording: RecordingState,
    pub(super) enabled: bool,
    pub(super) mode: Mode,
    pub(super) mixed_input: bool,
    pub(super) compatibility_input: bool,
    pub(super) game_mode: bool,
    pub(super) output_script: OutputScript,
    pub(super) startup_mode: Mode,
    pub(super) display_options: super::candidate::DisplayOptions,
    pub(super) character_width: CharacterWidth,
    pub(super) allow_width_switch: bool,
    pub(super) candidate_opacity_percent: i32,
    pub(super) typing_sound_enabled: bool,
    pub(super) typing_sound_volume_percent: i32,
}

pub(super) struct TrayIcon {
    window: HWND,
    instance: HINSTANCE,
    added: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct MenuEntry {
    label: &'static str,
    id: u32,
    separator: bool,
    checked: bool,
    enabled: bool,
    submenu: Option<SubmenuKind>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SubmenuKind {
    CandidateOpacity,
    TypingSound,
}

impl MenuEntry {
    fn item(label: &'static str, id: u32, checked: bool) -> Self {
        Self {
            label,
            id,
            separator: false,
            checked,
            enabled: true,
            submenu: None,
        }
    }

    fn disabled_item(label: &'static str, id: u32, checked: bool) -> Self {
        Self {
            label,
            id,
            separator: false,
            checked,
            enabled: false,
            submenu: None,
        }
    }

    fn separator() -> Self {
        Self {
            label: "",
            id: 0,
            separator: true,
            checked: false,
            enabled: true,
            submenu: None,
        }
    }

    fn submenu(label: &'static str, submenu: SubmenuKind) -> Self {
        Self {
            label,
            id: 0,
            separator: false,
            checked: false,
            enabled: true,
            submenu: Some(submenu),
        }
    }
}

struct OwnedMenu(HMENU);

impl OwnedMenu {
    fn popup() -> Option<Self> {
        let menu = unsafe { CreatePopupMenu() };
        (menu != 0).then_some(Self(menu))
    }

    fn handle(&self) -> HMENU {
        self.0
    }

    fn release(self) {
        std::mem::forget(self);
    }
}

impl Drop for OwnedMenu {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { DestroyMenu(self.0) };
        }
    }
}

impl TrayIcon {
    pub(super) fn new(window: HWND, instance: HINSTANCE) -> Self {
        Self {
            window,
            instance,
            added: false,
        }
    }

    pub(super) fn add(&mut self, tooltip: &str) -> Result<(), u32> {
        let icon = icon::load(self.instance, icon::IconSize::Small)?;
        let mut data = unsafe { zeroed::<NOTIFYICONDATAW>() };
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = self.window;
        data.uID = ICON_ID;
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_SHOWTIP | NIF_TIP;
        data.uCallbackMessage = WM_TRAY_CALLBACK;
        data.hIcon = icon.handle();
        write_tooltip(&mut data.szTip, tooltip);

        if unsafe { Shell_NotifyIconW(NIM_ADD, &data) } == 0 {
            return Err(unsafe { GetLastError() });
        }

        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        if unsafe { Shell_NotifyIconW(NIM_SETVERSION, &data) } == 0 {
            let error = unsafe { GetLastError() };
            unsafe { Shell_NotifyIconW(NIM_DELETE, &data) };
            return Err(error);
        }

        self.added = true;
        Ok(())
    }

    pub(super) fn readd(&mut self, tooltip: &str) -> Result<(), u32> {
        self.added = false;
        self.add(tooltip)
    }

    pub(super) fn update_tooltip(&self, tooltip: &str) -> Result<bool, u32> {
        if !self.added {
            return Ok(false);
        }

        let mut data = unsafe { zeroed::<NOTIFYICONDATAW>() };
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = self.window;
        data.uID = ICON_ID;
        data.uFlags = NIF_SHOWTIP | NIF_TIP;
        write_tooltip(&mut data.szTip, tooltip);

        if unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) } == 0 {
            Err(unsafe { GetLastError() })
        } else {
            Ok(true)
        }
    }

    pub(super) fn remove(&mut self) {
        let mut data = unsafe { zeroed::<NOTIFYICONDATAW>() };
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = self.window;
        data.uID = ICON_ID;
        unsafe { Shell_NotifyIconW(NIM_DELETE, &data) };
        self.added = false;
    }
}

pub(super) fn taskbar_created_message() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(
            TASKBAR_CREATED.as_ptr(),
        )
    })
}

pub(super) fn tooltip(
    enabled: bool,
    mode: Mode,
    character_width: CharacterWidth,
    mixed_input: bool,
    output_script: OutputScript,
    compatibility_status: &str,
) -> String {
    let enabled = if enabled { "已啟用" } else { "已停用" };
    let mode = match mode {
        Mode::Chinese => "中文模式",
        Mode::English => "英文模式",
    };
    let character_width = match character_width {
        CharacterWidth::Half => "半形",
        CharacterWidth::Full => "全形",
    };
    let mixed_input = if mixed_input { "開啟" } else { "關閉" };
    let output_script = match output_script {
        OutputScript::Traditional => "繁體輸出",
        OutputScript::Simplified => "簡體輸出",
    };
    format!(
        "LiuFlow｜{enabled}｜{mode}｜{character_width}｜混合輸入：{mixed_input}｜{output_script}｜相容輸入：{compatibility_status}"
    )
}

pub(super) fn is_context_menu_notification(lparam: isize) -> bool {
    let callback = lparam as u32;
    let icon_id = callback >> 16;
    let event = callback & 0xffff;
    icon_id == ICON_ID && (event == WM_CONTEXTMENU || event == WM_RBUTTONUP)
}

pub(super) fn show_context_menu(window: HWND, state: MenuState) -> Option<TrayCommand> {
    let menu = build_context_menu(state)?;

    let mut cursor = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut cursor) } == 0 {
        return None;
    }

    unsafe { SetForegroundWindow(window) };
    let selected = unsafe {
        TrackPopupMenu(
            menu.handle(),
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            cursor.x,
            cursor.y,
            0,
            window,
            null(),
        )
    };
    unsafe { PostMessageW(window, WM_NULL, 0, 0) };
    command_from_menu_id(selected as u32)
}

fn build_context_menu(state: MenuState) -> Option<OwnedMenu> {
    let menu = OwnedMenu::popup()?;
    for entry in menu_entries(state) {
        let added = match entry.submenu {
            Some(SubmenuKind::CandidateOpacity) => append_candidate_opacity_submenu(
                menu.handle(),
                entry.label,
                state.candidate_opacity_percent,
            ),
            Some(SubmenuKind::TypingSound) => {
                append_typing_sound_submenu(menu.handle(), entry.label, state)
            }
            None => append_menu_entry(menu.handle(), entry),
        };
        if !added {
            return None;
        }
    }
    Some(menu)
}

fn append_candidate_opacity_submenu(parent: HMENU, label: &'static str, percent: i32) -> bool {
    let Some(submenu) = build_candidate_opacity_menu(percent) else {
        return false;
    };
    attach_submenu(parent, label, submenu)
}

fn build_candidate_opacity_menu(percent: i32) -> Option<OwnedMenu> {
    let menu = OwnedMenu::popup()?;
    for entry in opacity_menu_entries(percent) {
        if !append_menu_entry(menu.handle(), entry) {
            return None;
        }
    }
    Some(menu)
}

fn append_typing_sound_submenu(parent: HMENU, label: &'static str, state: MenuState) -> bool {
    let Some(submenu) = build_typing_sound_menu(state) else {
        return false;
    };
    attach_submenu(parent, label, submenu)
}

fn build_typing_sound_menu(state: MenuState) -> Option<OwnedMenu> {
    let menu = OwnedMenu::popup()?;
    for entry in typing_sound_menu_entries(state) {
        if !append_menu_entry(menu.handle(), entry) {
            return None;
        }
    }
    Some(menu)
}

fn attach_submenu(parent: HMENU, label: &'static str, submenu: OwnedMenu) -> bool {
    let label: Vec<u16> = label.encode_utf16().chain(std::iter::once(0)).collect();
    if unsafe {
        AppendMenuW(
            parent,
            MF_STRING | MF_POPUP,
            submenu.handle() as usize,
            label.as_ptr(),
        )
    } == 0
    {
        return false;
    }
    submenu.release();
    true
}

fn append_menu_entry(menu: HMENU, entry: MenuEntry) -> bool {
    let added = if entry.separator {
        unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, null()) }
    } else {
        let label: Vec<u16> = entry
            .label
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let flags = MF_STRING
            | if entry.checked { MF_CHECKED } else { 0 }
            | if entry.enabled { 0 } else { MF_GRAYED };
        unsafe { AppendMenuW(menu, flags, entry.id as usize, label.as_ptr()) }
    };
    added != 0
}

fn menu_entries(state: MenuState) -> [MenuEntry; 22] {
    let toggle_label = if state.enabled {
        "停用 LiuFlow"
    } else {
        "啟用 LiuFlow"
    };
    let mixed_input_label = if state.mixed_input {
        "混合輸入：開啟"
    } else {
        "混合輸入：關閉"
    };
    let [chinese_mode, english_mode] = mode_menu_entries(state.mode);
    let [traditional_output, simplified_output] = output_script_menu_entries(state.output_script);
    let game_mode_item = if state.enabled {
        MenuEntry::item("遊戲模式", ID_TOGGLE_GAME_MODE, state.game_mode)
    } else {
        MenuEntry::disabled_item("遊戲模式", ID_TOGGLE_GAME_MODE, state.game_mode)
    };
    [
        MenuEntry::item("顯示主視窗", ID_SHOW_MAIN_WINDOW, false),
        MenuEntry::separator(),
        MenuEntry::item(toggle_label, ID_TOGGLE_ENABLED, false),
        game_mode_item,
        chinese_mode,
        english_mode,
        MenuEntry::item(mixed_input_label, ID_TOGGLE_MIXED_INPUT, state.mixed_input),
        MenuEntry::item(
            "相容輸入",
            ID_TOGGLE_COMPATIBILITY_INPUT,
            state.compatibility_input,
        ),
        traditional_output,
        simplified_output,
        MenuEntry::item(
            "全形輸入",
            ID_TOGGLE_CHARACTER_WIDTH,
            state.character_width == CharacterWidth::Full,
        ),
        MenuEntry::item(
            "允許 Shift+Space 切換全半形",
            ID_TOGGLE_WIDTH_SHORTCUT,
            state.allow_width_switch,
        ),
        MenuEntry::submenu("候選窗不透明度", SubmenuKind::CandidateOpacity),
        MenuEntry::submenu("打字音", SubmenuKind::TypingSound),
        MenuEntry::item(
            "啟動時使用中文模式",
            ID_TOGGLE_STARTUP_MODE,
            state.startup_mode == Mode::Chinese,
        ),
        MenuEntry::item(
            "顯示短根",
            ID_TOGGLE_SHORT_CODE,
            state.display_options.show_short_code,
        ),
        MenuEntry::item(
            "顯示提示注音",
            ID_TOGGLE_PRONUNCIATION,
            state.display_options.show_pronunciation,
        ),
        MenuEntry::item("編輯自定詞庫", ID_OPEN_CUSTOM_DICTIONARY, false),
        MenuEntry::item(
            match state.recording {
                RecordingState::Off => "開始診斷記錄",
                RecordingState::Recording => "停止診斷記錄",
                RecordingState::Interrupted => "結束診斷記錄（記錄已中斷）",
            },
            ID_TOGGLE_DIAGNOSTICS,
            state.recording != RecordingState::Off,
        ),
        MenuEntry::item("關於 LiuFlow", ID_SHOW_ABOUT, false),
        MenuEntry::separator(),
        MenuEntry::item("退出", ID_EXIT, false),
    ]
}

fn typing_sound_menu_entries(state: MenuState) -> [MenuEntry; 13] {
    let mut entries = [MenuEntry::separator(); 13];
    entries[0] = MenuEntry::item(
        "啟用打字音",
        ID_TOGGLE_TYPING_SOUND,
        state.typing_sound_enabled,
    );
    entries[1] = MenuEntry::separator();
    const LABELS: [&str; 11] = [
        "0%（靜音）",
        "10%",
        "20%",
        "30%",
        "40%",
        "50%",
        "60%",
        "70%",
        "80%",
        "90%",
        "100%",
    ];
    for (index, slot) in entries[2..].iter_mut().enumerate() {
        let volume = index as i32 * 10;
        *slot = MenuEntry::item(
            LABELS[index],
            ID_SET_TYPING_SOUND_VOLUME_BASE + index as u32,
            volume == state.typing_sound_volume_percent,
        );
    }
    entries
}

fn opacity_menu_entries(percent: i32) -> [MenuEntry; 11] {
    const LABELS: [&str; 11] = [
        "0%（完全透明）",
        "10%",
        "20%",
        "30%",
        "40%",
        "50%",
        "60%",
        "70%",
        "80%",
        "90%",
        "100%（完全不透明）",
    ];
    std::array::from_fn(|index| {
        let value = index as i32 * 10;
        MenuEntry::item(
            LABELS[index],
            ID_SET_CANDIDATE_OPACITY_BASE + index as u32,
            value == percent,
        )
    })
}

fn output_script_menu_entries(output_script: OutputScript) -> [MenuEntry; 2] {
    [
        MenuEntry::item(
            "繁體輸出",
            ID_SELECT_TRADITIONAL_OUTPUT,
            output_script == OutputScript::Traditional,
        ),
        MenuEntry::item(
            "簡體輸出",
            ID_SELECT_SIMPLIFIED_OUTPUT,
            output_script == OutputScript::Simplified,
        ),
    ]
}

fn mode_menu_entries(mode: Mode) -> [MenuEntry; 2] {
    [
        MenuEntry::item("中文模式", ID_SELECT_CHINESE, mode == Mode::Chinese),
        MenuEntry::item("英文模式", ID_SELECT_ENGLISH, mode == Mode::English),
    ]
}

pub(super) fn command_from_menu_id(id: u32) -> Option<TrayCommand> {
    match id {
        ID_SHOW_MAIN_WINDOW => Some(TrayCommand::ShowMainWindow),
        ID_TOGGLE_ENABLED => Some(TrayCommand::ToggleEnabled),
        ID_TOGGLE_GAME_MODE => Some(TrayCommand::ToggleGameMode),
        ID_SELECT_CHINESE => Some(TrayCommand::SelectChinese),
        ID_SELECT_ENGLISH => Some(TrayCommand::SelectEnglish),
        ID_SELECT_SIMPLIFIED_OUTPUT => Some(TrayCommand::SelectSimplifiedOutput),
        ID_SELECT_TRADITIONAL_OUTPUT => Some(TrayCommand::SelectTraditionalOutput),
        ID_TOGGLE_MIXED_INPUT => Some(TrayCommand::ToggleMixedInput),
        ID_TOGGLE_STARTUP_MODE => Some(TrayCommand::ToggleStartupMode),
        ID_TOGGLE_SHORT_CODE => Some(TrayCommand::ToggleShortCode),
        ID_TOGGLE_PRONUNCIATION => Some(TrayCommand::TogglePronunciation),
        ID_TOGGLE_CHARACTER_WIDTH => Some(TrayCommand::ToggleCharacterWidth),
        ID_TOGGLE_WIDTH_SHORTCUT => Some(TrayCommand::ToggleWidthShortcut),
        ID_TOGGLE_COMPATIBILITY_INPUT => Some(TrayCommand::ToggleCompatibilityInput),
        ID_SET_CANDIDATE_OPACITY_BASE..=ID_SET_CANDIDATE_OPACITY_LAST => Some(
            TrayCommand::SetCandidateOpacity(((id - ID_SET_CANDIDATE_OPACITY_BASE) * 10) as i32),
        ),
        ID_TOGGLE_TYPING_SOUND => Some(TrayCommand::ToggleTypingSound),
        ID_SET_TYPING_SOUND_VOLUME_BASE..=ID_SET_TYPING_SOUND_VOLUME_LAST => Some(
            TrayCommand::SetTypingSoundVolume(((id - ID_SET_TYPING_SOUND_VOLUME_BASE) * 10) as i32),
        ),
        ID_OPEN_CUSTOM_DICTIONARY => Some(TrayCommand::OpenCustomDictionary),
        ID_SHOW_ABOUT => Some(TrayCommand::About),
        ID_TOGGLE_DIAGNOSTICS => Some(TrayCommand::ToggleDiagnostics),
        ID_EXIT => Some(TrayCommand::Exit),
        _ => None,
    }
}

fn write_tooltip(target: &mut [u16; 128], tooltip: &str) {
    let encoded = tooltip.encode_utf16();
    let capacity = target.len() - 1;
    for (slot, unit) in target.iter_mut().zip(encoded).take(capacity) {
        *slot = unit;
    }
}

#[cfg(test)]
mod tests;
