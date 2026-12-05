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
            MF_SEPARATOR, MF_STRING, PostMessageW, SetForegroundWindow, TPM_RETURNCMD,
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
const ID_TOGGLE_CHARACTER_WIDTH: u32 = 4014;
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
    pub(super) enabled: bool,
    pub(super) mode: Mode,
    pub(super) mixed_input: bool,
    pub(super) game_mode: bool,
    pub(super) character_width: CharacterWidth,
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
}

impl MenuEntry {
    fn item(label: &'static str, id: u32, checked: bool) -> Self {
        Self {
            label,
            id,
            separator: false,
            checked,
            enabled: true,
        }
    }

    fn disabled_item(label: &'static str, id: u32, checked: bool) -> Self {
        Self {
            label,
            id,
            separator: false,
            checked,
            enabled: false,
        }
    }

    fn separator() -> Self {
        Self {
            label: "",
            id: 0,
            separator: true,
            checked: false,
            enabled: true,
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
        if !append_menu_entry(menu.handle(), entry) {
            return None;
        }
    }
    Some(menu)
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

fn menu_entries(state: MenuState) -> [MenuEntry; 11] {
    let game_mode_item = if state.enabled {
        MenuEntry::item("遊戲模式", ID_TOGGLE_GAME_MODE, state.game_mode)
    } else {
        MenuEntry::disabled_item("遊戲模式", ID_TOGGLE_GAME_MODE, state.game_mode)
    };
    [
        MenuEntry::item(
            if state.enabled {
                "停用 LiuFlow"
            } else {
                "啟用 LiuFlow"
            },
            ID_TOGGLE_ENABLED,
            false,
        ),
        MenuEntry::separator(),
        MenuEntry::item("中文模式", ID_SELECT_CHINESE, state.mode == Mode::Chinese),
        MenuEntry::item("英文模式", ID_SELECT_ENGLISH, state.mode == Mode::English),
        MenuEntry::item("混合輸入", ID_TOGGLE_MIXED_INPUT, state.mixed_input),
        MenuEntry::item(
            "全形輸入",
            ID_TOGGLE_CHARACTER_WIDTH,
            state.character_width == CharacterWidth::Full,
        ),
        game_mode_item,
        MenuEntry::separator(),
        MenuEntry::item("LiuFlow 設定…", ID_SHOW_MAIN_WINDOW, false),
        MenuEntry::separator(),
        MenuEntry::item("退出", ID_EXIT, false),
    ]
}

pub(super) fn command_from_menu_id(id: u32) -> Option<TrayCommand> {
    match id {
        ID_SHOW_MAIN_WINDOW => Some(TrayCommand::ShowMainWindow),
        ID_TOGGLE_ENABLED => Some(TrayCommand::ToggleEnabled),
        ID_TOGGLE_GAME_MODE => Some(TrayCommand::ToggleGameMode),
        ID_SELECT_CHINESE => Some(TrayCommand::SelectChinese),
        ID_SELECT_ENGLISH => Some(TrayCommand::SelectEnglish),
        ID_TOGGLE_MIXED_INPUT => Some(TrayCommand::ToggleMixedInput),
        ID_TOGGLE_CHARACTER_WIDTH => Some(TrayCommand::ToggleCharacterWidth),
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
