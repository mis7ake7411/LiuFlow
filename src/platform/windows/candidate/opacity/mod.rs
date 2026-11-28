use windows_sys::Win32::Foundation::{COLORREF, GetLastError, HWND, SetLastError};
use windows_sys::Win32::Graphics::Gdi::{
    RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE, RedrawWindow,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA,
    SetLayeredWindowAttributes, SetWindowLongPtrW, WS_EX_LAYERED,
};

pub(in crate::platform::windows) fn set_opacity(window: HWND, percent: i32) -> Result<(), String> {
    set_opacity_with(window, percent, |window, color_key, alpha, flags| unsafe {
        if SetLayeredWindowAttributes(window, color_key, alpha, flags) != 0 {
            Ok(())
        } else {
            Err(GetLastError())
        }
    })
}

fn alpha_for_percent(percent: i32) -> Result<u8, String> {
    if !(0..=100).contains(&percent) {
        return Err(format!("不透明度百分比須介於 0..=100，收到 {percent}"));
    }

    Ok(((percent * 255 + 50) / 100) as u8)
}

fn set_opacity_with(
    window: HWND,
    percent: i32,
    set_layered_attributes: impl FnOnce(
        HWND,
        COLORREF,
        u8,
        LAYERED_WINDOW_ATTRIBUTES_FLAGS,
    ) -> Result<(), u32>,
) -> Result<(), String> {
    let alpha = alpha_for_percent(percent)?;
    let original_style = get_extended_style(window)?;
    let added_layered_style = original_style & WS_EX_LAYERED as isize == 0;

    if added_layered_style {
        set_extended_style(window, original_style | WS_EX_LAYERED as isize)
            .map_err(|error| win32_error("設定視窗延伸樣式", error))?;
    }

    if let Err(error) = set_layered_attributes(window, 0, alpha, LWA_ALPHA) {
        let primary_error = win32_error("套用視窗透明度", error);
        if !added_layered_style {
            return Err(primary_error);
        }

        let style_restore_error = set_extended_style(window, original_style).err();
        let redraw_error = redraw_after_style_change(window).err();
        return Err(compose_failure_with_rollback_errors(
            primary_error,
            style_restore_error,
            redraw_error,
        ));
    }

    Ok(())
}

fn get_extended_style(window: HWND) -> Result<isize, String> {
    unsafe {
        SetLastError(0);
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let error = GetLastError();
        if style == 0 && error != 0 {
            Err(win32_error("讀取視窗延伸樣式", error))
        } else {
            Ok(style)
        }
    }
}

fn set_extended_style(window: HWND, style: isize) -> Result<(), u32> {
    unsafe {
        SetLastError(0);
        let previous_style = SetWindowLongPtrW(window, GWL_EXSTYLE, style);
        let error = GetLastError();
        if previous_style == 0 && error != 0 {
            Err(error)
        } else {
            Ok(())
        }
    }
}

fn redraw_after_style_change(window: HWND) -> Result<(), u32> {
    unsafe {
        let flags = RDW_ERASE | RDW_INVALIDATE | RDW_FRAME | RDW_ALLCHILDREN;
        if RedrawWindow(window, std::ptr::null(), 0, flags) != 0 {
            Ok(())
        } else {
            Err(GetLastError())
        }
    }
}

fn win32_error(stage: &str, error: u32) -> String {
    format!("{stage}失敗（Windows 錯誤碼 {error}）")
}

fn compose_failure_with_rollback_errors(
    primary_error: String,
    style_restore_error: Option<u32>,
    redraw_error: Option<u32>,
) -> String {
    let mut error = primary_error;
    if let Some(code) = style_restore_error {
        error.push_str(&format!("; {}", win32_error("還原視窗延伸樣式", code)));
    }
    if let Some(code) = redraw_error {
        error.push_str(&format!("; {}", win32_error("重繪視窗", code)));
    }
    error
}

#[cfg(test)]
mod tests;
