use std::mem::{size_of, zeroed};

use windows_sys::Win32::{
    Foundation::{HINSTANCE, HWND, POINT},
    Graphics::Gdi::{
        CreateFontIndirectW, DeleteObject, GetObjectW, GetStockObject, HFONT, HGDIOBJ, LOGFONTW,
        SYSTEM_FONT,
    },
    UI::WindowsAndMessaging::{
        CreateWindowExW, HWND_TOPMOST, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOZORDER, SWP_SHOWWINDOW, SendMessageW, SetWindowPos, SetWindowTextW, ShowWindow,
        WM_GETFONT, WM_SETFONT, WS_BORDER, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
    },
};

use liuflow::core::engine::Command;

use super::runtime::{Runtime, wide};

pub(super) const DEFAULT_POPUP_WIDTH: i32 = 380;
pub(super) const SHORT_POPUP_WIDTH: i32 = 320;
pub(super) const LONG_POPUP_WIDTH: i32 = 500;
const POPUP_HEIGHT: i32 = 250;
const POPUP_INSET: i32 = 10;
pub(super) const DEFAULT_ZOOM_STEPS: i32 = 10;
pub(super) const MIN_ZOOM_STEPS: i32 = 3;
pub(super) const MAX_ZOOM_STEPS: i32 = 30;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PopupGeometry {
    popup_width: i32,
    popup_height: i32,
    inset: i32,
    cursor_offset_x: i32,
    cursor_offset_y: i32,
    label_width: i32,
    label_height: i32,
}

fn popup_geometry(base_width: i32, zoom_steps: i32) -> PopupGeometry {
    let zoom_steps = zoom_steps.clamp(MIN_ZOOM_STEPS, MAX_ZOOM_STEPS);
    let popup_width = scale_dimension(base_width, zoom_steps);
    let popup_height = scale_dimension(POPUP_HEIGHT, zoom_steps);
    let inset = scale_dimension(POPUP_INSET, zoom_steps).max(1);
    PopupGeometry {
        popup_width,
        popup_height,
        inset,
        cursor_offset_x: scale_dimension(12, zoom_steps),
        cursor_offset_y: scale_dimension(18, zoom_steps),
        label_width: popup_width - 2 * inset,
        label_height: popup_height - 2 * inset,
    }
}

fn scale_dimension(value: i32, zoom_steps: i32) -> i32 {
    let scaled = i64::from(value) * i64::from(zoom_steps);
    let rounded = if scaled >= 0 {
        (scaled + 5) / 10
    } else {
        (scaled - 5) / 10
    };
    rounded.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

fn scaled_font_dimensions(height: i32, width: i32, zoom_steps: i32) -> (i32, i32) {
    (
        scale_dimension(height, zoom_steps),
        scale_dimension(width, zoom_steps),
    )
}

pub(super) fn zoom_steps_after_command(current: i32, command: Command) -> Option<i32> {
    match command {
        Command::IncreaseZoom => Some(
            current
                .saturating_add(1)
                .clamp(MIN_ZOOM_STEPS, MAX_ZOOM_STEPS),
        ),
        Command::DecreaseZoom => Some(
            current
                .saturating_sub(1)
                .clamp(MIN_ZOOM_STEPS, MAX_ZOOM_STEPS),
        ),
        _ => None,
    }
}

pub(super) fn candidate_width_for_command(command: Command) -> Option<i32> {
    match command {
        Command::About | Command::IncreaseZoom | Command::DecreaseZoom => None,
        Command::ShortWindow => Some(SHORT_POPUP_WIDTH),
        Command::LongWindow => Some(LONG_POPUP_WIDTH),
    }
}

pub(super) fn initial_font(label: HWND) -> HFONT {
    unsafe { SendMessageW(label, WM_GETFONT, 0, 0) as HFONT }
}

pub(super) fn set_zoom(runtime: &mut Runtime, zoom_steps: i32) -> Result<(), ()> {
    let zoom_steps = zoom_steps.clamp(MIN_ZOOM_STEPS, MAX_ZOOM_STEPS);
    if zoom_steps == runtime.candidate_zoom_steps {
        return Ok(());
    }

    let font = if zoom_steps == DEFAULT_ZOOM_STEPS {
        runtime.candidate_default_font
    } else {
        create_zoom_font(runtime.candidate_default_font, zoom_steps)?
    };
    let geometry = popup_geometry(runtime.candidate_width, zoom_steps);
    resize(runtime, geometry);

    unsafe {
        SendMessageW(runtime.candidate_label, WM_SETFONT, font as _, 1);
    }
    let previous_font = runtime.candidate_zoom_font;
    runtime.candidate_zoom_steps = zoom_steps;
    runtime.candidate_zoom_font = if zoom_steps == DEFAULT_ZOOM_STEPS {
        0
    } else {
        font
    };
    if previous_font != 0 {
        unsafe { DeleteObject(previous_font as HGDIOBJ) };
    }
    Ok(())
}

fn create_zoom_font(default_font: HFONT, zoom_steps: i32) -> Result<HFONT, ()> {
    let source_font = if default_font == 0 {
        unsafe { GetStockObject(SYSTEM_FONT) as HFONT }
    } else {
        default_font
    };
    if source_font == 0 {
        return Err(());
    }

    let mut log_font: LOGFONTW = unsafe { zeroed() };
    let copied = unsafe {
        GetObjectW(
            source_font as HGDIOBJ,
            size_of::<LOGFONTW>() as i32,
            (&mut log_font as *mut LOGFONTW).cast(),
        )
    };
    if copied != size_of::<LOGFONTW>() as i32 {
        return Err(());
    }
    (log_font.lfHeight, log_font.lfWidth) =
        scaled_font_dimensions(log_font.lfHeight, log_font.lfWidth, zoom_steps);

    let font = unsafe { CreateFontIndirectW(&log_font) };
    if font == 0 { Err(()) } else { Ok(font) }
}

fn resize(runtime: &Runtime, geometry: PopupGeometry) {
    resize_label(runtime, geometry);
    unsafe {
        SetWindowPos(
            runtime.candidate_window,
            HWND_TOPMOST,
            0,
            0,
            geometry.popup_width,
            geometry.popup_height,
            SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}

fn resize_label(runtime: &Runtime, geometry: PopupGeometry) {
    unsafe {
        SetWindowPos(
            runtime.candidate_label,
            0,
            geometry.inset,
            geometry.inset,
            geometry.label_width,
            geometry.label_height,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}

pub(super) fn destroy_zoom_font(label: HWND, default_font: HFONT, font: HFONT) {
    if font != 0 {
        unsafe {
            if label != 0 {
                SendMessageW(label, WM_SETFONT, default_font as _, 0);
            }
            DeleteObject(font as HGDIOBJ);
        }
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
    let geometry = popup_geometry(runtime.candidate_width, runtime.candidate_zoom_steps);
    resize_label(runtime, geometry);
    let Some(code) = runtime.engine.code() else {
        unsafe {
            SetWindowPos(
                runtime.candidate_window,
                HWND_TOPMOST,
                0,
                0,
                geometry.popup_width,
                geometry.popup_height,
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
                point.x + geometry.cursor_offset_x,
                point.y + geometry.cursor_offset_y,
                geometry.popup_width,
                geometry.popup_height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        } else {
            SetWindowPos(
                runtime.candidate_window,
                HWND_TOPMOST,
                0,
                0,
                geometry.popup_width,
                geometry.popup_height,
                SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
            );
            ShowWindow(runtime.candidate_window, SW_SHOWNOACTIVATE);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::mem::{size_of, zeroed};

    use super::{
        DEFAULT_POPUP_WIDTH, DEFAULT_ZOOM_STEPS, DeleteObject, GetObjectW, GetStockObject, HFONT,
        HGDIOBJ, LOGFONTW, LONG_POPUP_WIDTH, MAX_ZOOM_STEPS, MIN_ZOOM_STEPS, SHORT_POPUP_WIDTH,
        SYSTEM_FONT, candidate_width_for_command, create_zoom_font, format_candidate_row,
        popup_geometry, scaled_font_dimensions, zoom_steps_after_command,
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
    fn popup_geometry_keeps_the_current_appearance_at_one_hundred_percent() {
        assert_eq!(
            popup_geometry(DEFAULT_POPUP_WIDTH, DEFAULT_ZOOM_STEPS),
            super::PopupGeometry {
                popup_width: 380,
                popup_height: 250,
                inset: 10,
                cursor_offset_x: 12,
                cursor_offset_y: 18,
                label_width: 360,
                label_height: 230,
            }
        );
    }

    #[test]
    fn popup_geometry_scales_short_width_and_text_area_together() {
        assert_eq!(
            popup_geometry(SHORT_POPUP_WIDTH, 15),
            super::PopupGeometry {
                popup_width: 480,
                popup_height: 375,
                inset: 15,
                cursor_offset_x: 18,
                cursor_offset_y: 27,
                label_width: 450,
                label_height: 345,
            }
        );
        assert_eq!(
            popup_geometry(LONG_POPUP_WIDTH, MAX_ZOOM_STEPS).popup_width,
            1500
        );
    }

    #[test]
    fn font_metrics_use_the_same_zoom_scale_and_keep_zero_width() {
        assert_eq!(scaled_font_dimensions(-12, 0, DEFAULT_ZOOM_STEPS), (-12, 0));
        assert_eq!(scaled_font_dimensions(-12, 8, 15), (-18, 12));
    }

    #[test]
    fn scaled_gdi_font_uses_system_font_metrics_and_can_be_deleted() {
        let source_font = unsafe { GetStockObject(SYSTEM_FONT) as HFONT };
        let mut source_metrics: LOGFONTW = unsafe { zeroed() };
        let source_bytes = unsafe {
            GetObjectW(
                source_font as HGDIOBJ,
                size_of::<LOGFONTW>() as i32,
                (&mut source_metrics as *mut LOGFONTW).cast(),
            )
        };
        let font = create_zoom_font(0, 15).expect("system font should be scalable");
        let mut scaled_metrics: LOGFONTW = unsafe { zeroed() };
        let scaled_bytes = unsafe {
            GetObjectW(
                font as HGDIOBJ,
                size_of::<LOGFONTW>() as i32,
                (&mut scaled_metrics as *mut LOGFONTW).cast(),
            )
        };
        let deleted = unsafe { DeleteObject(font as HGDIOBJ) };

        assert_eq!(source_bytes, size_of::<LOGFONTW>() as i32);
        assert_eq!(scaled_bytes, size_of::<LOGFONTW>() as i32);
        assert_eq!(
            scaled_metrics.lfHeight,
            super::scale_dimension(source_metrics.lfHeight, 15)
        );
        assert_eq!(
            scaled_metrics.lfWidth,
            super::scale_dimension(source_metrics.lfWidth, 15)
        );
        assert_ne!(deleted, 0);
    }

    #[test]
    fn zoom_steps_change_by_ten_percent_and_clamp_to_the_supported_range() {
        assert_eq!(DEFAULT_ZOOM_STEPS, 10);
        assert_eq!(MIN_ZOOM_STEPS, 3);
        assert_eq!(MAX_ZOOM_STEPS, 30);
        assert_eq!(
            zoom_steps_after_command(10, Command::IncreaseZoom),
            Some(11)
        );
        assert_eq!(zoom_steps_after_command(10, Command::DecreaseZoom), Some(9));
        assert_eq!(
            zoom_steps_after_command(MAX_ZOOM_STEPS, Command::IncreaseZoom),
            Some(30)
        );
        assert_eq!(
            zoom_steps_after_command(MIN_ZOOM_STEPS, Command::DecreaseZoom),
            Some(3)
        );
        assert_eq!(zoom_steps_after_command(10, Command::About), None);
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
