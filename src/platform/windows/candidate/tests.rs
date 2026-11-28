use std::mem::{size_of, zeroed};

use super::{
    DEFAULT_POPUP_WIDTH, DEFAULT_ZOOM_STEPS, DeleteObject, GetObjectW, GetStockObject, HFONT,
    HGDIOBJ, LOGFONTW, LONG_POPUP_WIDTH, MAX_ZOOM_STEPS, MIN_ZOOM_STEPS, SHORT_POPUP_WIDTH,
    SYSTEM_FONT, candidate_width_for_command, composition_lines, create_zoom_font,
    format_candidate_row, popup_geometry, scaled_font_dimensions, zoom_steps_after_command,
};
use liuflow::core::{
    dictionary::Dictionary,
    engine::{Action, Command, Engine, Key},
    pinyin::PinyinDictionary,
};

const PINYIN_SOURCE: &str = "VERSION_0.01\n\
a b z 6 3\n\
ㄅ ㄆ ㄗ ˊ ˇ\n\
a 甲 乙 丙 丁 戊 己 庚 辛\n\
b 壬 甲 癸\n\
z6 之 注音\n";

fn candidate_engine(candidates: &[&str], with_pinyin: bool) -> Engine {
    let dictionary = Dictionary::from_json_str(
        &serde_json::json!({ "chardefs": { "a": candidates } }).to_string(),
    )
    .expect("test dictionary should load");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);
    if with_pinyin {
        engine.set_pinyin_dictionary(Some(
            PinyinDictionary::from_text(PINYIN_SOURCE).expect("test pinyin data should load"),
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

    let lines = composition_lines(&engine);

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

    let lines = composition_lines(&engine);

    assert_eq!(lines[0], "同音：'a");
    assert!(lines.iter().any(|line| line.contains("pinyi.txt")));
    assert!(lines.iter().any(|line| line.contains("Esc 取消")));
    assert!(!lines.iter().any(|line| line.contains("Enter")));
}

#[test]
fn missing_pinyin_zhuyin_query_explains_file_without_tone_or_raw_submit_hint() {
    let mut engine = candidate_engine(&[], false);
    type_code(&mut engine, "';z");

    let lines = composition_lines(&engine);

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

    let seed_lines = composition_lines(&engine);
    assert_eq!(seed_lines[0], "同音：'a");
    assert!(seed_lines.iter().any(|line| line == "0. 甲  簡:a"));
    assert!(
        seed_lines
            .iter()
            .any(|line| line.contains("空白查詢／翻頁"))
    );

    assert_eq!(engine.process(Key::Space), Action::Updated);
    let expanded_lines = composition_lines(&engine);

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

    let composing_lines = composition_lines(&engine);
    assert_eq!(composing_lines[0], "注音：ㄗ");
    assert!(composing_lines.iter().any(|line| line.contains("聲調")));
    assert!(composing_lines.iter().any(|line| line.contains("空白")));
    assert!(!composing_lines.iter().any(|line| line.contains("Enter")));

    assert_eq!(engine.process(Key::Character('6')), Action::Updated);
    let candidate_lines = composition_lines(&engine);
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

    let lines = composition_lines(&engine);

    assert_eq!(lines[0], "字碼：,,,");
    assert!(lines.iter().any(|line| line.contains("保留命令")));
    assert!(lines.iter().any(|line| line.contains("Esc 取消")));
    assert!(!lines.iter().any(|line| line.contains("Enter")));
}
