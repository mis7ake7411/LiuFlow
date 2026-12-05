use std::mem::{size_of, zeroed};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{WINDOWPOS, WM_WINDOWPOSCHANGING};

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

thread_local! {
    static WINDOWPOS_FLAGS: std::cell::Cell<[u32; 2]> = const { std::cell::Cell::new([0; 2]) };
}

#[test]
fn candidate_shown_diagnostic_tracks_only_a_hidden_to_visible_transition() {
    assert!(super::super::diagnostics::instrumentation::candidate_shown_transition(false, true));
    assert!(!super::super::diagnostics::instrumentation::candidate_shown_transition(true, true));
    assert!(!super::super::diagnostics::instrumentation::candidate_shown_transition(false, false));
}

unsafe extern "system" fn capture_windowpos_flags(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    ref_data: usize,
) -> LRESULT {
    if message == WM_WINDOWPOSCHANGING {
        let position = unsafe { &*(lparam as *const WINDOWPOS) };
        if let Some(index) = match ref_data {
            11 => Some(0),
            12 => Some(1),
            _ => None,
        } {
            WINDOWPOS_FLAGS.with(|flags| {
                let mut current = flags.get();
                current[index] = position.flags;
                flags.set(current);
            });
        }
    }
    unsafe { windows_sys::Win32::UI::Shell::DefSubclassProc(window, message, wparam, lparam) }
}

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
        candidate_width_for_command(Command::ToggleCompatibilityInput),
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

fn placement_geometry(
    width: i32,
    height: i32,
    cursor_offset_x: i32,
    cursor_offset_y: i32,
) -> super::PopupGeometry {
    super::PopupGeometry {
        popup_width: width,
        popup_height: height,
        inset: 10,
        cursor_offset_x,
        cursor_offset_y,
        label_width: width.saturating_sub(20).max(1),
        label_height: height.saturating_sub(20).max(1),
    }
}

fn test_work_area(left: i32, top: i32, right: i32, bottom: i32) -> super::WorkArea {
    super::WorkArea::from_rect(RECT {
        left,
        top,
        right,
        bottom,
    })
    .expect("test work area should have positive dimensions")
}

#[test]
fn popup_position_keeps_the_lower_right_anchor_and_flips_at_each_edge_and_corner() {
    let area = test_work_area(0, 0, 2560, 1392);
    let geometry = super::cap_popup_geometry(placement_geometry(120, 70, 12, 18), area);
    let cases = [
        (POINT { x: 600, y: 300 }, (612, 318)),
        (POINT { x: 0, y: 500 }, (12, 518)),
        (POINT { x: 500, y: 0 }, (512, 18)),
        (POINT { x: 2559, y: 500 }, (2427, 518)),
        (POINT { x: 500, y: 1391 }, (512, 1303)),
        (POINT { x: 0, y: 0 }, (12, 18)),
        (POINT { x: 2559, y: 0 }, (2427, 18)),
        (POINT { x: 0, y: 1391 }, (12, 1303)),
        (POINT { x: 2559, y: 1391 }, (2427, 1303)),
    ];

    for (point, expected) in cases {
        let position = super::popup_position(point, geometry, Some(area));
        assert_eq!(
            (position.x, position.y),
            expected,
            "point=({}, {})",
            point.x,
            point.y
        );
    }
}

#[test]
fn popup_position_respects_negative_monitor_origin_and_reserved_taskbar_space() {
    let area = test_work_area(-1920, -1080, 0, -40);
    let geometry = super::cap_popup_geometry(placement_geometry(120, 70, 12, 18), area);
    let position = super::popup_position(POINT { x: -10, y: -50 }, geometry, Some(area));

    assert_eq!((position.x, position.y), (-142, -138));
    assert_eq!(position.x + geometry.popup_width, -22);
    assert_eq!(position.y + geometry.popup_height, -68);
}

#[test]
fn work_area_caps_zoomed_popup_before_text_measurement_and_keeps_tiny_content_nonempty() {
    let area = test_work_area(0, 0, 700, 500);
    let zoomed = popup_geometry(LONG_POPUP_WIDTH, MAX_ZOOM_STEPS);
    let capped = super::cap_popup_geometry(zoomed, area);

    assert_eq!((capped.popup_width, capped.popup_height), (700, 500));
    assert_eq!((capped.label_width, capped.label_height), (640, 440));
    let fitted = super::fit_popup_geometry(capped, i32::MAX, i32::MAX);
    assert_eq!((fitted.popup_width, fitted.popup_height), (700, 500));
    assert_eq!((fitted.label_width, fitted.label_height), (640, 440));

    let tiny = test_work_area(10, 20, 13, 22);
    let capped = super::cap_popup_geometry(placement_geometry(120, 70, 12, 18), tiny);
    assert_eq!((capped.popup_width, capped.popup_height), (3, 2));
    assert_eq!(capped.inset, 0);
    assert_eq!((capped.label_width, capped.label_height), (3, 2));
    let fitted = super::fit_popup_geometry(capped, i32::MAX, i32::MAX);
    assert_eq!((fitted.popup_width, fitted.popup_height), (3, 2));
    assert_eq!((fitted.label_width, fitted.label_height), (3, 2));
}

#[test]
fn invalid_or_unknown_work_area_keeps_offsets_and_uses_saturating_coordinates() {
    assert!(
        super::WorkArea::from_rect(RECT {
            left: 100,
            top: 20,
            right: 99,
            bottom: 80,
        })
        .is_none()
    );

    let geometry = placement_geometry(120, 70, 12, 18);
    let point = POINT { x: 50, y: 60 };
    let position = super::popup_position(point, geometry, None);
    assert_eq!((position.x, position.y), (62, 78));

    let near_limits = super::popup_position(
        POINT {
            x: i32::MAX - 1,
            y: i32::MIN,
        },
        geometry,
        None,
    );
    assert_eq!((near_limits.x, near_limits.y), (i32::MAX, i32::MIN + 18));
}

#[test]
fn popup_position_uses_capped_dimensions_and_wide_arithmetic_near_coordinate_limits() {
    let area = test_work_area(i32::MAX - 100, i32::MIN, i32::MAX, i32::MIN + 100);
    let geometry = super::cap_popup_geometry(placement_geometry(120, 70, 12, 18), area);
    let position = super::popup_position(
        POINT {
            x: i32::MAX - 1,
            y: i32::MIN,
        },
        geometry,
        Some(area),
    );

    assert_eq!((position.x, position.y), (i32::MAX - 100, i32::MIN + 18));
    assert_eq!((geometry.popup_width, geometry.popup_height), (100, 70));
    assert!(i64::from(position.x) + i64::from(geometry.popup_width) <= i64::from(area.right));
    assert!(i64::from(position.y) + i64::from(geometry.popup_height) <= i64::from(area.bottom));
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
fn candidate_metadata_wraps_below_the_candidate_when_the_line_is_too_narrow() {
    assert!(super::render::metadata_is_inline(80, 60, 180));
    assert!(!super::render::metadata_is_inline(150, 60, 180));
}

#[test]
fn candidate_document_keeps_visual_fields_separate_and_accessible_text_complete() {
    let mut engine = candidate_engine(&["甲"], true);
    type_code(&mut engine, "a");
    let document = super::candidate_document(
        &engine,
        DisplayOptions {
            show_short_code: true,
            show_pronunciation: true,
        },
    );

    assert_eq!(document.candidates.len(), 1);
    assert_eq!(document.candidates[0].text, "甲");
    assert_eq!(document.candidates[0].short_code.as_deref(), Some("a"));
    assert_eq!(
        document.candidates[0].pronunciation.as_deref(),
        Some("ㄅ／ㄆ")
    );
    assert!(
        document
            .accessibility_text()
            .contains("0. 甲  簡:a  注:ㄅ／ㄆ")
    );
}

#[test]
fn candidate_document_keeps_zero_candidates_as_a_hint_without_a_phantom_row() {
    let mut engine = candidate_engine(&[], false);
    type_code(&mut engine, "x");
    let document = super::candidate_document(&engine, DisplayOptions::default());

    assert!(document.candidates.is_empty());
    assert_eq!(
        document.hint.as_deref(),
        Some("無候選；Enter 提交原碼，Esc 取消。")
    );
    assert_eq!(document.accessibility_lines().len(), 2);
}

#[test]
fn first_candidate_secondary_text_keeps_contrast_on_the_pale_teal_background() {
    let text_color = super::render::secondary_text_color(
        super::render::ACCENT_BACKGROUND,
        super::render::ACCENT_TEXT,
    );

    assert!(
        super::render::contrast_ratio(text_color, super::render::ACCENT_BACKGROUND) >= 4.5,
        "metadata must remain readable over the first-candidate accent"
    );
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
    let mut engine = candidate_engine_for_code(",,,", &[], None);
    type_code(&mut engine, ",,,");

    let lines = composition_lines(&engine, DisplayOptions::default());

    assert_eq!(lines[0], "字碼：,,,");
    assert!(lines.iter().any(|line| line.contains("保留命令")));
    assert!(lines.iter().any(|line| line.contains("Esc 取消")));
    assert!(!lines.iter().any(|line| line.contains("Enter")));
}

#[test]
fn bare_comma_prefix_dictionary_candidates_show_selection_hints_in_order() {
    let mut engine = candidate_engine_for_code(",,,", &["《", "«"], None);
    type_code(&mut engine, ",,,");

    let lines = composition_lines(&engine, DisplayOptions::default());

    assert_eq!(lines[0], "字碼：,,,");
    assert!(lines.iter().any(|line| line == "0. 《  簡:,,,"));
    assert!(lines.iter().any(|line| line == "1. «  簡:,,,1"));
    assert!(
        lines
            .iter()
            .any(|line| line == "數字選字；空白選字；Esc 取消。")
    );
    assert!(!lines.iter().any(|line| line.contains("保留命令")));
    assert!(!lines.iter().any(|line| line.contains("Enter")));

    let compact_lines = composition_lines(
        &engine,
        DisplayOptions {
            show_short_code: false,
            show_pronunciation: false,
        },
    );
    assert!(compact_lines.iter().any(|line| line == "0. 《"));
    assert!(compact_lines.iter().any(|line| line == "1. «"));
    assert!(
        compact_lines
            .iter()
            .any(|line| line == "數字選字；空白選字；Esc 取消。")
    );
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

pub(super) struct HiddenCandidateLabel {
    pub(super) window: windows_sys::Win32::Foundation::HWND,
    pub(super) label: windows_sys::Win32::Foundation::HWND,
    base_font: HFONT,
    zoom_font: HFONT,
}

impl HiddenCandidateLabel {
    pub(super) fn new() -> Self {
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
}

impl Drop for HiddenCandidateLabel {
    fn drop(&mut self) {
        super::invalidate_render_caches(self.label);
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

fn measure_candidate_document(
    hidden: &HiddenCandidateLabel,
    document: &super::CandidateDocument,
    maximum_width: i32,
) -> (i32, i32) {
    super::render::update_document(hidden.label, document);
    super::render::measure_document(hidden.label, document, maximum_width)
        .expect("the candidate renderer should measure its own document")
}

#[test]
fn structured_renderer_wraps_long_candidates_and_places_metadata_below_them() {
    let hidden = HiddenCandidateLabel::new();
    let long_text = "候選 ".repeat(12);
    let mut document = super::CandidateDocument {
        heading: "字碼：ab".to_owned(),
        candidates: vec![super::CandidateEntry {
            index: 0,
            text: long_text,
            short_code: Some("abcd".to_owned()),
            pronunciation: Some("ㄅ／ㄆ".to_owned()),
        }],
        hint: Some("數字選字；Esc 取消。".to_owned()),
        ..super::CandidateDocument::default()
    };

    let capped = measure_candidate_document(&hidden, &document, 110);
    assert_eq!(capped.0, 110);
    document.candidates[0].short_code = None;
    document.candidates[0].pronunciation = None;
    let without_metadata = measure_candidate_document(&hidden, &document, 110);
    assert!(
        capped.1 > without_metadata.1,
        "short root and pronunciation should take a line below the wrapped candidate"
    );
}

#[test]
fn production_document_measurement_tracks_active_font_zoom() {
    let hidden = HiddenCandidateLabel::new();
    let document = super::CandidateDocument {
        heading: "字碼：ab".to_owned(),
        candidates: vec![super::CandidateEntry {
            index: 0,
            text: "候選 ".repeat(18),
            short_code: Some("abcd".to_owned()),
            pronunciation: Some("ㄅ／ㄆ".to_owned()),
        }],
        ..super::CandidateDocument::default()
    };

    hidden.set_font(hidden.base_font);
    let base = measure_candidate_document(&hidden, &document, 120);
    hidden.set_font(hidden.zoom_font);
    let zoomed = measure_candidate_document(&hidden, &document, 120);

    assert_eq!(base.0, 120);
    assert_eq!(zoomed.0, 120);
    assert!(zoomed.1 > base.1, "base={base:?}, zoomed={zoomed:?}");
}

#[test]
fn paint_layout_cache_does_not_prevent_geometry_from_shrinking_to_natural_width() {
    let hidden = HiddenCandidateLabel::new();
    let document = super::CandidateDocument {
        heading: "字碼：a".to_owned(),
        candidates: vec![super::CandidateEntry {
            index: 0,
            text: "甲".to_owned(),
            short_code: Some("a".to_owned()),
            pronunciation: None,
        }],
        ..super::CandidateDocument::default()
    };
    super::render::update_document(hidden.label, &document);
    let accessible_text = super::wide(&document.accessibility_text());
    assert!(super::set_label_text_if_changed(
        hidden.label,
        &accessible_text
    ));
    let device_context = unsafe { super::GetDC(hidden.label) };
    assert_ne!(device_context, 0);
    unsafe {
        super::SendMessageW(
            hidden.label,
            windows_sys::Win32::UI::WindowsAndMessaging::WM_PRINTCLIENT,
            device_context as _,
            windows_sys::Win32::UI::WindowsAndMessaging::PRF_CLIENT as _,
        );
        super::ReleaseDC(hidden.label, device_context);
    }

    let maximum_width = popup_geometry(DEFAULT_POPUP_WIDTH, DEFAULT_ZOOM_STEPS).label_width;
    let (natural_width, _) =
        super::render::measure_document(hidden.label, &document, maximum_width)
            .expect("the renderer should remeasure after painting at the initial child size");
    assert!(natural_width < maximum_width);
}

fn popup_matches(
    window: windows_sys::Win32::Foundation::HWND,
    geometry: super::PopupGeometry,
    position: Option<POINT>,
) -> bool {
    let mut rect: RECT = unsafe { zeroed() };
    if unsafe { super::GetWindowRect(window, &mut rect) } == 0 {
        return false;
    }
    let is_topmost = unsafe { super::GetWindowLongPtrW(window, super::GWL_EXSTYLE) }
        & super::WS_EX_TOPMOST as isize
        != 0;
    let size_matches = rect.right - rect.left == geometry.popup_width
        && rect.bottom - rect.top == geometry.popup_height;
    let position_matches =
        position.is_none_or(|position| rect.left == position.x && rect.top == position.y);
    let topmost_matches = position.is_none() || is_topmost;
    size_matches && position_matches && topmost_matches
}

#[test]
fn hidden_popup_uses_the_monitor_work_area_without_becoming_visible() {
    let initial_area = super::work_area_for_point(POINT { x: 0, y: 0 })
        .expect("nearest monitor should expose a valid work area");
    let edge_point = POINT {
        x: initial_area.right - 1,
        y: initial_area.bottom - 1,
    };
    let area = super::work_area_for_point(edge_point)
        .expect("monitor under the synthetic edge point should expose a work area");
    let geometry = super::cap_popup_geometry(placement_geometry(120, 70, 12, 18), area);
    let position = super::popup_position(edge_point, geometry, Some(area));
    let fixture = HiddenCandidateLabel::new();
    assert_eq!(
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(fixture.window) },
        0
    );

    assert_ne!(
        unsafe {
            super::SetWindowPos(
                fixture.window,
                0,
                position.x,
                position.y,
                geometry.popup_width,
                geometry.popup_height,
                super::SWP_NOACTIVATE | super::SWP_NOZORDER,
            )
        },
        0
    );
    assert_ne!(
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() },
        fixture.window,
        "hidden positioning must not activate the candidate window"
    );

    let mut rect: RECT = unsafe { zeroed() };
    assert_ne!(
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(fixture.window, &mut rect)
        },
        0
    );
    assert_eq!((rect.left, rect.top), (position.x, position.y));
    assert_eq!(
        (rect.right - rect.left, rect.bottom - rect.top),
        (geometry.popup_width, geometry.popup_height)
    );
    assert!(rect.left >= area.left && rect.top >= area.top);
    assert!(rect.right <= area.right && rect.bottom <= area.bottom);
    assert_eq!(
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(fixture.window) },
        0,
        "test positioning must leave the candidate window hidden"
    );
}

#[test]
fn default_candidate_font_changes_measured_height_with_zoom() {
    let hidden = HiddenCandidateLabel::new();
    let system_font = unsafe { GetStockObject(SYSTEM_FONT) as HFONT };
    hidden.set_font(system_font);
    let normal = selected_font_height(hidden.label);

    let measured_zoom_height = |steps| {
        let font = create_zoom_font(0, steps).expect("zoom font should be created");
        hidden.set_font(font);
        let height = selected_font_height(hidden.label);
        hidden.set_font(system_font);
        assert_ne!(unsafe { DeleteObject(font as HGDIOBJ) }, 0);
        height
    };
    let small = measured_zoom_height(MIN_ZOOM_STEPS);
    let large = measured_zoom_height(MAX_ZOOM_STEPS);
    assert!(
        small < normal && normal < large,
        "expected increasing line heights, got {small}, {normal}, {large}"
    );
}

#[test]
fn production_renderer_measures_literal_candidate_text_and_wraps_at_its_width_cap() {
    let popup = HiddenCandidateLabel::new();
    let make_document = |candidate: &str| super::CandidateDocument {
        heading: "字碼：ab".to_owned(),
        candidates: vec![super::CandidateEntry {
            index: 0,
            text: candidate.to_owned(),
            short_code: Some("ab && xyz".to_owned()),
            pronunciation: Some("ㄅ／ㄆ".to_owned()),
        }],
        ..super::CandidateDocument::default()
    };
    let document = make_document("甲乙");
    let natural = measure_candidate_document(&popup, &document, 1_000);
    assert_eq!(
        measure_candidate_document(&popup, &document, natural.0),
        natural
    );

    let cap = natural.0 - 1;
    let (width, height) = measure_candidate_document(&popup, &document, cap);
    assert_eq!(width, cap);
    assert!(height > natural.1);

    let with_ampersand = measure_candidate_document(&popup, &make_document("A&B"), 1_000);
    let without_ampersand = measure_candidate_document(&popup, &make_document("AB"), 1_000);
    assert!(
        with_ampersand.0 > without_ampersand.0,
        "candidate ampersands are literal text, not STATIC accelerator markers"
    );
}

#[test]
fn production_renderer_fits_single_and_six_candidate_documents() {
    let hidden = HiddenCandidateLabel::new();
    let maximum = popup_geometry(SHORT_POPUP_WIDTH, 15);

    let mut one_engine = candidate_engine(&["甲"], false);
    type_code(&mut one_engine, "a");
    let one_document = super::candidate_document(&one_engine, DisplayOptions::default());
    let one_size = measure_candidate_document(&hidden, &one_document, maximum.label_width);
    let one = super::fit_popup_geometry(maximum, one_size.0, one_size.1);
    assert!(one.popup_width < maximum.popup_width);
    assert!(one.popup_height < maximum.popup_height);

    let page_candidates = ["甲", "乙", "丙", "丁", "戊", "己", "庚"];
    let pinyin_source = "VERSION_0.01\na b z 6 3\nㄅ ㄆ ㄗ ˊ ˇ\na 甲 乙 丙 丁 戊 己 庚\n";
    let mut full_engine = candidate_engine_for_code("a", &page_candidates, Some(pinyin_source));
    type_code(&mut full_engine, "'a");
    assert_eq!(full_engine.process(Key::Space), Action::Updated);
    let full_document = super::candidate_document(
        &full_engine,
        DisplayOptions {
            show_short_code: true,
            show_pronunciation: true,
        },
    );
    assert_eq!(full_document.candidates.len(), 6);
    assert!(full_document.page.is_some());
    assert!(full_document.hint.is_some());
    let full_size = measure_candidate_document(&hidden, &full_document, maximum.label_width);
    let full = super::fit_popup_geometry(maximum, full_size.0, full_size.1);
    assert!(full.popup_width <= maximum.popup_width);
    assert!(full.popup_height > one.popup_height);
    assert!(
        full.label_height < maximum.label_height,
        "six rows and the hint should fit the existing safe height"
    );
}

#[test]
fn production_renderer_wraps_long_text_within_the_popup_work_area_cap() {
    let hidden = HiddenCandidateLabel::new();
    let maximum = popup_geometry(SHORT_POPUP_WIDTH, 15);
    let long_document = super::CandidateDocument {
        heading: "字碼：ab".to_owned(),
        candidates: vec![super::CandidateEntry {
            index: 0,
            text: "候選 ".repeat(300),
            short_code: Some("ab".to_owned()),
            pronunciation: Some("ㄅ／ㄆ".to_owned()),
        }],
        ..super::CandidateDocument::default()
    };
    let wrapped_size = measure_candidate_document(&hidden, &long_document, maximum.label_width);
    let natural_size =
        measure_candidate_document(&hidden, &long_document, maximum.label_width * 100);
    assert!(wrapped_size.1 > natural_size.1);
    let wrapped = super::fit_popup_geometry(maximum, wrapped_size.0, wrapped_size.1);
    assert_eq!(wrapped.popup_width, maximum.popup_width);
    assert_eq!(wrapped.popup_height, maximum.popup_height);
    assert_eq!(wrapped.label_height, maximum.label_height);
    assert!(
        super::render::measure_document(0, &long_document, maximum.label_width).is_none(),
        "a missing native label should report measurement failure for the safe-size fallback"
    );
}

#[test]
fn geometry_measurement_is_reused_only_for_the_same_render_inputs() {
    let label = 1 as windows_sys::Win32::Foundation::HWND;
    let font = 2 as HFONT;
    let maximum = popup_geometry(DEFAULT_POPUP_WIDTH, DEFAULT_ZOOM_STEPS);
    let work_area = Some(test_work_area(0, 0, 1920, 1080));
    let key = super::GeometryCacheKey {
        label,
        text: super::wide("字碼：a\r\n1. 啊").into_iter().collect(),
        maximum,
        work_area,
        font,
        dpi: (96, 96),
        document: None,
    };
    let mut cache = super::GeometryCache::default();
    let mut measurements = 0;
    let expected = super::fit_popup_geometry(maximum, 40, 30);

    assert_eq!(
        cache.get_or_measure(key.clone(), || {
            measurements += 1;
            Some(expected)
        }),
        Some(expected)
    );
    assert_eq!(
        cache.get_or_measure(key.clone(), || {
            measurements += 1;
            Some(maximum)
        }),
        Some(expected)
    );
    assert_eq!(measurements, 1, "identical refreshes should skip DrawTextW");

    let mut changed_keys = Vec::new();
    let mut changed = key.clone();
    changed.text = super::wide("字碼：ab");
    changed_keys.push(changed);
    let mut changed = key.clone();
    changed.maximum = popup_geometry(SHORT_POPUP_WIDTH, 15);
    changed_keys.push(changed);
    let mut changed = key.clone();
    changed.work_area = Some(test_work_area(0, 0, 1280, 720));
    changed_keys.push(changed);
    let mut changed = key.clone();
    changed.font = 3 as HFONT;
    changed_keys.push(changed);
    let mut changed = key.clone();
    changed.dpi = (144, 144);
    changed_keys.push(changed);
    let mut changed = key.clone();
    changed.document = Some(super::CandidateDocument {
        heading: "字碼：a".to_owned(),
        candidates: vec![super::CandidateEntry {
            index: 0,
            text: "啊".to_owned(),
            short_code: Some("a".to_owned()),
            pronunciation: None,
        }],
        ..super::CandidateDocument::default()
    });
    changed_keys.push(changed);

    for changed_key in changed_keys {
        cache.get_or_measure(changed_key, || {
            measurements += 1;
            Some(expected)
        });
    }
    assert_eq!(
        measurements, 7,
        "text, size, work area, font, DPI and structured rows must remeasure"
    );
}

#[test]
fn label_text_write_is_skipped_for_unchanged_owned_text() {
    let hidden = HiddenCandidateLabel::new();
    let initial = super::wide("字碼：a\r\n1. 啊");
    let updated = super::wide("字碼：ab\r\n1. 啊");

    assert!(super::set_label_text_if_changed(hidden.label, &initial));
    assert!(!super::set_label_text_if_changed(hidden.label, &initial));
    assert!(super::set_label_text_if_changed(hidden.label, &updated));

    let mut actual = vec![0; updated.len()];
    let copied = unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW(
            hidden.label,
            actual.as_mut_ptr(),
            actual.len() as i32,
        )
    };
    assert_eq!(copied as usize, updated.len() - 1);
    assert_eq!(&actual[..copied as usize], &updated[..updated.len() - 1]);
}

#[test]
fn native_label_resize_is_skipped_when_current_and_repaired_after_external_resize() {
    let hidden = HiddenCandidateLabel::new();
    let geometry = popup_geometry(DEFAULT_POPUP_WIDTH, DEFAULT_ZOOM_STEPS);

    assert!(!super::resize_label_for_geometry(
        hidden.window,
        hidden.label,
        geometry,
        None
    ));
    assert!(!super::resize_label_for_geometry(
        hidden.window,
        hidden.label,
        geometry,
        None
    ));

    assert_ne!(
        unsafe {
            super::SetWindowPos(
                hidden.label,
                0,
                geometry.inset + 8,
                geometry.inset + 4,
                geometry.label_width - 12,
                geometry.label_height - 10,
                super::SWP_NOACTIVATE | super::SWP_NOZORDER,
            )
        },
        0
    );
    assert!(super::resize_label_for_geometry(
        hidden.window,
        hidden.label,
        geometry,
        None
    ));
    assert!(super::label_rect_matches(
        hidden.window,
        hidden.label,
        geometry
    ));
    assert!(!super::resize_label_for_geometry(
        hidden.window,
        hidden.label,
        geometry,
        None
    ));
}

#[test]
fn typing_window_positions_defer_erasure_without_disabling_redraw() {
    use windows_sys::Win32::UI::Shell::{RemoveWindowSubclass, SetWindowSubclass};

    let hidden = HiddenCandidateLabel::new();
    let geometry = popup_geometry(DEFAULT_POPUP_WIDTH, DEFAULT_ZOOM_STEPS);
    let position = POINT { x: 40, y: 60 };
    WINDOWPOS_FLAGS.with(|flags| flags.set([0; 2]));

    assert_ne!(
        unsafe {
            super::SetWindowPos(
                hidden.label,
                0,
                geometry.inset + 8,
                geometry.inset + 4,
                geometry.label_width - 12,
                geometry.label_height - 10,
                super::SWP_NOACTIVATE | super::SWP_NOZORDER,
            )
        },
        0
    );
    assert_ne!(
        unsafe { SetWindowSubclass(hidden.label, Some(capture_windowpos_flags), 11, 11,) },
        0
    );
    assert!(super::resize_label_for_geometry(
        hidden.window,
        hidden.label,
        geometry,
        None
    ));
    unsafe { RemoveWindowSubclass(hidden.label, Some(capture_windowpos_flags), 11) };

    assert_ne!(
        unsafe { SetWindowSubclass(hidden.window, Some(capture_windowpos_flags), 12, 12,) },
        0
    );
    assert!(super::present_popup_if_needed(
        hidden.window,
        Some(position),
        geometry,
        None
    ));
    unsafe { RemoveWindowSubclass(hidden.window, Some(capture_windowpos_flags), 12) };

    let [child_flags, popup_flags] = WINDOWPOS_FLAGS.with(|flags| flags.get());
    let defer_erasure = windows_sys::Win32::UI::WindowsAndMessaging::SWP_DEFERERASE;
    let no_redraw = windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOREDRAW;
    for (name, flags) in [("child", child_flags), ("popup", popup_flags)] {
        assert_ne!(
            flags & defer_erasure,
            0,
            "{name} SetWindowPos should defer erasure"
        );
        assert_eq!(
            flags & no_redraw,
            0,
            "{name} SetWindowPos should keep ordinary redraw enabled"
        );
    }
    assert_ne!(child_flags & super::SWP_NOACTIVATE, 0);
    assert_ne!(child_flags & super::SWP_NOZORDER, 0);
    assert_ne!(popup_flags & super::SWP_NOACTIVATE, 0);
}

#[test]
fn native_popup_presentation_is_skipped_when_current_and_repairs_external_changes() {
    let hidden = HiddenCandidateLabel::new();
    let geometry = popup_geometry(DEFAULT_POPUP_WIDTH, DEFAULT_ZOOM_STEPS);
    let position = POINT { x: 40, y: 60 };

    assert!(super::present_popup_if_needed(
        hidden.window,
        Some(position),
        geometry,
        None
    ));
    assert_eq!(
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hidden.window) },
        1
    );
    assert!(!super::present_popup_if_needed(
        hidden.window,
        Some(position),
        geometry,
        None
    ));
    assert!(popup_matches(hidden.window, geometry, Some(position)));

    assert_ne!(
        unsafe {
            super::SetWindowPos(
                hidden.window,
                0,
                position.x + 10,
                position.y + 10,
                geometry.popup_width,
                geometry.popup_height,
                super::SWP_NOACTIVATE | super::SWP_NOZORDER,
            )
        },
        0
    );
    assert!(!popup_matches(hidden.window, geometry, Some(position)));
    assert!(super::present_popup_if_needed(
        hidden.window,
        Some(position),
        geometry,
        None
    ));
    assert!(popup_matches(hidden.window, geometry, Some(position)));

    assert_ne!(
        unsafe {
            super::SetWindowPos(
                hidden.window,
                0,
                position.x,
                position.y,
                geometry.popup_width - 20,
                geometry.popup_height - 15,
                super::SWP_NOACTIVATE | super::SWP_NOZORDER,
            )
        },
        0
    );
    assert!(super::present_popup_if_needed(
        hidden.window,
        Some(position),
        geometry,
        None
    ));
    assert!(popup_matches(hidden.window, geometry, Some(position)));
}

#[test]
fn hidden_and_visible_popup_refreshes_only_call_show_on_state_changes() {
    let hidden = HiddenCandidateLabel::new();

    assert_eq!(
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hidden.window) },
        0
    );
    assert!(!super::set_popup_visibility_if_needed(hidden.window, false));
    assert!(super::set_popup_visibility_if_needed(hidden.window, true));
    assert_eq!(
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hidden.window) },
        1
    );
    assert!(!super::set_popup_visibility_if_needed(hidden.window, true));
    assert!(super::set_popup_visibility_if_needed(hidden.window, false));
    assert_eq!(
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hidden.window) },
        0
    );
    assert!(!super::set_popup_visibility_if_needed(hidden.window, false));
}

#[test]
fn cached_fit_remeasures_after_the_native_label_font_changes() {
    let hidden = HiddenCandidateLabel::new();
    let document = super::CandidateDocument {
        heading: "字碼：ab".to_owned(),
        candidates: vec![super::CandidateEntry {
            index: 0,
            text: "MMMM ".repeat(24),
            short_code: Some("abcd".to_owned()),
            pronunciation: Some("ㄅ／ㄆ".to_owned()),
        }],
        ..super::CandidateDocument::default()
    };
    let text = super::wide(&document.accessibility_text());
    super::render::update_document(hidden.label, &document);
    let maximum = popup_geometry(SHORT_POPUP_WIDTH, 15);
    let area = Some(test_work_area(0, 0, 1920, 1080));

    hidden.set_font(hidden.base_font);
    let base =
        super::fit_document_geometry_for_refresh(hidden.label, &text, &document, maximum, area);
    hidden.set_font(hidden.zoom_font);
    let zoomed =
        super::fit_document_geometry_for_refresh(hidden.label, &text, &document, maximum, area);

    assert!(
        zoomed.popup_height > base.popup_height,
        "base={base:?}, zoom={zoomed:?}"
    );
}

#[test]
fn first_popup_presentation_positions_and_shows_without_activation() {
    let hidden = HiddenCandidateLabel::new();
    let geometry = popup_geometry(DEFAULT_POPUP_WIDTH, DEFAULT_ZOOM_STEPS);
    let position = POINT { x: 40, y: 60 };

    assert_eq!(
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hidden.window) },
        0
    );

    assert!(super::present_popup_if_needed(
        hidden.window,
        Some(position),
        geometry,
        None
    ));

    assert_eq!(
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hidden.window) },
        1,
        "first presentation should show the popup as part of positioning"
    );
    assert_ne!(
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() },
        hidden.window,
        "first presentation must not activate the candidate window"
    );
    assert_ne!(
        unsafe { super::GetWindowLongPtrW(hidden.window, super::GWL_EXSTYLE) }
            & super::WS_EX_TOPMOST as isize,
        0,
        "cursor-target presentation should keep the popup topmost"
    );

    let mut rect: RECT = unsafe { zeroed() };
    assert_ne!(unsafe { super::GetWindowRect(hidden.window, &mut rect) }, 0);
    assert_eq!((rect.left, rect.top), (position.x, position.y));
    assert_eq!(
        (rect.right - rect.left, rect.bottom - rect.top),
        (geometry.popup_width, geometry.popup_height)
    );
}

#[test]
fn popup_presentation_without_cursor_preserves_position_and_z_order() {
    let hidden = HiddenCandidateLabel::new();
    let geometry = popup_geometry(DEFAULT_POPUP_WIDTH, DEFAULT_ZOOM_STEPS);
    let position = POINT { x: 90, y: 120 };

    assert_ne!(
        unsafe {
            super::SetWindowPos(
                hidden.window,
                windows_sys::Win32::UI::WindowsAndMessaging::HWND_NOTOPMOST,
                position.x,
                position.y,
                geometry.popup_width,
                geometry.popup_height,
                super::SWP_NOACTIVATE | super::SWP_NOOWNERZORDER,
            )
        },
        0
    );
    assert_eq!(
        unsafe { super::GetWindowLongPtrW(hidden.window, super::GWL_EXSTYLE) }
            & super::WS_EX_TOPMOST as isize,
        0
    );

    assert!(super::present_popup_if_needed(
        hidden.window,
        None,
        geometry,
        None
    ));

    assert_eq!(
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hidden.window) },
        1
    );
    assert!(popup_matches(hidden.window, geometry, None));
    let mut rect: RECT = unsafe { zeroed() };
    assert_ne!(unsafe { super::GetWindowRect(hidden.window, &mut rect) }, 0);
    assert_eq!((rect.left, rect.top), (position.x, position.y));
    assert_eq!(
        unsafe { super::GetWindowLongPtrW(hidden.window, super::GWL_EXSTYLE) }
            & super::WS_EX_TOPMOST as isize,
        0,
        "presentation without a cursor target must preserve the current Z order"
    );
    assert_ne!(
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() },
        hidden.window,
        "presentation without a cursor target must not activate the popup"
    );
    assert!(super::present_popup_if_needed(
        hidden.window,
        Some(position),
        geometry,
        None
    ));
    assert_ne!(
        unsafe { super::GetWindowLongPtrW(hidden.window, super::GWL_EXSTYLE) }
            & super::WS_EX_TOPMOST as isize,
        0,
        "a later cursor target should restore topmost status"
    );
}
