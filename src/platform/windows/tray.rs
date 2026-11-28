use std::{mem::zeroed, ptr::null, sync::OnceLock};

use windows_sys::Win32::{
    Foundation::{GetLastError, HWND, POINT},
    UI::{
        Shell::{
            NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
            NIM_SETVERSION, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
        },
        WindowsAndMessaging::{
            AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, IDI_APPLICATION, LoadIconW,
            MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, PostMessageW, SetForegroundWindow,
            TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_CONTEXTMENU, WM_NULL, WM_RBUTTONUP,
        },
    },
};

use liuflow::core::engine::Mode;

use super::runtime::WM_TRAY_CALLBACK;

const ICON_ID: u32 = 1;
const ID_SHOW_MAIN_WINDOW: u32 = 4001;
const ID_TOGGLE_ENABLED: u32 = 4002;
const ID_SELECT_CHINESE: u32 = 4003;
const ID_SELECT_ENGLISH: u32 = 4004;
const ID_TOGGLE_MIXED_INPUT: u32 = 4005;
const ID_EXIT: u32 = 4006;
const ID_TOGGLE_GAME_MODE: u32 = 4007;
const TASKBAR_CREATED: &[u16] = &[
    84, 97, 115, 107, 98, 97, 114, 67, 114, 101, 97, 116, 101, 100, 0,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum TrayCommand {
    ShowMainWindow,
    ToggleEnabled,
    ToggleGameMode,
    SelectChinese,
    SelectEnglish,
    ToggleMixedInput,
    Exit,
}

pub(super) struct TrayIcon {
    window: HWND,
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

impl TrayIcon {
    pub(super) fn new(window: HWND) -> Self {
        Self {
            window,
            added: false,
        }
    }

    pub(super) fn add(&mut self, tooltip: &str) -> Result<(), u32> {
        let mut data = unsafe { zeroed::<NOTIFYICONDATAW>() };
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = self.window;
        data.uID = ICON_ID;
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_SHOWTIP | NIF_TIP;
        data.uCallbackMessage = WM_TRAY_CALLBACK;
        data.hIcon = unsafe { LoadIconW(0, IDI_APPLICATION) };
        if data.hIcon == 0 {
            return Err(unsafe { GetLastError() });
        }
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

pub(super) fn tooltip(enabled: bool, mode: Mode, mixed_input: bool) -> String {
    let enabled = if enabled { "已啟用" } else { "已停用" };
    let mode = match mode {
        Mode::Chinese => "中文模式",
        Mode::English => "英文模式",
    };
    let mixed_input = if mixed_input { "開啟" } else { "關閉" };
    format!("LiuFlow｜{enabled}｜{mode}｜混合輸入：{mixed_input}")
}

pub(super) fn is_context_menu_notification(lparam: isize) -> bool {
    let callback = lparam as u32;
    let icon_id = callback >> 16;
    let event = callback & 0xffff;
    icon_id == ICON_ID && (event == WM_CONTEXTMENU || event == WM_RBUTTONUP)
}

pub(super) fn show_context_menu(
    window: HWND,
    enabled: bool,
    mode: Mode,
    mixed_input: bool,
    game_mode: bool,
) -> Option<TrayCommand> {
    let menu = unsafe { CreatePopupMenu() };
    if menu == 0 {
        return None;
    }

    for entry in menu_entries(enabled, mode, mixed_input, game_mode) {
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
        if added == 0 {
            unsafe { DestroyMenu(menu) };
            return None;
        }
    }

    let mut cursor = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut cursor) } == 0 {
        unsafe { DestroyMenu(menu) };
        return None;
    }

    unsafe { SetForegroundWindow(window) };
    let selected = unsafe {
        TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            cursor.x,
            cursor.y,
            0,
            window,
            null(),
        )
    };
    unsafe {
        DestroyMenu(menu);
        PostMessageW(window, WM_NULL, 0, 0);
    }
    command_from_menu_id(selected as u32)
}

fn menu_entries(enabled: bool, mode: Mode, mixed_input: bool, game_mode: bool) -> [MenuEntry; 9] {
    let toggle_label = if enabled {
        "停用 LiuFlow"
    } else {
        "啟用 LiuFlow"
    };
    let mixed_input_label = if mixed_input {
        "混合輸入：關閉"
    } else {
        "混合輸入：開啟"
    };
    let [chinese_mode, english_mode] = mode_menu_entries(mode);
    let game_mode_item = if enabled {
        MenuEntry::item("遊戲模式", ID_TOGGLE_GAME_MODE, game_mode)
    } else {
        MenuEntry::disabled_item("遊戲模式", ID_TOGGLE_GAME_MODE, game_mode)
    };
    [
        MenuEntry::item("顯示主視窗", ID_SHOW_MAIN_WINDOW, false),
        MenuEntry::separator(),
        MenuEntry::item(toggle_label, ID_TOGGLE_ENABLED, false),
        game_mode_item,
        chinese_mode,
        english_mode,
        MenuEntry::item(mixed_input_label, ID_TOGGLE_MIXED_INPUT, false),
        MenuEntry::separator(),
        MenuEntry::item("退出", ID_EXIT, false),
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
        ID_TOGGLE_MIXED_INPUT => Some(TrayCommand::ToggleMixedInput),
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
mod tests {
    use super::*;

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
            command_from_menu_id(ID_TOGGLE_MIXED_INPUT),
            Some(TrayCommand::ToggleMixedInput)
        );
        assert_eq!(command_from_menu_id(ID_EXIT), Some(TrayCommand::Exit));
        assert_eq!(command_from_menu_id(0), None);
        for button_id in 1001..=1005 {
            assert_eq!(command_from_menu_id(button_id), None);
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
            let entries = menu_entries(enabled, Mode::English, false, game_mode);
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
    fn tooltip_includes_enabled_mode_and_mixed_input_state() {
        assert_eq!(
            tooltip(true, Mode::Chinese, false),
            "LiuFlow｜已啟用｜中文模式｜混合輸入：關閉"
        );
        assert_eq!(
            tooltip(false, Mode::English, true),
            "LiuFlow｜已停用｜英文模式｜混合輸入：開啟"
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
}
