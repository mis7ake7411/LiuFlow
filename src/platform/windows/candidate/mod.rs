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

use liuflow::core::engine::{Command, Engine, QueryKind};

use super::runtime::{Runtime, wide};

mod opacity;
pub(in crate::platform::windows) use opacity::set_opacity;

pub(super) const DEFAULT_POPUP_WIDTH: i32 = 380;
pub(super) const SHORT_POPUP_WIDTH: i32 = 320;
pub(super) const LONG_POPUP_WIDTH: i32 = 500;
const POPUP_HEIGHT: i32 = 250;
const POPUP_INSET: i32 = 10;
pub(super) const DEFAULT_ZOOM_STEPS: i32 = 10;
pub(super) const MIN_ZOOM_STEPS: i32 = 3;
pub(super) const MAX_ZOOM_STEPS: i32 = 30;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct DisplayOptions {
    pub(super) show_short_code: bool,
    pub(super) show_pronunciation: bool,
}

impl Default for DisplayOptions {
    fn default() -> Self {
        Self {
            show_short_code: true,
            show_pronunciation: false,
        }
    }
}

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
        Command::About
        | Command::IncreaseZoom
        | Command::DecreaseZoom
        | Command::OpenCustomDictionary
        | Command::SimplifiedOutput
        | Command::TraditionalOutput
        | Command::SelectedCodesToText
        | Command::SelectedTextToCodes => None,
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

pub(super) fn composition_lines(engine: &Engine, options: DisplayOptions) -> Vec<String> {
    let query_kind = engine.query_kind();
    let display = engine.composition_display();
    let heading = match query_kind {
        QueryKind::Liu => format!("字碼：{display}"),
        QueryKind::SameSound => format!("同音：{display}"),
        QueryKind::Zhuyin => format!("注音：{display}"),
    };
    let mut lines = vec![heading];

    let (page, page_count) = engine.candidate_page_info();
    if page_count > 1 {
        let page_hint = if query_kind == QueryKind::SameSound {
            "空白查詢／翻頁"
        } else {
            "Shift+Space 翻頁"
        };
        lines.push(format!(
            "第 {} / {} 頁（{page_hint}）",
            page + 1,
            page_count
        ));
    }

    match query_kind {
        QueryKind::SameSound if !engine.pinyin_available() => {
            lines.push("未載入 pinyi.txt；Esc 取消。".to_owned());
        }
        QueryKind::SameSound => {
            append_candidate_rows(&mut lines, engine, options);
            lines.push("空白查詢／翻頁；數字選字；Esc 取消。".to_owned());
        }
        QueryKind::Zhuyin if !engine.pinyin_available() => {
            lines.push("未載入 pinyi.txt；Esc 取消。".to_owned());
        }
        QueryKind::Zhuyin => {
            if engine
                .visible_candidates()
                .is_some_and(|candidates| !candidates.is_empty())
            {
                append_candidate_rows(&mut lines, engine, options);
                lines.push("數字選字；空白選字；Esc 取消。".to_owned());
            } else {
                lines.push("輸入聲調或按空白查詢；Esc 取消。".to_owned());
            }
        }
        QueryKind::Liu if engine.code().is_some_and(|code| code.starts_with(",,,")) => {
            lines.push("保留命令；Esc 取消。".to_owned());
        }
        QueryKind::Liu => {
            if let Some(candidates) = engine.visible_candidates() {
                for (index, candidate) in candidates.iter().take(6).enumerate() {
                    lines.push(candidate_row(engine, index, candidate, options));
                }
                if candidates.is_empty() {
                    lines.push("無候選；Enter 提交原碼，Esc 取消。".to_owned());
                }
            } else {
                lines.push("無候選；Enter 提交原碼，Esc 取消。".to_owned());
            }
        }
    }

    lines
}

fn append_candidate_rows(lines: &mut Vec<String>, engine: &Engine, options: DisplayOptions) {
    if let Some(candidates) = engine.visible_candidates() {
        for (index, candidate) in candidates.iter().take(6).enumerate() {
            lines.push(candidate_row(engine, index, candidate, options));
        }
    }
}

fn candidate_row(
    engine: &Engine,
    index: usize,
    candidate: &str,
    options: DisplayOptions,
) -> String {
    let short_code = options
        .show_short_code
        .then(|| engine.shortest_code_for(candidate))
        .flatten();
    let mut line = format_candidate_row(index, candidate, short_code);
    if options.show_pronunciation {
        if let Some(pronunciations) = engine
            .pronunciations_for(candidate)
            .filter(|readings| !readings.is_empty())
        {
            line.push_str("  注:");
            line.push_str(&pronunciations.join("／"));
        }
    }
    line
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
    let Some(_) = runtime.engine.code() else {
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

    let lines = composition_lines(&runtime.engine, runtime.display_options);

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
mod tests;
