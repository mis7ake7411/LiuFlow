use liuflow::core::{
    engine::{Mode, OutputScript},
    settings::{ModeSwitchKey, Settings},
};

#[test]
fn missing_optional_fields_use_the_documented_defaults() {
    let settings = Settings::from_json_str(r#"{"version":1}"#)
        .expect("version-only settings should load with defaults");

    assert_eq!(settings, Settings::default());
    assert_eq!(settings.startup_mode, Mode::Chinese);
    assert_eq!(settings.output_script, OutputScript::Traditional);
    assert!(!settings.mixed_input);
    assert!(!settings.compatibility_input);
    assert_eq!(settings.mode_switch, ModeSwitchKey::ShiftTap);
    assert_eq!(settings.candidate_width, 380);
    assert_eq!(settings.candidate_zoom_steps, 10);
    assert!(settings.show_short_code);
    assert!(!settings.show_pronunciation);
    assert!(settings.allow_width_switch);
    assert_eq!(settings.candidate_opacity_percent, 100);
    assert!(!settings.typing_sound_enabled);
    assert!(
        settings
            .to_json_string()
            .expect("default settings should serialize")
            .contains("\"compatibility_input\": false")
    );
    assert_eq!(settings.typing_sound_volume_percent, 30);
    assert!(settings.excluded_process_patterns.is_empty());
    assert!(settings.excluded_window_title_patterns.is_empty());
}

#[test]
fn compatibility_input_preference_round_trips() {
    let settings = Settings::from_json_str(r#"{"version":1,"compatibility_input":true}"#)
        .expect("the compatibility preference should load");
    let json = settings
        .to_json_string()
        .expect("the compatibility preference should serialize");

    assert!(json.contains("\"compatibility_input\": true"));
    assert_eq!(Settings::from_json_str(&json).unwrap(), settings);
}

#[test]
fn compatibility_input_preference_requires_a_boolean() {
    for value in ["null", "0", "\"true\""] {
        let json = format!(r#"{{"version":1,"compatibility_input":{value}}}"#);
        let error = Settings::from_json_str(&json).unwrap_err();

        assert_eq!(error.field(), "compatibility_input", "input: {json}");
        assert!(error.reason().contains("boolean"), "input: {json}");
    }
}

#[test]
fn all_nondefault_values_round_trip_as_stable_pretty_json() {
    let settings = Settings {
        startup_mode: Mode::English,
        output_script: OutputScript::Simplified,
        mixed_input: true,
        compatibility_input: true,
        mode_switch: ModeSwitchKey::CtrlSpace,
        candidate_width: 500,
        candidate_zoom_steps: 30,
        show_short_code: false,
        show_pronunciation: true,
        allow_width_switch: false,
        candidate_opacity_percent: 30,
        typing_sound_enabled: true,
        typing_sound_volume_percent: 70,
        excluded_process_patterns: vec![r#"  C:\測試\"我的程式"\client.exe  "#.to_owned()],
        excluded_window_title_patterns: vec!["Support - Chrome 遠端桌面".to_owned()],
    };

    let json = settings
        .to_json_string()
        .expect("valid settings should serialize");

    assert_eq!(
        json,
        concat!(
            "{\n",
            "  \"version\": 1,\n",
            "  \"startup_mode\": \"english\",\n",
            "  \"output_script\": \"simplified\",\n",
            "  \"mixed_input\": true,\n",
            "  \"compatibility_input\": true,\n",
            "  \"mode_switch\": \"ctrl_space\",\n",
            "  \"candidate_width\": 500,\n",
            "  \"candidate_zoom_steps\": 30,\n",
            "  \"show_short_code\": false,\n",
            "  \"show_pronunciation\": true,\n",
            "  \"allow_width_switch\": false,\n",
            "  \"candidate_opacity_percent\": 30,\n",
            "  \"typing_sound_enabled\": true,\n",
            "  \"typing_sound_volume_percent\": 70,\n",
            "  \"excluded_process_patterns\": [\"  C:\\\\測試\\\\\\\"我的程式\\\"\\\\client.exe  \"],\n",
            "  \"excluded_window_title_patterns\": [\"Support - Chrome 遠端桌面\"]\n",
            "}"
        )
    );
    assert_eq!(Settings::from_json_str(&json).unwrap(), settings);
}

#[test]
fn excluded_patterns_require_an_array_of_strings() {
    for (field, value) in [
        ("excluded_process_patterns", "null"),
        ("excluded_process_patterns", "{}"),
        ("excluded_process_patterns", "[\"app.exe\",1]"),
        ("excluded_window_title_patterns", "null"),
        ("excluded_window_title_patterns", "{}"),
        ("excluded_window_title_patterns", "[\"title\",1]"),
    ] {
        let json = format!(r#"{{"version":1,"{field}":{value}}}"#);
        let error = Settings::from_json_str(&json).unwrap_err();
        assert_eq!(error.field(), field, "input: {json}");
        assert!(!error.reason().is_empty(), "input: {json}");
    }
}

#[test]
fn excluded_patterns_round_trip_without_normalizing_original_values() {
    let json = r#"{"version":1,"excluded_process_patterns":["  \u6e2c\u8a66\\\"App\"\\client.exe  ","", "  "],"excluded_window_title_patterns":["  \u652f\u63f4 \"My Window\"  ","", "  "]}"#;
    let settings = Settings::from_json_str(json).unwrap();

    assert_eq!(
        settings.excluded_process_patterns,
        [r#"  測試\"App"\client.exe  "#, "", "  "]
    );
    assert_eq!(
        settings.excluded_window_title_patterns,
        [r#"  支援 "My Window"  "#, "", "  "]
    );
    let serialized = settings.to_json_string().unwrap();
    assert_eq!(Settings::from_json_str(&serialized).unwrap(), settings);
}

#[test]
fn malformed_json_and_nonobject_documents_report_useful_errors() {
    let malformed = Settings::from_json_str("{").unwrap_err();
    assert_eq!(malformed.field(), "json");
    assert!(!malformed.reason().is_empty());

    let nonobject = Settings::from_json_str("[]").unwrap_err();
    assert_eq!(nonobject.field(), "settings");
    assert!(!nonobject.reason().is_empty());
}

#[test]
fn version_is_required_and_future_versions_are_rejected() {
    let missing = Settings::from_json_str(r#"{"mixed_input":true}"#).unwrap_err();
    assert_eq!(missing.field(), "version");
    assert!(!missing.reason().is_empty());

    let unsupported = Settings::from_json_str(r#"{"version":2}"#).unwrap_err();
    assert_eq!(unsupported.field(), "version");
    assert!(unsupported.reason().contains('2'));

    let noninteger = Settings::from_json_str(r#"{"version":1.0}"#).unwrap_err();
    assert_eq!(noninteger.field(), "version");
}

#[test]
fn unknown_keys_and_invalid_scalar_values_are_rejected_with_field_context() {
    let unknown = Settings::from_json_str(r#"{"version":1,"enabled":true}"#).unwrap_err();
    assert_eq!(unknown.field(), "enabled");
    assert!(unknown.reason().contains("unknown"));

    for (json, expected_field) in [
        (r#"{"version":1,"startup_mode":1}"#, "startup_mode"),
        (r#"{"version":1,"output_script":false}"#, "output_script"),
        (r#"{"version":1,"mixed_input":"yes"}"#, "mixed_input"),
        (r#"{"version":1,"mode_switch":"alt"}"#, "mode_switch"),
        (
            r#"{"version":1,"candidate_width":380.0}"#,
            "candidate_width",
        ),
        (
            r#"{"version":1,"candidate_zoom_steps":"10"}"#,
            "candidate_zoom_steps",
        ),
        (r#"{"version":1,"show_short_code":null}"#, "show_short_code"),
        (
            r#"{"version":1,"show_pronunciation":0}"#,
            "show_pronunciation",
        ),
        (
            r#"{"version":1,"allow_width_switch":"false"}"#,
            "allow_width_switch",
        ),
        (
            r#"{"version":1,"candidate_opacity_percent":"30"}"#,
            "candidate_opacity_percent",
        ),
        (
            r#"{"version":1,"candidate_opacity_percent":30.0}"#,
            "candidate_opacity_percent",
        ),
        (
            r#"{"version":1,"candidate_opacity_percent":null}"#,
            "candidate_opacity_percent",
        ),
        (
            r#"{"version":1,"typing_sound_enabled":"true"}"#,
            "typing_sound_enabled",
        ),
        (
            r#"{"version":1,"typing_sound_enabled":null}"#,
            "typing_sound_enabled",
        ),
        (
            r#"{"version":1,"typing_sound_volume_percent":"70"}"#,
            "typing_sound_volume_percent",
        ),
        (
            r#"{"version":1,"typing_sound_volume_percent":70.0}"#,
            "typing_sound_volume_percent",
        ),
        (
            r#"{"version":1,"typing_sound_volume_percent":null}"#,
            "typing_sound_volume_percent",
        ),
    ] {
        let error = Settings::from_json_str(json).unwrap_err();
        assert_eq!(error.field(), expected_field, "input: {json}");
        assert!(!error.reason().is_empty(), "input: {json}");
    }
}

#[test]
fn allowed_candidate_widths_and_inclusive_zoom_bounds_are_accepted() {
    for width in [320, 380, 500] {
        let json = format!(r#"{{"version":1,"candidate_width":{width}}}"#);
        assert_eq!(
            Settings::from_json_str(&json).unwrap().candidate_width,
            width
        );
    }

    for zoom in [3, 30] {
        let json = format!(r#"{{"version":1,"candidate_zoom_steps":{zoom}}}"#);
        assert_eq!(
            Settings::from_json_str(&json).unwrap().candidate_zoom_steps,
            zoom
        );
    }
}

#[test]
fn widths_and_zoom_outside_allowed_ranges_are_rejected() {
    for (json, field) in [
        (r#"{"version":1,"candidate_width":319}"#, "candidate_width"),
        (r#"{"version":1,"candidate_width":381}"#, "candidate_width"),
        (
            r#"{"version":1,"candidate_zoom_steps":2}"#,
            "candidate_zoom_steps",
        ),
        (
            r#"{"version":1,"candidate_zoom_steps":31}"#,
            "candidate_zoom_steps",
        ),
    ] {
        let error = Settings::from_json_str(json).unwrap_err();
        assert_eq!(error.field(), field, "input: {json}");
        assert!(!error.reason().is_empty(), "input: {json}");
    }
}

#[test]
fn candidate_opacity_accepts_every_ten_percent_step_from_zero_to_one_hundred() {
    for opacity in (0..=100).step_by(10) {
        let json = format!(r#"{{"version":1,"candidate_opacity_percent":{opacity}}}"#);
        assert_eq!(
            Settings::from_json_str(&json)
                .unwrap()
                .candidate_opacity_percent,
            opacity
        );
    }
}

#[test]
fn candidate_opacity_rejects_out_of_range_and_non_ten_percent_values() {
    for opacity in [-10, 1, 99, 110] {
        let json = format!(r#"{{"version":1,"candidate_opacity_percent":{opacity}}}"#);
        let error = Settings::from_json_str(&json).unwrap_err();
        assert_eq!(error.field(), "candidate_opacity_percent", "input: {json}");
        assert!(!error.reason().is_empty(), "input: {json}");
    }
}

#[test]
fn serialization_validates_public_field_values_before_round_trip() {
    let invalid_width = Settings {
        candidate_width: 379,
        ..Settings::default()
    };
    assert_eq!(
        invalid_width.validate().unwrap_err().field(),
        "candidate_width"
    );
    assert_eq!(
        invalid_width.to_json_string().unwrap_err().field(),
        "candidate_width"
    );

    let invalid_zoom = Settings {
        candidate_zoom_steps: 31,
        ..Settings::default()
    };
    assert_eq!(
        invalid_zoom.validate().unwrap_err().field(),
        "candidate_zoom_steps"
    );
    assert_eq!(
        invalid_zoom.to_json_string().unwrap_err().field(),
        "candidate_zoom_steps"
    );
}

#[test]
fn candidate_opacity_validation_and_serialization_reject_invalid_public_values() {
    for opacity in [-10, 1, 99, 110] {
        let settings = Settings {
            candidate_opacity_percent: opacity,
            ..Settings::default()
        };
        assert_eq!(
            settings.validate().unwrap_err().field(),
            "candidate_opacity_percent",
            "opacity: {opacity}"
        );
        assert_eq!(
            settings.to_json_string().unwrap_err().field(),
            "candidate_opacity_percent",
            "opacity: {opacity}"
        );
    }
}

#[test]
fn typing_sound_volume_accepts_every_ten_percent_step_from_zero_to_one_hundred() {
    for volume in (0..=100).step_by(10) {
        let json = format!(r#"{{"version":1,"typing_sound_volume_percent":{volume}}}"#);
        assert_eq!(
            Settings::from_json_str(&json)
                .unwrap()
                .typing_sound_volume_percent,
            volume
        );
    }
}

#[test]
fn typing_sound_volume_rejects_out_of_range_and_non_ten_percent_values() {
    for volume in [-10, 1, 99, 110] {
        let json = format!(r#"{{"version":1,"typing_sound_volume_percent":{volume}}}"#);
        let error = Settings::from_json_str(&json).unwrap_err();
        assert_eq!(
            error.field(),
            "typing_sound_volume_percent",
            "input: {json}"
        );
        assert!(!error.reason().is_empty(), "input: {json}");
    }
}

#[test]
fn typing_sound_volume_validation_and_serialization_reject_invalid_public_values() {
    for volume in [-10, 1, 99, 110] {
        let settings = Settings {
            typing_sound_volume_percent: volume,
            ..Settings::default()
        };
        assert_eq!(
            settings.validate().unwrap_err().field(),
            "typing_sound_volume_percent",
            "volume: {volume}"
        );
        assert_eq!(
            settings.to_json_string().unwrap_err().field(),
            "typing_sound_volume_percent",
            "volume: {volume}"
        );
    }
}
