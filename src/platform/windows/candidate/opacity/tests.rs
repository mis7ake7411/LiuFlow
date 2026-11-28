use super::*;
use std::ptr::null;
use windows_sys::Win32::Foundation::{GetLastError, HWND, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GWL_EXSTYLE, GetLayeredWindowAttributes, GetWindowLongPtrW,
    GetWindowRect, IsWindowVisible, LWA_ALPHA, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

struct TestWindow(HWND);

impl TestWindow {
    fn hidden_static_popup() -> Self {
        let class_name: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let title: Vec<u16> = "opacity test\0".encode_utf16().collect();
        let window = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                12,
                18,
                160,
                48,
                0,
                0,
                0,
                null(),
            )
        };
        assert_ne!(window, 0, "CreateWindowExW failed with {}", unsafe {
            GetLastError()
        });
        assert_eq!(unsafe { IsWindowVisible(window) }, 0);
        Self(window)
    }

    fn extended_style(&self) -> isize {
        unsafe { GetWindowLongPtrW(self.0, GWL_EXSTYLE) }
    }

    fn rect(&self) -> (i32, i32, i32, i32) {
        let mut rect: RECT = unsafe { std::mem::zeroed() };
        assert_ne!(unsafe { GetWindowRect(self.0, &mut rect) }, 0);
        (rect.left, rect.top, rect.right, rect.bottom)
    }

    fn layered_attributes(&self) -> (u8, u32) {
        let mut color_key = 0;
        let mut alpha = 0;
        let mut flags = 0;
        assert_ne!(
            unsafe { GetLayeredWindowAttributes(self.0, &mut color_key, &mut alpha, &mut flags) },
            0
        );
        (alpha, flags)
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

#[test]
fn alpha_conversion_matches_documented_rounding_for_all_eleven_levels() {
    let expected = [0, 26, 51, 77, 102, 128, 153, 179, 204, 230, 255];
    for (step, expected_alpha) in expected.into_iter().enumerate() {
        assert_eq!(alpha_for_percent(step as i32 * 10), Ok(expected_alpha));
    }
}

#[test]
fn alpha_conversion_rejects_values_outside_native_percentage_range() {
    for percent in [i32::MIN, -1, 101, i32::MAX] {
        let error = alpha_for_percent(percent).unwrap_err();
        assert!(
            error.contains("0..=100"),
            "percent {percent} returned unrelated error: {error}"
        );
        assert!(error.contains("不透明度百分比"), "{error}");
    }
}

#[test]
fn native_opacity_levels_preserve_other_styles_geometry_and_hidden_state() {
    let window = TestWindow::hidden_static_popup();
    let original_style = window.extended_style();
    let original_rect = window.rect();
    let expected_alpha = [0, 26, 51, 77, 102, 128, 153, 179, 204, 230, 255];

    assert_eq!(original_style & WS_EX_LAYERED as isize, 0);
    assert_ne!(original_style & WS_EX_NOACTIVATE as isize, 0);
    assert_ne!(original_style & WS_EX_TOOLWINDOW as isize, 0);
    assert_ne!(original_style & WS_EX_TOPMOST as isize, 0);
    for (step, expected) in expected_alpha.into_iter().enumerate() {
        let percent = step as i32 * 10;
        set_opacity(window.0, percent).unwrap();

        let (alpha, flags) = window.layered_attributes();
        assert_eq!(alpha, expected, "percent {percent}");
        assert_ne!(flags & LWA_ALPHA, 0, "percent {percent}");
        assert_eq!(
            window.extended_style(),
            original_style | WS_EX_LAYERED as isize,
            "percent {percent}"
        );
        assert_eq!(window.rect(), original_rect);
        assert_eq!(unsafe { IsWindowVisible(window.0) }, 0);
    }
}

#[test]
fn setting_zero_then_one_hundred_restores_opaque_alpha() {
    let window = TestWindow::hidden_static_popup();

    set_opacity(window.0, 0).unwrap();
    assert_eq!(window.layered_attributes().0, 0);

    set_opacity(window.0, 100).unwrap();
    assert_eq!(window.layered_attributes().0, 255);
    assert_eq!(unsafe { IsWindowVisible(window.0) }, 0);
}

#[test]
fn layered_attribute_failure_restores_new_style_and_preserves_primary_error() {
    let window = TestWindow::hidden_static_popup();
    let original_style = window.extended_style();
    let original_rect = window.rect();

    let error = set_opacity_with(window.0, 50, |actual_window, color_key, alpha, flags| {
        assert_eq!(actual_window, window.0);
        assert_eq!(color_key, 0);
        assert_eq!(alpha, 128);
        assert_eq!(flags, LWA_ALPHA);
        Err(1234)
    })
    .unwrap_err();

    assert!(error.contains("套用視窗透明度失敗"));
    assert!(error.contains("Windows 錯誤碼 1234"));
    assert_eq!(window.extended_style(), original_style);
    assert_eq!(window.rect(), original_rect);
    assert_eq!(unsafe { IsWindowVisible(window.0) }, 0);
}

#[test]
fn layered_attribute_failure_keeps_a_preexisting_layered_style() {
    let window = TestWindow::hidden_static_popup();
    set_opacity(window.0, 25).unwrap();
    let layered_style = window.extended_style();

    let error = set_opacity_with(window.0, 75, |_, _, _, _| Err(5678)).unwrap_err();

    assert!(error.contains("套用視窗透明度失敗"));
    assert!(error.contains("Windows 錯誤碼 5678"));
    assert_eq!(window.extended_style(), layered_style);
    assert_ne!(layered_style & WS_EX_LAYERED as isize, 0);
}

#[test]
fn invalid_window_reports_chinese_read_stage_and_windows_error_code() {
    let error = set_opacity(0, 50).unwrap_err();

    assert!(error.contains("讀取視窗延伸樣式失敗"));
    assert!(error.contains("Windows 錯誤碼"));
}

#[test]
fn failed_style_rollback_reports_both_the_apply_and_rollback_causes() {
    let error = compose_failure_with_rollback_errors(
        "套用視窗透明度失敗（Windows 錯誤碼 1234）".to_owned(),
        Some(2345),
        Some(3456),
    );

    assert!(error.contains("套用視窗透明度失敗（Windows 錯誤碼 1234）"));
    assert!(error.contains("還原視窗延伸樣式失敗（Windows 錯誤碼 2345）"));
    assert!(error.contains("重繪視窗失敗（Windows 錯誤碼 3456）"));
}
