use std::mem::{size_of, zeroed};

use super::{
    DEFAULT_POPUP_WIDTH, DEFAULT_ZOOM_STEPS, DeleteObject, DisplayOptions, GetObjectW,
    GetStockObject, HFONT, HGDIOBJ, LOGFONTW, LONG_POPUP_WIDTH, MAX_ZOOM_STEPS, MIN_ZOOM_STEPS,
    SHORT_POPUP_WIDTH, SYSTEM_FONT, candidate_width_for_command, composition_lines,
    create_zoom_font, format_candidate_row, popup_geometry, scaled_font_dimensions,
    zoom_steps_after_command,
};
use liuflow::core::{
    dictionary::Dictionary,
    engine::{Action, Command, Engine, Key, Mode},
    pinyin::PinyinDictionary,
};

const PINYIN_SOURCE: &str = "VERSION_0.01\n\
a b z 6 3\n\
ㄅ ㄆ ㄗ ˊ ˇ\n\
a 甲 乙 丙 丁 戊 己 庚 辛\n\
b 壬 甲 癸\n\
z6 之 注音\n";

fn candidate_engine(candidates: &[&str], with_pinyin: bool) -> Engine {
    candidate_engine_for_code("a", candidates, with_pinyin.then_some(PINYIN_SOURCE))
}

fn candidate_engine_for_code(
    code: &str,
    candidates: &[&str],
    pinyin_source: Option<&str>,
) -> Engine {
    let dictionary = Dictionary::from_json_str(
        &serde_json::json!({ "chardefs": { (code): candidates } }).to_string(),
    )
    .expect("test dictionary should load");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);
    if let Some(pinyin_source) = pinyin_source {
        engine.set_pinyin_dictionary(Some(
            PinyinDictionary::from_text(pinyin_source).expect("test pinyin data should load"),
        ));
    }
    engine
}

fn type_code(engine: &mut Engine, code: &str) {
    for character in code.chars() {
        engine.process(Key::Character(character));
    }
}

#[test]
fn popup_width_tracks_short_and_long_window_commands() {
    assert_eq!(candidate_width_for_command(Command::About), None);
    assert_eq!(
        candidate_width_for_command(Command::OpenCustomDictionary),
        None
    );
    assert_eq!(candidate_width_for_command(Command::SimplifiedOutput), None);
    assert_eq!(
        candidate_width_for_command(Command::TraditionalOutput),
        None
    );
    assert_eq!(
        candidate_width_for_command(Command::SelectedCodesToText),
        None
    );
    assert_eq!(
        candidate_width_for_command(Command::SelectedTextToCodes),
        None
    );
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

#[test]
fn composition_lines_keep_ordinary_liu_code_and_raw_submit_hint() {
    let mut engine = candidate_engine(&[], false);
    type_code(&mut engine, "x");

    let lines = composition_lines(&engine, DisplayOptions::default());

    assert_eq!(lines[0], "字碼：x");
    assert!(
        lines
            .iter()
            .any(|line| line == "無候選；Enter 提交原碼，Esc 取消。")
    );
}

#[test]
fn missing_pinyin_same_sound_query_explains_file_and_never_prompts_raw_submit() {
    let mut engine = candidate_engine(&["甲", "乙"], false);
    type_code(&mut engine, "'a");

    let lines = composition_lines(&engine, DisplayOptions::default());

    assert_eq!(lines[0], "同音：'a");
    assert!(lines.iter().any(|line| line.contains("pinyi.txt")));
    assert!(lines.iter().any(|line| line.contains("Esc 取消")));
    assert!(!lines.iter().any(|line| line.contains("Enter")));
}

#[test]
fn missing_pinyin_zhuyin_query_explains_file_without_tone_or_raw_submit_hint() {
    let mut engine = candidate_engine(&[], false);
    type_code(&mut engine, "';z");

    let lines = composition_lines(&engine, DisplayOptions::default());

    assert_eq!(lines[0], "注音：");
    assert!(
        lines
            .iter()
            .any(|line| line == "未載入 pinyi.txt；Esc 取消。")
    );
    assert!(!lines.iter().any(|line| line.contains("聲調")));
    assert!(!lines.iter().any(|line| line.contains("Enter")));
}

#[test]
fn same_sound_lines_show_seed_then_expanded_candidates_and_space_page_hint() {
    let mut engine = candidate_engine(&["甲", "乙", "丙", "丁", "戊", "己", "庚"], true);
    type_code(&mut engine, "'a");

    let seed_lines = composition_lines(&engine, DisplayOptions::default());
    assert_eq!(seed_lines[0], "同音：'a");
    assert!(seed_lines.iter().any(|line| line == "0. 甲  簡:a"));
    assert!(
        seed_lines
            .iter()
            .any(|line| line.contains("空白查詢／翻頁"))
    );

    assert_eq!(engine.process(Key::Space), Action::Updated);
    let expanded_lines = composition_lines(&engine, DisplayOptions::default());

    assert!(
        expanded_lines
            .iter()
            .any(|line| line == "第 1 / 2 頁（空白查詢／翻頁）")
    );
    assert!(expanded_lines.iter().any(|line| line.starts_with("0. 甲")));
    assert!(expanded_lines.iter().any(|line| line.contains("數字選字")));
    assert!(!expanded_lines.iter().any(|line| line.contains("Enter")));
}

#[test]
fn zhuyin_lines_show_display_input_then_lookup_and_selection_hints() {
    let mut engine = candidate_engine(&[], true);
    type_code(&mut engine, "';z");

    let composing_lines = composition_lines(&engine, DisplayOptions::default());
    assert_eq!(composing_lines[0], "注音：ㄗ");
    assert!(composing_lines.iter().any(|line| line.contains("聲調")));
    assert!(composing_lines.iter().any(|line| line.contains("空白")));
    assert!(!composing_lines.iter().any(|line| line.contains("Enter")));

    assert_eq!(engine.process(Key::Character('6')), Action::Updated);
    let candidate_lines = composition_lines(&engine, DisplayOptions::default());
    assert_eq!(candidate_lines[0], "注音：ㄗˊ");
    assert!(candidate_lines.iter().any(|line| line.starts_with("0. 之")));
    assert!(
        candidate_lines
            .iter()
            .any(|line| line.contains("數字選字；空白選字"))
    );
    assert!(!candidate_lines.iter().any(|line| line.contains("Enter")));
}

#[test]
fn unknown_reserved_command_never_prompts_to_submit_raw_code() {
    let mut engine = candidate_engine(&[], false);
    type_code(&mut engine, ",,,");

    let lines = composition_lines(&engine, DisplayOptions::default());

    assert_eq!(lines[0], "字碼：,,,");
    assert!(lines.iter().any(|line| line.contains("保留命令")));
    assert!(lines.iter().any(|line| line.contains("Esc 取消")));
    assert!(!lines.iter().any(|line| line.contains("Enter")));
}

#[test]
fn display_options_default_to_short_codes_and_can_hide_them_without_changing_candidates() {
    assert_eq!(
        DisplayOptions::default(),
        DisplayOptions {
            show_short_code: true,
            show_pronunciation: false,
        }
    );

    let mut engine = candidate_engine(&["甲", "乙", "丙", "丁", "戊", "己", "庚", "辛"], true);
    type_code(&mut engine, "a");
    assert_eq!(engine.process(Key::NextPage), Action::Updated);
    let code = engine.code().map(str::to_owned);
    let page = engine.candidate_page_info();
    let candidates = engine
        .visible_candidates()
        .expect("second page should have visible candidates")
        .to_vec();
    assert_eq!(page, (1, 2));

    let default_lines = composition_lines(&engine, DisplayOptions::default());
    let hidden_lines = composition_lines(
        &engine,
        DisplayOptions {
            show_short_code: false,
            show_pronunciation: false,
        },
    );

    assert!(default_lines.iter().any(|line| line == "0. 庚  簡:a6"));
    assert!(hidden_lines.iter().any(|line| line == "0. 庚"));
    assert!(!hidden_lines.iter().any(|line| line.contains("簡:")));
    assert_eq!(engine.mode(), Mode::Chinese);
    assert_eq!(engine.code(), code.as_deref());
    assert_eq!(engine.candidate_page_info(), page);
    assert_eq!(engine.visible_candidates().unwrap(), candidates);
}

#[test]
fn pronunciation_hint_keeps_distinct_source_order_and_omits_missing_readings() {
    let pinyin = "VERSION_0.01\n\
a b z 6 3\n\
ㄅ ㄆ ㄗ ˊ ˇ\n\
a 甲\n\
b 甲\n\
a 甲\n";
    let mut engine = candidate_engine_for_code("a", &["甲", "陌"], Some(pinyin));
    type_code(&mut engine, "a");

    let lines = composition_lines(
        &engine,
        DisplayOptions {
            show_short_code: true,
            show_pronunciation: true,
        },
    );

    assert!(lines.iter().any(|line| line == "0. 甲  簡:a  注:ㄅ／ㄆ"));
    let absent_reading = lines
        .iter()
        .find(|line| line.starts_with("1. 陌"))
        .expect("candidate without a reading should still be shown");
    assert!(!absent_reading.contains("注:"));
    assert_eq!(engine.pronunciations_for("甲").unwrap(), ["ㄅ", "ㄆ"]);
    assert_eq!(engine.pronunciations_for("陌"), None);
}

#[test]
fn short_code_and_pronunciation_options_apply_to_liu_same_sound_and_zhuyin_rows() {
    for (code, candidate, pronunciation) in [
        ("a", "甲", "ㄅ／ㄆ"),
        ("'a", "甲", "ㄅ／ㄆ"),
        ("';z6", "之", "ㄗˊ"),
    ] {
        let dictionary_code = if candidate == "之" { "z6" } else { "a" };
        let mut engine =
            candidate_engine_for_code(dictionary_code, &[candidate], Some(PINYIN_SOURCE));
        type_code(&mut engine, code);

        let enabled_lines = composition_lines(
            &engine,
            DisplayOptions {
                show_short_code: true,
                show_pronunciation: true,
            },
        );
        let row = enabled_lines
            .iter()
            .find(|line| line.starts_with("0. "))
            .expect("each query kind should show its candidate row");
        assert!(row.contains(&format!("簡:{dictionary_code}")));
        assert!(row.ends_with(&format!("注:{pronunciation}")));

        let hidden_lines = composition_lines(
            &engine,
            DisplayOptions {
                show_short_code: false,
                show_pronunciation: false,
            },
        );
        let hidden_row = hidden_lines
            .iter()
            .find(|line| line.starts_with("0. "))
            .expect("candidate row should remain visible when hints are hidden");
        assert_eq!(hidden_row, &format!("0. {candidate}"));
    }
}

#[test]
fn popup_geometry_fits_measured_text_with_scaled_padding_and_keeps_width_cap() {
    let maximum = popup_geometry(SHORT_POPUP_WIDTH, 15);
    assert_eq!(
        super::fit_popup_geometry(maximum, 70, 30),
        super::PopupGeometry {
            popup_width: 100,
            popup_height: 60,
            inset: 15,
            cursor_offset_x: 18,
            cursor_offset_y: 27,
            label_width: 70,
            label_height: 30,
        }
    );

    let capped = super::fit_popup_geometry(maximum, 10_000, 500);
    assert_eq!(capped.popup_width, maximum.popup_width);
    assert_eq!(capped.label_height, maximum.label_height);
    assert_eq!(capped.label_width, maximum.label_width);
    assert_eq!(capped.popup_height, maximum.popup_height);
    let long_maximum = popup_geometry(LONG_POPUP_WIDTH, 15);
    assert_eq!(
        super::fit_popup_geometry(long_maximum, 10_000, 30).popup_width,
        long_maximum.popup_width
    );
}

fn create_test_font(height: i32) -> HFONT {
    let mut log_font: LOGFONTW = unsafe { zeroed() };
    log_font.lfHeight = height;
    log_font.lfWeight = 400;
    for (target, source) in log_font
        .lfFaceName
        .iter_mut()
        .zip("Segoe UI".encode_utf16())
    {
        *target = source;
    }
    let font = unsafe { super::CreateFontIndirectW(&log_font) };
    assert_ne!(font, 0, "Segoe UI test font should be created");
    font
}

fn selected_font_height(label: windows_sys::Win32::Foundation::HWND) -> i32 {
    use windows_sys::Win32::Graphics::Gdi::{
        GetDC, GetTextMetricsW, ReleaseDC, SelectObject, TEXTMETRICW,
    };

    let device_context = unsafe { GetDC(label) };
    assert_ne!(device_context, 0, "hidden label should provide a DC");
    let font = unsafe { super::SendMessageW(label, super::WM_GETFONT, 0, 0) as HFONT };
    let previous_font = unsafe { SelectObject(device_context, font as HGDIOBJ) };
    let mut metrics: TEXTMETRICW = unsafe { zeroed() };
    let measured = unsafe { GetTextMetricsW(device_context, &mut metrics) };
    unsafe {
        if previous_font != 0 {
            SelectObject(device_context, previous_font);
        }
        ReleaseDC(label, device_context);
    }
    assert_ne!(
        measured, 0,
        "current label font metrics should be available"
    );
    metrics.tmHeight
}

struct HiddenCandidateLabel {
    window: windows_sys::Win32::Foundation::HWND,
    label: windows_sys::Win32::Foundation::HWND,
    base_font: HFONT,
    zoom_font: HFONT,
}

impl HiddenCandidateLabel {
    fn new() -> Self {
        let (window, label) = unsafe { super::create(0, 0) };
        let mut hidden = Self {
            window,
            label,
            base_font: 0,
            zoom_font: 0,
        };
        assert_ne!(hidden.window, 0, "hidden STATIC popup should be created");
        assert_ne!(hidden.label, 0, "hidden STATIC label should be created");
        hidden.base_font = create_test_font(-16);
        hidden.zoom_font = create_test_font(-24);
        hidden.set_font(hidden.zoom_font);
        hidden
    }

    fn set_font(&self, font: HFONT) {
        unsafe {
            super::SendMessageW(self.label, super::WM_SETFONT, font as _, 0);
        }
    }

    fn set_text(&self, text: &[u16]) {
        unsafe {
            super::SetWindowTextW(self.label, text.as_ptr());
        }
    }
}

impl Drop for HiddenCandidateLabel {
    fn drop(&mut self) {
        unsafe {
            if self.window != 0 {
                windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(self.window);
            }
            if self.base_font != 0 {
                DeleteObject(self.base_font as HGDIOBJ);
            }
            if self.zoom_font != 0 {
                DeleteObject(self.zoom_font as HGDIOBJ);
            }
        }
    }
}

#[test]
fn hidden_static_measurement_fits_rows_wraps_at_width_cap_and_uses_label_font() {
    let hidden = HiddenCandidateLabel::new();
    let maximum = popup_geometry(SHORT_POPUP_WIDTH, 15);

    let sample = super::wide("MMMMMMMM");
    hidden.set_font(hidden.base_font);
    let base_height = selected_font_height(hidden.label);
    let base_size = super::measure_static_text(hidden.label, &sample, maximum.label_width)
        .expect("base font should be measurable");
    hidden.set_font(hidden.zoom_font);
    let zoom_height = selected_font_height(hidden.label);
    let zoom_size = super::measure_static_text(hidden.label, &sample, maximum.label_width)
        .expect("current label font should be measurable");
    assert!(
        zoom_size.0 > base_size.0,
        "base={base_size:?}, zoom={zoom_size:?}"
    );
    assert!(zoom_size.1 > base_size.1);
    assert!(zoom_height > base_height);
    assert_eq!(
        unsafe { super::SendMessageW(hidden.label, super::WM_GETFONT, 0, 0) as HFONT },
        hidden.zoom_font
    );

    let mut one_engine = candidate_engine(&["甲"], false);
    type_code(&mut one_engine, "a");
    let one_lines = composition_lines(&one_engine, DisplayOptions::default());
    let one_text = super::wide(&one_lines.join("\r\n"));
    hidden.set_text(&one_text);
    let one = super::fit_geometry_to_label_text(hidden.label, &one_text, maximum)
        .expect("one row should be measurable with the current font");
    assert!(one.popup_width < maximum.popup_width);
    assert!(one.popup_height < maximum.popup_height);

    let six_candidates = ["甲", "乙", "丙", "丁", "戊", "己"];
    let six_sound_source = "VERSION_0.01\na b z 6 3\nㄅ ㄆ ㄗ ˊ ˇ\na 甲 乙 丙 丁 戊 己\n";
    let mut full_engine = candidate_engine_for_code("a", &six_candidates, Some(six_sound_source));
    type_code(&mut full_engine, "'a");
    assert_eq!(full_engine.process(Key::Space), Action::Updated);
    let full_lines = composition_lines(&full_engine, DisplayOptions::default());
    assert_eq!(
        full_lines
            .iter()
            .filter(|line| line.chars().next().is_some_and(|ch| ch.is_ascii_digit()))
            .count(),
        6
    );
    assert!(
        full_lines
            .last()
            .is_some_and(|line| line.contains("數字選字"))
    );

    let full_text = super::wide(&full_lines.join("\r\n"));
    hidden.set_text(&full_text);
    let full = super::fit_geometry_to_label_text(hidden.label, &full_text, maximum)
        .expect("six rows and their hint should fit the safe width");
    assert!(full.popup_width <= maximum.popup_width);
    assert!(full.popup_height > one.popup_height);
    assert!(
        full.label_height < maximum.label_height,
        "six rows and the hint should fit the existing safe height"
    );

    let wrap_text = format!("0. {}", "候選 ".repeat(300));
    let wrap_wide = super::wide(&wrap_text);
    hidden.set_text(&wrap_wide);
    let (_, wrapped_height) =
        super::measure_static_text(hidden.label, &wrap_wide, maximum.label_width)
            .expect("wrapped text should be measurable");
    let unwrapped_height = super::measure_static_text(
        hidden.label,
        &wrap_wide,
        maximum.label_width.saturating_mul(100),
    )
    .expect("unwrapped comparison should be measurable")
    .1;
    let wrapped = super::fit_geometry_to_label_text(hidden.label, &wrap_wide, maximum)
        .expect("wrapped text should produce bounded popup geometry");
    assert!(wrapped_height > unwrapped_height);
    assert_eq!(wrapped.popup_width, maximum.popup_width);
    assert_eq!(wrapped.popup_height, maximum.popup_height);
    assert_eq!(wrapped.label_height, maximum.label_height);
    assert!(
        super::fit_geometry_to_label_text(0, &wrap_wide, maximum).is_none(),
        "measurement failure should be available for safe-size fallback"
    );

    let oversized_word = super::wide(&format!("0. {} tail", "W".repeat(200)));
    hidden.set_text(&oversized_word);
    assert!(
        super::fit_geometry_to_label_text(hidden.label, &oversized_word, maximum).is_none(),
        "an overwide word should fall back to the existing safe geometry"
    );

    let prefix_text = super::wide("A&B");
    let plain_text = super::wide("AB");
    assert_eq!(
        super::measure_static_text(hidden.label, &prefix_text, maximum.label_width)
            .expect("prefix text should be measurable")
            .0,
        super::measure_static_text(hidden.label, &plain_text, maximum.label_width)
            .expect("plain text should be measurable")
            .0,
        "measurement should preserve STATIC accelerator-prefix behavior"
    );
}
