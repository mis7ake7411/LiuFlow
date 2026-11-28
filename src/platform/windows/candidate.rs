use std::mem::zeroed;

use windows_sys::Win32::{
    Foundation::{HINSTANCE, HWND, POINT},
    UI::WindowsAndMessaging::{
        CreateWindowExW, HWND_TOPMOST, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowPos, SetWindowTextW, ShowWindow, WS_BORDER,
        WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
    },
};

use liuflow::core::engine::Command;

use super::runtime::{Runtime, wide};

pub(super) const DEFAULT_POPUP_WIDTH: i32 = 380;
pub(super) const SHORT_POPUP_WIDTH: i32 = 320;
pub(super) const LONG_POPUP_WIDTH: i32 = 500;
const POPUP_HEIGHT: i32 = 250;

pub(super) fn candidate_width_for_command(command: Command) -> Option<i32> {
    match command {
        Command::About => None,
        Command::ShortWindow => Some(SHORT_POPUP_WIDTH),
        Command::LongWindow => Some(LONG_POPUP_WIDTH),
    }
}

fn format_candidate_row(index: usize, candidate: &str, short_code: Option<&str>) -> String {
    match short_code {
        Some(short_code) => format!("{index}. {candidate}  簡:{short_code}"),
        None => format!("{index}. {candidate}"),
    }
}

pub(super) unsafe fn create(instance: HINSTANCE, owner: HWND) -> (HWND, HWND) {
    let class = wide("STATIC");
    let title = wide("");
    let window = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP | WS_BORDER,
            0,
            0,
            DEFAULT_POPUP_WIDTH,
            POPUP_HEIGHT,
            owner,
            0,
            instance,
            std::ptr::null(),
        )
    };
    if window == 0 {
        return (0, 0);
    }

    let label_class = wide("STATIC");
    let label_text = wide("");
    let label = unsafe {
        CreateWindowExW(
            0,
            label_class.as_ptr(),
            label_text.as_ptr(),
            WS_CHILD | WS_VISIBLE,
            10,
            10,
            DEFAULT_POPUP_WIDTH - 20,
            POPUP_HEIGHT - 20,
            window,
            0,
            instance,
            std::ptr::null(),
        )
    };
    (window, label)
}

pub(super) fn refresh(runtime: &Runtime) {
    if runtime.candidate_window == 0 || runtime.candidate_label == 0 {
        return;
    }
    let popup_width = runtime.candidate_width;
    unsafe {
        SetWindowPos(
            runtime.candidate_label,
            0,
            10,
            10,
            popup_width - 20,
            POPUP_HEIGHT - 20,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
    let Some(code) = runtime.engine.code() else {
        unsafe {
            SetWindowPos(
                runtime.candidate_window,
                HWND_TOPMOST,
                0,
                0,
                popup_width,
                POPUP_HEIGHT,
                SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
            );
            ShowWindow(runtime.candidate_window, SW_HIDE);
        }
        return;
    };

    let mut lines = vec![format!("字碼：{code}")];
    let (page, page_count) = runtime.engine.candidate_page_info();
    if page_count > 1 {
        lines.push(format!(
            "第 {} / {} 頁（Shift+Space 翻頁）",
            page + 1,
            page_count
        ));
    }
    if let Some(candidates) = runtime.engine.visible_candidates() {
        for (index, candidate) in candidates.iter().take(6).enumerate() {
            lines.push(format_candidate_row(
                index,
                candidate,
                runtime.engine.shortest_code_for(candidate),
            ));
        }
        if candidates.is_empty() {
            lines.push("無候選；Enter 提交原碼，Esc 取消。".to_owned());
        }
    } else {
        lines.push("無候選；Enter 提交原碼，Esc 取消。".to_owned());
    }

    let text = wide(&lines.join("\r\n"));
    let mut point: POINT = unsafe { zeroed() };
    unsafe {
        SetWindowTextW(runtime.candidate_label, text.as_ptr());
        if windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut point) != 0 {
            SetWindowPos(
                runtime.candidate_window,
                HWND_TOPMOST,
                point.x + 12,
                point.y + 18,
                popup_width,
                POPUP_HEIGHT,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        } else {
            SetWindowPos(
                runtime.candidate_window,
                HWND_TOPMOST,
                0,
                0,
                popup_width,
                POPUP_HEIGHT,
                SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
            );
            ShowWindow(runtime.candidate_window, SW_SHOWNOACTIVATE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_POPUP_WIDTH, LONG_POPUP_WIDTH, SHORT_POPUP_WIDTH, candidate_width_for_command,
        format_candidate_row,
    };
    use liuflow::core::engine::Command;

    #[test]
    fn popup_width_tracks_short_and_long_window_commands() {
        assert_eq!(candidate_width_for_command(Command::About), None);
        assert_eq!(
            candidate_width_for_command(Command::ShortWindow),
            Some(SHORT_POPUP_WIDTH)
        );
        assert_eq!(
            candidate_width_for_command(Command::LongWindow),
            Some(LONG_POPUP_WIDTH)
        );
        assert_eq!(DEFAULT_POPUP_WIDTH, 380);
        assert_eq!(SHORT_POPUP_WIDTH, 320);
        assert_eq!(LONG_POPUP_WIDTH, 500);
    }

    #[test]
    fn candidate_row_keeps_index_and_unicode_text_with_short_code() {
        assert_eq!(
            format_candidate_row(5, "女", Some("abcd")),
            "5. 女  簡:abcd"
        );
    }

    #[test]
    fn candidate_row_keeps_index_and_unicode_text_without_short_code() {
        assert_eq!(format_candidate_row(2, "中文候選", None), "2. 中文候選");
    }
}
