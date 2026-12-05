use liuflow::core::{
    dictionary::Dictionary,
    engine::{Action, Command, Engine, Key, Mode, OutputScript},
    pinyin::PinyinDictionary,
};

fn engine() -> Engine {
    let dictionary = Dictionary::from_json_str(
        r#"{"chardefs":{"a":["alpha"],"ab":["first","second"],"abc":["third"]}}"#,
    )
    .expect("test dictionary should load");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);
    engine
}

fn engine_with_candidates(count: usize) -> Engine {
    let candidates = (0..count)
        .map(|index| format!("candidate-{index}"))
        .collect::<Vec<_>>();
    let dictionary = Dictionary::from_json_str(
        &serde_json::json!({ "chardefs": { "a": candidates } }).to_string(),
    )
    .expect("test dictionary should load");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);
    engine
}

fn pinyin_dictionary() -> PinyinDictionary {
    let source = "VERSION_0.01\nz o 6 2 j 4 - 3 a b q u 8\nㄗ ㄛ ˊ ㄉ ㄧ ˋ ㄦ ˇ ㄅ ㄆ ㄍ ㄨ ㄚ\nzo6 肥\nzo 無調\n2jo4 對\n-3 爾\nzj86 候選\nqj86 新候選\na 甲 乙 丙 丁 戊 己 庚 辛\nb 壬 甲 癸\n";
    PinyinDictionary::from_text(source).expect("test pinyin dictionary should load")
}

fn engine_with_pinyin() -> Engine {
    let dictionary = Dictionary::from_json_str(
        r#"{"chardefs":{"a":["甲","乙","丙","丁","戊","己","庚"],"b":["乙"]}}"#,
    )
    .expect("test dictionary should load");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);
    engine.set_pinyin_dictionary(Some(pinyin_dictionary()));
    engine
}

#[test]
fn disabled_engine_passes_keys_to_the_host() {
    let mut engine = engine();
    engine.set_enabled(false);

    assert_eq!(engine.process(Key::Character('a')), Action::PassThrough);
    assert_eq!(engine.code(), None);
}

#[test]
fn space_commits_only_the_first_candidate_and_clears_the_code() {
    let mut engine = engine();
    assert_eq!(engine.process(Key::Character('a')), Action::Updated);
    assert_eq!(engine.process(Key::Character('b')), Action::Updated);
    assert_eq!(engine.candidates().map(|c| c.len()), Some(2));

    assert_eq!(
        engine.process(Key::Space),
        Action::Commit("first".to_owned())
    );
    assert_eq!(engine.code(), None);
}

#[test]
fn candidate_commits_use_the_selected_output_script_and_keep_dictionary_text() {
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"a":["對不對","後來"]}}"#)
        .expect("test dictionary should load");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);
    engine.set_output_script(OutputScript::Simplified);

    assert_eq!(engine.process(Key::Character('a')), Action::Updated);
    assert_eq!(engine.candidates().unwrap(), ["對不對", "後來"]);

    let queued_commit = engine.process(Key::Space);
    assert_eq!(queued_commit, Action::Commit("对不对".to_owned()));

    engine.set_output_script(OutputScript::Traditional);
    assert_eq!(queued_commit, Action::Commit("对不对".to_owned()));
    assert_eq!(engine.process(Key::Character('a')), Action::Updated);
    assert_eq!(
        engine.process(Key::Space),
        Action::Commit("對不對".to_owned())
    );
}

#[test]
fn numbered_selection_on_a_later_page_converts_only_the_selected_candidate() {
    let mut candidates = (0..6)
        .map(|index| format!("candidate-{index}"))
        .collect::<Vec<_>>();
    candidates.push("後來".to_owned());
    let dictionary = Dictionary::from_json_str(
        &serde_json::json!({ "chardefs": { "a": candidates } }).to_string(),
    )
    .expect("test dictionary should load");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);
    engine.set_output_script(OutputScript::Simplified);

    assert_eq!(engine.process(Key::Character('a')), Action::Updated);
    assert_eq!(engine.process(Key::NextPage), Action::Updated);
    assert_eq!(engine.visible_candidates().unwrap(), ["後來"]);
    assert_eq!(
        engine.process(Key::Digit(0)),
        Action::Commit("后来".to_owned())
    );
}

#[test]
fn simplified_output_keeps_raw_ascii_enter_commits_unchanged() {
    let mut engine = engine();
    engine.set_mixed_input(true);
    engine.set_output_script(OutputScript::Simplified);

    for character in "Cache,.;don't".chars() {
        assert_eq!(engine.process(Key::Character(character)), Action::Updated);
    }

    assert_eq!(
        engine.process(Key::Enter),
        Action::Commit("Cache,.;don't".to_owned())
    );
}

#[test]
fn period_is_part_of_the_code_and_space_commits_its_first_candidate() {
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"s.":["punctuation"]}}"#)
        .expect("test dictionary should load");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);

    assert_eq!(engine.process(Key::Character('s')), Action::Updated);
    assert_eq!(engine.process(Key::Character('.')), Action::Updated);
    assert_eq!(engine.code(), Some("s."));
    assert_eq!(engine.candidates().map(|c| c.len()), Some(1));
    assert_eq!(
        engine.process(Key::Space),
        Action::Commit("punctuation".to_owned())
    );
}

#[test]
fn chinese_mode_accepts_the_supported_raw_ascii_punctuation() {
    let mut engine = engine();

    for character in ",.;'".chars() {
        assert_eq!(engine.process(Key::Character(character)), Action::Updated);
    }
    assert_eq!(engine.code(), Some(",.;'"));
    assert_eq!(
        engine.process(Key::Enter),
        Action::Commit(",.;'".to_owned())
    );
}

#[test]
fn mixed_raw_text_keeps_punctuation_case_and_can_be_edited_before_one_commit() {
    let mut engine = engine();
    engine.set_mixed_input(true);

    for character in "Cache,.;don'X".chars() {
        assert_eq!(engine.process(Key::Character(character)), Action::Updated);
    }
    assert_eq!(engine.process(Key::Backspace), Action::Updated);
    assert_eq!(engine.process(Key::Character('t')), Action::Updated);
    assert_eq!(engine.code(), Some("Cache,.;don't"));

    assert_eq!(
        engine.process(Key::Enter),
        Action::Commit("Cache,.;don't".to_owned())
    );
    assert_eq!(engine.process(Key::Enter), Action::PassThrough);
    assert_eq!(engine.code(), None);
}

#[test]
fn comma_commands_dispatch_on_the_final_character_and_clear_composition() {
    for (input, expected_command) in [
        (",,,VERSION", Command::About),
        (",,,DeBuG", Command::ToggleDiagnostics),
        (",,,s", Command::ShortWindow),
        (",,,S", Command::ShortWindow),
        (",,,l", Command::LongWindow),
        (",,,L", Command::LongWindow),
    ] {
        let mut engine = engine();
        let characters = input.chars().collect::<Vec<_>>();

        for (index, character) in characters.iter().enumerate() {
            let action = engine.process(Key::Character(*character));
            if index + 1 == characters.len() {
                assert_eq!(action, Action::Command(expected_command), "{input}");
            } else {
                assert_eq!(action, Action::Updated, "{input}");
            }
        }

        assert_eq!(engine.code(), None, "{input}");
        assert_eq!(engine.candidate_page_info(), (0, 0), "{input}");
    }
}

#[test]
fn compatibility_input_command_dispatches_on_final_character_and_clears_composition() {
    let mut engine = engine();
    let input = ",,,adapt";

    for (index, character) in input.chars().enumerate() {
        let action = engine.process(Key::Character(character));
        if index + 1 == input.len() {
            assert_eq!(
                action,
                Action::Command(Command::ToggleCompatibilityInput),
                "{input}"
            );
        } else {
            assert_eq!(action, Action::Updated, "{input} at {index}");
        }
    }

    assert_eq!(engine.code(), None);
}

#[test]
fn custom_dictionary_command_dispatches_on_the_final_character_without_committing_raw_code() {
    let mut engine = engine();
    let input = ",,,bOx";
    let characters = input.chars().collect::<Vec<_>>();

    for (index, character) in characters.iter().enumerate() {
        let action = engine.process(Key::Character(*character));
        assert!(!matches!(action, Action::Commit(_)), "{input}");
        if index + 1 == characters.len() {
            assert_eq!(
                action,
                Action::Command(Command::OpenCustomDictionary),
                "{input}"
            );
        } else {
            assert_eq!(action, Action::Updated, "{input}");
        }
    }

    assert_eq!(engine.code(), None);
    assert_eq!(engine.candidate_page_info(), (0, 0));
}

#[test]
fn custom_dictionary_command_requires_enabled_chinese_mode() {
    for (enabled, chinese_mode) in [(false, true), (true, false)] {
        let mut engine = engine();
        engine.set_enabled(enabled);
        if !chinese_mode {
            engine.toggle_mode();
        }

        for character in ",,,box".chars() {
            assert_eq!(
                engine.process(Key::Character(character)),
                Action::PassThrough
            );
        }
        assert_eq!(engine.code(), None);
    }
}

#[test]
fn output_script_commands_are_case_insensitive_and_change_the_active_script() {
    for (input, expected_command, initial_script, expected_script) in [
        (
            ",,,c",
            Command::SimplifiedOutput,
            OutputScript::Traditional,
            OutputScript::Simplified,
        ),
        (
            ",,,C",
            Command::SimplifiedOutput,
            OutputScript::Traditional,
            OutputScript::Simplified,
        ),
        (
            ",,,t",
            Command::TraditionalOutput,
            OutputScript::Simplified,
            OutputScript::Traditional,
        ),
        (
            ",,,T",
            Command::TraditionalOutput,
            OutputScript::Simplified,
            OutputScript::Traditional,
        ),
    ] {
        let mut engine = engine();
        engine.set_output_script(initial_script);
        let characters = input.chars().collect::<Vec<_>>();

        for (index, character) in characters.iter().enumerate() {
            let action = engine.process(Key::Character(*character));
            if index + 1 == characters.len() {
                assert_eq!(action, Action::Command(expected_command), "{input}");
                assert_eq!(engine.output_script(), expected_script, "{input}");
            } else {
                assert_eq!(action, Action::Updated, "{input}");
            }
        }

        assert_eq!(engine.code(), None, "{input}");
        assert_eq!(engine.candidate_page_info(), (0, 0), "{input}");
    }
}

#[test]
fn long_window_alias_still_dispatches_before_lock_suffix_and_buffers_ock() {
    for (input, expected_suffix) in [(",,,lock", "ock"), (",,,LOCK", "OCK"), (",,,LoCk", "oCk")] {
        let mut engine = engine();

        for (index, character) in input.chars().enumerate() {
            let action = engine.process(Key::Character(character));
            if index == 3 {
                assert_eq!(action, Action::Command(Command::LongWindow), "{input}");
            } else {
                assert_eq!(action, Action::Updated, "{input}");
            }
        }

        assert_eq!(engine.code(), Some(expected_suffix), "{input}");
    }
}

#[test]
fn comma_zoom_commands_dispatch_on_plus_or_minus_and_clear_composition() {
    for (final_key, expected_command) in [
        (Key::Character('+'), Command::IncreaseZoom),
        (Key::Character('-'), Command::DecreaseZoom),
    ] {
        let mut engine = engine();
        for character in ",,,".chars() {
            assert_eq!(engine.process(Key::Character(character)), Action::Updated);
        }

        assert_eq!(engine.process(final_key), Action::Command(expected_command));
        assert_eq!(engine.code(), None);
        assert_eq!(engine.candidate_page_info(), (0, 0));
    }
}

#[test]
fn plus_and_minus_pass_through_outside_the_exact_zoom_prefix() {
    for key in [Key::Character('+'), Key::Character('-')] {
        let mut empty = engine();
        assert_eq!(empty.process(key), Action::PassThrough);
        assert_eq!(empty.code(), None);

        let mut composing = engine();
        assert_eq!(composing.process(Key::Character('a')), Action::Updated);
        assert_eq!(composing.process(key), Action::CancelledPassThrough);
        assert_eq!(composing.code(), None);

        let mut reserved_unknown = engine();
        for character in ",,,q".chars() {
            assert_eq!(
                reserved_unknown.process(Key::Character(character)),
                Action::Updated
            );
        }
        assert_eq!(reserved_unknown.process(key), Action::CancelledPassThrough);
        assert_eq!(reserved_unknown.code(), None);
    }
}

#[test]
fn zoom_commands_require_enabled_chinese_mode() {
    for key in [Key::Character('+'), Key::Character('-')] {
        let mut disabled = engine();
        disabled.set_enabled(false);
        for character in ",,,".chars() {
            assert_eq!(
                disabled.process(Key::Character(character)),
                Action::PassThrough
            );
        }
        assert_eq!(disabled.process(key), Action::PassThrough);

        let mut english = engine();
        english.toggle_mode();
        for character in ",,,".chars() {
            assert_eq!(
                english.process(Key::Character(character)),
                Action::PassThrough
            );
        }
        assert_eq!(english.process(key), Action::PassThrough);
    }
}

#[test]
fn unknown_triple_comma_command_stays_reserved_until_escape() {
    let mut engine = engine();
    for character in ",,,q".chars() {
        assert_eq!(engine.process(Key::Character(character)), Action::Updated);
    }
    assert_eq!(engine.code(), Some(",,,q"));

    for key in [Key::Enter, Key::Space, Key::Digit(0), Key::NextPage] {
        assert_eq!(engine.process(key), Action::Updated, "{key:?}");
        assert_eq!(engine.code(), Some(",,,q"), "{key:?}");
    }

    assert_eq!(engine.process(Key::Escape), Action::Cancelled);
    assert_eq!(engine.code(), None);
}

#[test]
fn comma_commands_require_enabled_chinese_mode_and_a_leading_prefix() {
    let mut disabled = engine();
    disabled.set_output_script(OutputScript::Simplified);
    disabled.set_enabled(false);
    for input in [",,,s", ",,,c", ",,,t"] {
        for character in input.chars() {
            assert_eq!(
                disabled.process(Key::Character(character)),
                Action::PassThrough
            );
        }
    }
    assert_eq!(disabled.code(), None);
    assert_eq!(disabled.output_script(), OutputScript::Simplified);

    let mut english = engine();
    english.set_output_script(OutputScript::Simplified);
    english.toggle_mode();
    for input in [",,,s", ",,,c", ",,,t"] {
        for character in input.chars() {
            assert_eq!(
                english.process(Key::Character(character)),
                Action::PassThrough
            );
        }
    }
    assert_eq!(english.code(), None);
    assert_eq!(english.output_script(), OutputScript::Simplified);

    let mut mixed = engine();
    mixed.set_mixed_input(true);
    for text in [
        "version",
        "s",
        "l",
        "prefix,,,version",
        "prefix,,,c",
        "prefix,,,t",
    ] {
        for character in text.chars() {
            assert_eq!(mixed.process(Key::Character(character)), Action::Updated);
        }
        assert_eq!(mixed.code(), Some(text));
        assert_eq!(mixed.process(Key::Enter), Action::Commit(text.to_owned()));
    }
}

#[test]
fn reserved_prefixes_are_never_committed_by_enter_even_on_repeat() {
    for prefix in [",,,unknown", "';phonetic", "'homophone"] {
        let mut engine = engine();
        for character in prefix.chars() {
            assert_eq!(engine.process(Key::Character(character)), Action::Updated);
        }
        assert_eq!(engine.code(), Some(prefix));

        assert_eq!(engine.process(Key::Enter), Action::Updated, "{prefix}");
        assert_eq!(engine.code(), Some(prefix), "{prefix}");
        assert_eq!(engine.process(Key::Enter), Action::Updated, "{prefix}");
        assert_eq!(engine.code(), Some(prefix), "{prefix}");
        assert_eq!(
            engine.process(Key::Shortcut),
            Action::PassThrough,
            "{prefix}"
        );
        assert_eq!(engine.code(), Some(prefix), "{prefix}");
    }
}

#[test]
fn single_quote_queries_without_pinyin_data_never_expose_candidates_or_raw_commits() {
    let mut engine = engine();
    engine.process(Key::Character('\''));
    engine.process(Key::Character('a'));

    assert!(!engine.pinyin_available());
    assert_eq!(engine.candidates(), None);
    assert_eq!(engine.process(Key::Space), Action::Updated);
    assert_eq!(engine.process(Key::Digit(0)), Action::Updated);
    assert_eq!(engine.process(Key::Enter), Action::Updated);
    assert_eq!(engine.code(), Some("'a"));
    assert_eq!(engine.toggle_mode(), None);
}

#[test]
fn reserved_prefixes_are_not_committed_when_toggling_from_chinese_mode() {
    for prefix in [",,,unknown", "';phonetic", "'homophone"] {
        let mut engine = engine();
        for character in prefix.chars() {
            assert_eq!(engine.process(Key::Character(character)), Action::Updated);
        }

        assert_eq!(engine.toggle_mode(), None, "{prefix}");
        assert_eq!(engine.mode(), Mode::English);
        assert_eq!(engine.code(), None);
        assert_eq!(engine.toggle_mode(), None, "{prefix}");
        assert_eq!(engine.mode(), Mode::Chinese);
    }
}

#[test]
fn optional_pinyin_data_exposes_query_metadata_and_pronunciations() {
    let mut engine = engine_with_pinyin();
    assert!(engine.pinyin_available());
    assert_eq!(engine.query_kind(), liuflow::core::engine::QueryKind::Liu);
    assert_eq!(
        engine.pronunciations_for("肥"),
        Some(["ㄗㄛˊ".to_owned()].as_slice())
    );

    engine.process(Key::Character('\''));
    engine.process(Key::Character('a'));
    assert_eq!(
        engine.query_kind(),
        liuflow::core::engine::QueryKind::SameSound
    );
    assert_eq!(engine.composition_display(), "'a");
}

#[test]
fn same_sound_space_expands_visible_seed_pages_and_then_cycles_cached_pages() {
    let mut engine = engine_with_pinyin();
    engine.process(Key::Character('\''));
    engine.process(Key::Character('a'));

    assert_eq!(engine.candidates().unwrap()[0], "甲");
    assert_eq!(engine.process(Key::Space), Action::Updated);
    assert_eq!(
        engine.visible_candidates().unwrap(),
        ["甲", "乙", "丙", "丁", "戊", "己"]
    );
    assert_eq!(engine.candidate_page_info(), (0, 2));

    assert_eq!(engine.process(Key::Space), Action::Updated);
    assert_eq!(
        engine.visible_candidates().unwrap(),
        ["庚", "辛", "壬", "癸"]
    );
    assert_eq!(engine.candidate_page_info(), (1, 2));
    assert_eq!(engine.process(Key::NextPage), Action::Updated);
    assert_eq!(engine.visible_candidates().unwrap()[0], "甲");
    assert_eq!(
        engine.process(Key::Digit(0)),
        Action::Commit("甲".to_owned())
    );
}

#[test]
fn same_sound_without_a_reading_never_commits_a_blank_candidate() {
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"a":["‘"],"b":["0"],"c":["可"]}}"#)
        .expect("test dictionary should load");
    let pinyin = PinyinDictionary::from_text("VERSION_0.01\n0\nㄢ\n0 安\n")
        .expect("test pinyin dictionary should load");
    let mut engine = Engine::new(dictionary);
    engine.set_pinyin_dictionary(Some(pinyin));
    engine.set_enabled(true);

    for (code, seed) in [('a', "‘"), ('b', "0")] {
        engine.process(Key::Character('\''));
        engine.process(Key::Character(code));
        assert_eq!(engine.visible_candidates().unwrap(), [seed]);
        assert_eq!(engine.process(Key::Space), Action::Updated);
        assert_eq!(engine.candidate_page_info(), (0, 0));
        assert_eq!(engine.process(Key::Digit(0)), Action::Updated);
        assert_eq!(engine.process(Key::Escape), Action::Cancelled);
        assert_eq!(engine.code(), None);
    }

    engine.process(Key::Character('c'));
    assert_eq!(engine.process(Key::Space), Action::Commit("可".to_owned()));
}

#[test]
fn same_sound_expansion_uses_the_first_seed_visible_on_the_current_page() {
    let dictionary = Dictionary::from_json_str(
        r#"{"chardefs":{"a":["seed-0","seed-1","seed-2","seed-3","seed-4","seed-5","seed-6"]}}"#,
    )
    .expect("test dictionary should load");
    let pinyin = PinyinDictionary::from_text(
        "VERSION_0.01\nb c\nㄅ ㄆ\nc seed-6 related-0 related-1 related-2 related-3 related-4 related-5\n",
    )
    .expect("test pinyin dictionary should load");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);
    engine.set_pinyin_dictionary(Some(pinyin));

    engine.process(Key::Character('\''));
    engine.process(Key::Character('a'));
    engine.process(Key::NextPage);
    assert_eq!(engine.visible_candidates().unwrap(), ["seed-6"]);
    assert_eq!(engine.process(Key::Space), Action::Updated);
    assert_eq!(engine.visible_candidates().unwrap()[0], "seed-6");
}

#[test]
fn same_sound_seed_selection_suffix_lookup_edit_and_cancel_keep_legacy_rules() {
    let mut engine = engine_with_pinyin();
    engine.process(Key::Character('\''));
    engine.process(Key::Character('a'));
    assert_eq!(
        engine.process(Key::Digit(1)),
        Action::Commit("乙".to_owned())
    );

    engine.process(Key::Character('\''));
    engine.process(Key::Character('a'));
    engine.process(Key::Space);
    engine.process(Key::Backspace);
    assert_eq!(engine.code(), Some("'"));
    assert_eq!(engine.candidates(), None);
    assert_eq!(engine.process(Key::Escape), Action::Cancelled);
    assert_eq!(engine.code(), None);

    engine.process(Key::Character('\''));
    engine.process(Key::Character('a'));
    engine.process(Key::Character('v'));
    assert_eq!(engine.visible_candidates().unwrap(), ["乙"]);
    assert_eq!(
        engine.process(Key::Digit(0)),
        Action::Commit("乙".to_owned())
    );
}

#[test]
fn zhuyin_numeric_keys_build_until_tone_then_select_and_use_output_script() {
    let mut engine = engine_with_pinyin();
    engine.set_output_script(OutputScript::Simplified);
    engine.process(Key::Character('\''));
    engine.process(Key::Character(';'));
    assert_eq!(
        engine.query_kind(),
        liuflow::core::engine::QueryKind::Zhuyin
    );

    assert_eq!(engine.process(Key::Digit(2)), Action::Updated);
    assert_eq!(engine.process(Key::Character('J')), Action::Updated);
    assert_eq!(engine.process(Key::Character('o')), Action::Updated);
    assert_eq!(engine.candidates(), None);
    assert_eq!(engine.process(Key::Digit(4)), Action::Updated);
    assert_eq!(engine.composition_display(), "ㄉㄧㄛˋ");
    assert_eq!(engine.visible_candidates().unwrap(), ["對"]);
    let ready_code = engine.code().unwrap().to_owned();
    assert_eq!(engine.process(Key::Digit(9)), Action::Updated);
    assert_eq!(engine.process(Key::Character('q')), Action::Updated);
    assert_eq!(engine.code(), Some(ready_code.as_str()));
    assert_eq!(
        engine.process(Key::Digit(0)),
        Action::Commit("对".to_owned())
    );
}

#[test]
fn zhuyin_first_tone_requires_two_spaces_and_queries_without_a_tone_suffix() {
    let mut engine = engine_with_pinyin();
    engine.process(Key::Character('\''));
    engine.process(Key::Character(';'));
    engine.process(Key::Character('Z'));
    engine.process(Key::Character('o'));

    assert_eq!(engine.process(Key::Space), Action::Updated);
    assert_eq!(engine.visible_candidates().unwrap(), ["無調"]);
    assert_eq!(
        engine.process(Key::Space),
        Action::Commit("無調".to_owned())
    );
}

#[test]
fn zhuyin_other_key_cancels_and_passes_through_before_and_after_lookup() {
    for ready in [false, true] {
        let mut engine = engine_with_pinyin();
        engine.process(Key::Character('\''));
        engine.process(Key::Character(';'));
        engine.process(Key::Character('z'));
        if ready {
            engine.process(Key::Character('o'));
            engine.process(Key::Digit(6));
            assert_eq!(engine.visible_candidates().unwrap(), ["肥"]);
        } else {
            assert_eq!(engine.candidates(), None);
        }

        let code = engine.code().unwrap().to_owned();
        let display = engine.composition_display();
        let candidates = engine.candidates().map(<[String]>::to_vec);
        assert_eq!(engine.process(Key::Shortcut), Action::PassThrough);
        assert_eq!(engine.code(), Some(code.as_str()), "ready={ready}");
        assert_eq!(engine.composition_display(), display, "ready={ready}");
        assert_eq!(engine.candidates(), candidates.as_deref(), "ready={ready}");
        assert_eq!(engine.process(Key::Enter), Action::Updated);
        assert_eq!(engine.code(), Some(code.as_str()), "ready={ready}");
        assert_eq!(engine.candidates(), candidates.as_deref(), "ready={ready}");

        assert_eq!(
            engine.process(Key::Other),
            Action::CancelledPassThrough,
            "ready={ready}"
        );
        assert_eq!(engine.code(), None, "ready={ready}");
        assert_eq!(engine.candidates(), None, "ready={ready}");
        assert_eq!(engine.composition_display(), "", "ready={ready}");
        assert_eq!(
            engine.query_kind(),
            liuflow::core::engine::QueryKind::Liu,
            "ready={ready}"
        );
    }
}

#[test]
fn zhuyin_keys_normalize_category_order_replace_duplicates_and_backspace() {
    let mut engine = engine_with_pinyin();
    engine.process(Key::Character('\''));
    engine.process(Key::Character(';'));
    engine.process(Key::Character('8'));
    engine.process(Key::Character('j'));
    engine.process(Key::Character('z'));
    engine.process(Key::Character('q'));
    assert_eq!(engine.composition_display(), "ㄍㄧㄚ");
    assert_eq!(engine.code(), Some("';qj8"));

    assert_eq!(engine.process(Key::Digit(6)), Action::Updated);
    assert_eq!(engine.candidates().unwrap(), ["新候選"]);
    assert_eq!(engine.process(Key::Backspace), Action::Updated);
    assert_eq!(engine.composition_display(), "ㄍㄧㄚ");
    assert_eq!(engine.candidates(), None);
    assert_eq!(engine.process(Key::Backspace), Action::Updated);
    assert_eq!(engine.composition_display(), "ㄍㄧ");
}

#[test]
fn zhuyin_escape_enter_settings_and_missing_data_never_commit_raw_prefixes() {
    let mut engine = engine_with_pinyin();
    engine.process(Key::Character('\''));
    engine.process(Key::Character(';'));
    engine.process(Key::Character('z'));
    assert_eq!(engine.process(Key::Enter), Action::Updated);
    assert_eq!(engine.code(), Some("';z"));
    assert_eq!(engine.process(Key::Backspace), Action::Updated);
    assert_eq!(engine.process(Key::Backspace), Action::Updated);
    assert_eq!(
        engine.query_kind(),
        liuflow::core::engine::QueryKind::SameSound
    );
    assert_eq!(engine.process(Key::Backspace), Action::Cancelled);

    engine.process(Key::Character('\''));
    engine.process(Key::Character(';'));
    engine.process(Key::Character('z'));
    engine.set_pinyin_dictionary(None);
    assert!(!engine.pinyin_available());
    assert_eq!(engine.code(), None);
    engine.process(Key::Character('\''));
    engine.process(Key::Character(';'));
    engine.process(Key::Character('z'));
    assert_eq!(engine.candidates(), None);
    assert_eq!(engine.process(Key::Enter), Action::Updated);
    assert_eq!(engine.process(Key::Escape), Action::Cancelled);
}

#[test]
fn missing_pinyin_zhuyin_prefix_keeps_raw_editing_and_reserved_code_rules() {
    let mut engine = engine();
    engine.set_mixed_input(true);
    assert!(!engine.pinyin_available());

    assert_eq!(engine.process(Key::Character('\'')), Action::Updated);
    assert_eq!(engine.process(Key::Character(';')), Action::Updated);
    assert_eq!(
        engine.query_kind(),
        liuflow::core::engine::QueryKind::Zhuyin
    );
    assert_eq!(engine.code(), Some("';"));
    assert_eq!(engine.candidates(), None);
    assert_eq!(engine.process(Key::Backspace), Action::Updated);
    assert_eq!(
        engine.query_kind(),
        liuflow::core::engine::QueryKind::SameSound
    );
    assert_eq!(engine.code(), Some("'"));
    assert_eq!(engine.process(Key::Character(';')), Action::Updated);
    assert_eq!(engine.code(), Some("';"));

    for _ in 0..31 {
        assert_eq!(engine.process(Key::Character('a')), Action::Updated);
    }
    let capped_code = format!("';{}", "a".repeat(30));
    assert_eq!(engine.code(), Some(capped_code.as_str()));
    assert_eq!(engine.process(Key::Character('a')), Action::Updated);
    assert_eq!(engine.code(), Some(capped_code.as_str()));
    assert_eq!(engine.process(Key::Digit(0)), Action::Updated);
    assert_eq!(engine.process(Key::Enter), Action::Updated);

    assert_eq!(
        engine.process(Key::Character('!')),
        Action::CancelledPassThrough
    );
    assert_eq!(engine.code(), None);
}

#[test]
fn mode_enable_output_and_dictionary_settings_clear_phonetic_composition() {
    let mut engine = engine_with_pinyin();
    engine.process(Key::Character('\''));
    engine.process(Key::Character(';'));
    engine.process(Key::Character('z'));
    engine.set_mixed_input(true);
    assert_eq!(engine.code(), None);

    engine.process(Key::Character('\''));
    engine.process(Key::Character(';'));
    engine.process(Key::Character('z'));
    engine.set_output_script(OutputScript::Simplified);
    assert_eq!(engine.code(), None);

    engine.process(Key::Character('\''));
    engine.process(Key::Character(';'));
    engine.process(Key::Character('z'));
    assert_eq!(engine.toggle_mode(), None);
    assert_eq!(engine.code(), None);
    engine.toggle_mode();

    engine.process(Key::Character('\''));
    engine.process(Key::Character(';'));
    engine.process(Key::Character('z'));
    engine.set_enabled(false);
    assert_eq!(engine.code(), None);
}

#[test]
fn real_local_pinyi_rows_support_zhuyin_codes_when_fixture_is_available() {
    use std::{fs, path::Path};

    let path = Path::new("docs/pinyi.txt");
    if !path.exists() {
        return;
    }
    let pinyin = PinyinDictionary::from_text(
        &fs::read_to_string(path).expect("local pinyi file should be readable"),
    )
    .expect("local pinyi file should parse");
    let dictionary =
        Dictionary::from_json_str(r#"{"chardefs":{}}"#).expect("test dictionary should load");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);
    engine.set_pinyin_dictionary(Some(pinyin));

    for (keys, expected, display) in [
        (vec![Key::Character('-'), Key::Digit(3)], "爾", "ㄦˇ"),
        (
            vec![
                Key::Digit(2),
                Key::Character('j'),
                Key::Character('o'),
                Key::Digit(4),
            ],
            "對",
            "ㄉㄨㄟˋ",
        ),
        (
            vec![Key::Character('z'), Key::Character('o'), Key::Digit(6)],
            "肥",
            "ㄈㄟˊ",
        ),
    ] {
        engine.process(Key::Character('\''));
        engine.process(Key::Character(';'));
        for key in keys {
            assert_eq!(engine.process(key), Action::Updated);
        }
        assert_eq!(engine.composition_display(), display);
        assert_eq!(engine.visible_candidates().unwrap()[0], expected);
        engine.process(Key::Escape);
    }
}

#[test]
fn reserved_prefixes_grow_past_five_bytes_but_stop_at_32_in_both_input_modes() {
    for mixed_input in [false, true] {
        let mut engine = engine();
        engine.set_mixed_input(mixed_input);
        let input = format!(",,,{}", "v".repeat(40));

        for character in input.chars() {
            assert_eq!(engine.process(Key::Character(character)), Action::Updated);
        }

        assert_eq!(engine.code(), Some(&input[..32]));
        assert_eq!(engine.code().unwrap().len(), 32);
        assert_eq!(engine.process(Key::Enter), Action::Updated);
        assert_eq!(engine.code(), Some(&input[..32]));
    }
}

#[test]
fn enter_commits_the_full_original_case_code_beyond_the_lookup_limit() {
    let mut engine = engine();
    engine.set_mixed_input(true);
    for character in "SpringBoot".chars() {
        assert_eq!(engine.process(Key::Character(character)), Action::Updated);
    }
    assert_eq!(engine.code(), Some("SpringBoot"));
    assert_eq!(engine.candidates(), None);

    assert_eq!(
        engine.process(Key::Enter),
        Action::Commit("SpringBoot".to_owned())
    );
    assert_eq!(engine.code(), None);
}

#[test]
fn backspace_requeries_shorter_code_and_escape_cancels_without_committing() {
    let mut engine = engine();
    engine.process(Key::Character('a'));
    engine.process(Key::Character('b'));
    engine.process(Key::Character('c'));

    assert_eq!(engine.process(Key::Backspace), Action::Updated);
    assert_eq!(engine.code(), Some("ab"));
    assert_eq!(engine.candidates().map(|c| c.len()), Some(2));
    assert_eq!(engine.process(Key::Escape), Action::Cancelled);
    assert_eq!(engine.code(), None);
}

#[test]
fn space_with_no_candidate_cancels_without_a_commit() {
    let mut engine = engine();
    engine.process(Key::Character('z'));

    assert_eq!(engine.process(Key::Space), Action::Cancelled);
    assert_eq!(engine.code(), None);
}

#[test]
fn numeric_selection_is_zero_based_and_uses_the_visible_page() {
    let mut engine = engine_with_candidates(13);
    engine.process(Key::Character('a'));

    assert_eq!(engine.candidates().map(|items| items.len()), Some(13));
    assert_eq!(
        engine.process(Key::Digit(0)),
        Action::Commit("candidate-0".to_owned())
    );
    assert_eq!(engine.code(), None);

    engine.process(Key::Character('a'));
    assert_eq!(
        engine.process(Key::Digit(5)),
        Action::Commit("candidate-5".to_owned())
    );

    engine.process(Key::Character('a'));
    assert_eq!(engine.process(Key::NextPage), Action::Updated);
    assert_eq!(
        engine.process(Key::Digit(0)),
        Action::Commit("candidate-6".to_owned())
    );
}

#[test]
fn unavailable_numeric_selection_passes_through_without_clearing_composition() {
    let mut engine = engine_with_candidates(13);
    engine.process(Key::Character('a'));

    assert_eq!(engine.process(Key::Digit(9)), Action::PassThrough);
    assert_eq!(engine.code(), Some("a"));
    assert_eq!(engine.visible_candidates().unwrap()[0], "candidate-0");
}

#[test]
fn shortcuts_pass_through_without_clearing_composition_or_candidate_page() {
    let mut engine = engine_with_candidates(13);
    engine.process(Key::Character('a'));
    engine.process(Key::NextPage);

    assert_eq!(engine.process(Key::Shortcut), Action::PassThrough);
    assert_eq!(engine.code(), Some("a"));
    assert_eq!(engine.candidate_page_info(), (1, 3));
}

#[test]
fn next_page_preserves_code_and_space_commits_the_first_visible_candidate() {
    let mut engine = engine_with_candidates(13);
    engine.process(Key::Character('a'));

    assert_eq!(engine.visible_candidates().unwrap()[0], "candidate-0");
    assert_eq!(engine.candidate_page_info(), (0, 3));
    assert_eq!(engine.process(Key::NextPage), Action::Updated);
    assert_eq!(engine.code(), Some("a"));
    assert_eq!(engine.visible_candidates().unwrap()[0], "candidate-6");
    assert_eq!(engine.candidate_page_info(), (1, 3));
    assert_eq!(
        engine.process(Key::Space),
        Action::Commit("candidate-6".to_owned())
    );
    assert_eq!(engine.code(), None);
    assert_eq!(engine.candidate_page_info(), (0, 0));
}

#[test]
fn next_page_wraps_and_is_consumed_as_a_noop_for_short_lists() {
    let mut paged_engine = engine_with_candidates(13);
    paged_engine.process(Key::Character('a'));
    assert_eq!(paged_engine.process(Key::NextPage), Action::Updated);
    assert_eq!(paged_engine.process(Key::NextPage), Action::Updated);
    assert_eq!(paged_engine.visible_candidates().unwrap(), ["candidate-12"]);
    assert_eq!(paged_engine.process(Key::NextPage), Action::Updated);
    assert_eq!(paged_engine.visible_candidates().unwrap()[0], "candidate-0");
    assert_eq!(paged_engine.code(), Some("a"));

    let mut short_engine = engine();
    short_engine.process(Key::Character('a'));
    assert_eq!(short_engine.process(Key::NextPage), Action::Updated);
    assert_eq!(short_engine.code(), Some("a"));
    assert_eq!(short_engine.visible_candidates().unwrap(), ["alpha"]);
    assert_eq!(short_engine.candidate_page_info(), (0, 1));
}

#[test]
fn character_backspace_clear_and_commit_reset_the_candidate_page() {
    let candidates = (0..13)
        .map(|index| format!("candidate-{index}"))
        .collect::<Vec<_>>();
    let dictionary = Dictionary::from_json_str(
        &serde_json::json!({ "chardefs": { "a": candidates, "ab": ["ab-0", "ab-1", "ab-2", "ab-3", "ab-4", "ab-5", "ab-6"] } }).to_string(),
    )
    .expect("test dictionary should load");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);

    engine.process(Key::Character('a'));
    engine.process(Key::NextPage);
    assert_eq!(engine.candidate_page_info(), (1, 3));
    engine.process(Key::Character('b'));
    assert_eq!(engine.candidate_page_info(), (0, 2));
    assert_eq!(engine.visible_candidates().unwrap()[0], "ab-0");

    engine.process(Key::NextPage);
    assert_eq!(engine.candidate_page_info(), (1, 2));
    engine.process(Key::Backspace);
    assert_eq!(engine.candidate_page_info(), (0, 3));
    assert_eq!(engine.visible_candidates().unwrap()[0], "candidate-0");

    engine.process(Key::NextPage);
    assert_eq!(engine.process(Key::Escape), Action::Cancelled);
    assert_eq!(engine.code(), None);
    assert_eq!(engine.candidate_page_info(), (0, 0));

    engine.process(Key::Character('a'));
    engine.process(Key::NextPage);
    assert_eq!(
        engine.process(Key::Digit(0)),
        Action::Commit("candidate-6".to_owned())
    );
    assert_eq!(engine.candidate_page_info(), (0, 0));

    engine.process(Key::Character('a'));
    engine.process(Key::NextPage);
    assert_eq!(engine.process(Key::Enter), Action::Commit("a".to_owned()));
    assert_eq!(engine.candidate_page_info(), (0, 0));
}

#[test]
fn non_composition_key_clears_code_and_passes_through() {
    let mut engine = engine();
    engine.process(Key::Character('a'));
    assert_eq!(
        engine.process(Key::Character('!')),
        Action::CancelledPassThrough
    );
    assert_eq!(engine.code(), None);
}

#[test]
fn new_engine_defaults_to_chinese_mode_with_mixed_input_off() {
    let engine = Engine::new(
        Dictionary::from_json_str(r#"{"chardefs":{}}"#).expect("test dictionary should load"),
    );

    assert_eq!(engine.mode(), Mode::Chinese);
    assert!(!engine.mixed_input());
    assert_eq!(engine.output_script(), OutputScript::Traditional);
}

#[test]
fn chinese_mode_caps_raw_code_at_five_characters_when_mixed_input_is_off() {
    let mut engine = engine();

    for character in "abcdef".chars() {
        assert_eq!(engine.process(Key::Character(character)), Action::Updated);
    }

    assert_eq!(engine.code(), Some("abcde"));
}

#[test]
fn mixed_input_keeps_long_raw_code_and_original_case() {
    let mut engine = engine();
    engine.set_mixed_input(true);

    for character in "SpringBoot".chars() {
        assert_eq!(engine.process(Key::Character(character)), Action::Updated);
    }

    assert_eq!(engine.code(), Some("SpringBoot"));
}

#[test]
fn shortest_code_lookup_uses_dictionary_and_does_not_mutate_composition() {
    let mut candidates = vec!["詞".to_owned()];
    candidates.extend((1..13).map(|index| format!("candidate-{index}")));
    let dictionary = Dictionary::from_json_str(
        &serde_json::json!({ "chardefs": { "a": candidates, "aa": ["詞"] } }).to_string(),
    )
    .expect("test dictionary should load");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);
    engine.process(Key::Character('a'));
    assert_eq!(engine.process(Key::NextPage), Action::Updated);
    let visible_before = engine.visible_candidates().unwrap().to_vec();
    let page_before = engine.candidate_page_info();
    assert_eq!(page_before, (1, 3));
    assert_eq!(visible_before[0], "candidate-6");

    assert_eq!(engine.shortest_code_for("詞"), Some("a"));
    assert_eq!(engine.shortest_code_for("未知"), None);
    assert_eq!(engine.code(), Some("a"));
    assert_eq!(engine.visible_candidates().unwrap(), visible_before);
    assert_eq!(engine.candidate_page_info(), page_before);
}

#[test]
fn toggling_from_chinese_returns_raw_code_once_and_clears_it() {
    let mut engine = engine();
    engine.set_mixed_input(true);
    for character in "Spring".chars() {
        engine.process(Key::Character(character));
    }

    assert_eq!(engine.toggle_mode(), Some("Spring".to_owned()));
    assert_eq!(engine.mode(), Mode::English);
    assert_eq!(engine.code(), None);
    assert_eq!(engine.toggle_mode(), None);
    assert_eq!(engine.mode(), Mode::Chinese);
}

#[test]
fn english_mode_passes_keys_through_without_starting_composition() {
    let mut engine = engine();
    engine.toggle_mode();

    for key in [
        Key::Character('a'),
        Key::Digit(1),
        Key::Backspace,
        Key::Space,
        Key::NextPage,
        Key::Enter,
        Key::Escape,
        Key::Shortcut,
        Key::Other,
    ] {
        assert_eq!(engine.process(key), Action::PassThrough);
    }

    assert_eq!(engine.code(), None);
}

#[test]
fn changing_mixed_input_clears_composition_and_candidate_page() {
    let mut engine = engine_with_candidates(13);
    engine.process(Key::Character('a'));
    engine.process(Key::NextPage);
    assert_eq!(engine.candidate_page_info(), (1, 3));

    engine.set_mixed_input(true);

    assert!(engine.mixed_input());
    assert_eq!(engine.code(), None);
    assert_eq!(engine.candidate_page_info(), (0, 0));
}

#[test]
fn changing_output_script_clears_composition_but_setting_the_same_script_does_not() {
    let mut engine = engine_with_candidates(13);
    engine.process(Key::Character('a'));
    engine.process(Key::NextPage);
    assert_eq!(engine.candidate_page_info(), (1, 3));

    engine.set_output_script(OutputScript::Simplified);

    assert_eq!(engine.code(), None);
    assert_eq!(engine.candidate_page_info(), (0, 0));

    engine.process(Key::Character('a'));
    engine.process(Key::NextPage);
    assert_eq!(engine.code(), Some("a"));
    assert_eq!(engine.candidate_page_info(), (1, 3));

    engine.set_output_script(OutputScript::Simplified);

    assert_eq!(engine.code(), Some("a"));
    assert_eq!(engine.candidate_page_info(), (1, 3));
}

#[test]
fn output_script_persists_across_enable_and_input_mode_toggles() {
    let mut engine = engine();
    engine.set_output_script(OutputScript::Simplified);

    engine.set_enabled(false);
    engine.set_enabled(true);
    assert_eq!(engine.output_script(), OutputScript::Simplified);

    assert_eq!(engine.toggle_mode(), None);
    assert_eq!(engine.mode(), Mode::English);
    assert_eq!(engine.output_script(), OutputScript::Simplified);
    assert_eq!(engine.toggle_mode(), None);
    assert_eq!(engine.mode(), Mode::Chinese);
    assert_eq!(engine.output_script(), OutputScript::Simplified);
}

#[test]
fn toggling_mode_clears_composition_and_candidate_page() {
    let mut engine = engine_with_candidates(13);
    engine.process(Key::Character('a'));
    engine.process(Key::NextPage);
    assert_eq!(engine.candidate_page_info(), (1, 3));

    engine.toggle_mode();

    assert_eq!(engine.code(), None);
    assert_eq!(engine.candidate_page_info(), (0, 0));
}

#[test]
fn replacing_dictionary_clears_composition_and_page_and_uses_new_entries() {
    let mut engine = engine_with_candidates(13);
    engine.process(Key::Character('a'));
    engine.process(Key::NextPage);
    assert_eq!(engine.candidate_page_info(), (1, 3));

    let replacement = Dictionary::from_json_str(r#"{"chardefs":{"a":["new"]}}"#)
        .expect("replacement dictionary should load");
    engine.replace_dictionary(replacement);

    assert!(engine.enabled());
    assert_eq!(engine.code(), None);
    assert_eq!(engine.candidate_page_info(), (0, 0));
    assert_eq!(engine.process(Key::Character('a')), Action::Updated);
    assert_eq!(engine.candidates().unwrap(), ["new"]);
}

#[test]
fn replacing_dictionary_preserves_mode_enabled_and_output_settings() {
    let mut engine = engine();
    engine.set_mixed_input(true);
    engine.set_output_script(OutputScript::Simplified);
    engine.toggle_mode();
    assert_eq!(engine.mode(), Mode::English);

    let replacement = Dictionary::from_json_str(r#"{"chardefs":{}}"#)
        .expect("replacement dictionary should load");
    engine.replace_dictionary(replacement);

    assert!(engine.enabled());
    assert_eq!(engine.mode(), Mode::English);
    assert_eq!(engine.output_script(), OutputScript::Simplified);
    assert!(engine.mixed_input());
}

#[test]
fn dictionary_snapshot_retains_lookup_and_reverse_results_after_replacement() {
    let mut engine = engine();
    let snapshot = engine.dictionary_snapshot();
    let replacement =
        Dictionary::from_json_str(r#"{"chardefs":{"a":["replacement"],"b":["beta"]}}"#)
            .expect("replacement dictionary should load");

    engine.replace_dictionary(replacement);

    assert_eq!(snapshot.lookup("a").unwrap(), ["alpha"]);
    assert_eq!(snapshot.shortest_code_for("alpha"), Some("a"));
    assert_eq!(snapshot.shortest_code_for("replacement"), None);
}

#[test]
fn dictionary_snapshot_created_after_replacement_uses_current_dictionary() {
    let mut engine = engine();
    let replacement =
        Dictionary::from_json_str(r#"{"chardefs":{"a":["replacement"],"b":["beta"]}}"#)
            .expect("replacement dictionary should load");
    engine.replace_dictionary(replacement);

    let snapshot = engine.dictionary_snapshot();

    assert!(std::sync::Arc::ptr_eq(
        &snapshot,
        &engine.dictionary_snapshot()
    ));
    assert_eq!(snapshot.lookup("a").unwrap(), ["replacement"]);
    assert_eq!(snapshot.shortest_code_for("replacement"), Some("a"));
    assert_eq!(snapshot.shortest_code_for("alpha"), None);
}

#[test]
fn dictionary_snapshot_can_be_read_on_another_thread_after_replacement() {
    use std::sync::mpsc;

    let mut engine = engine();
    let snapshot = engine.dictionary_snapshot();
    let (release_tx, release_rx) = mpsc::channel();
    let (result_tx, result_rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        release_rx
            .recv()
            .expect("dictionary replacement should release snapshot reader");
        let lookup = snapshot.lookup("a").map(<[String]>::to_vec);
        let reverse = snapshot.shortest_code_for("alpha").map(str::to_owned);
        result_tx
            .send((lookup, reverse))
            .expect("snapshot result should be received");
    });

    engine.replace_dictionary(
        Dictionary::from_json_str(r#"{"chardefs":{"a":["replacement"]}}"#)
            .expect("replacement dictionary should load"),
    );
    release_tx
        .send(())
        .expect("snapshot reader should be waiting for replacement");

    let (lookup, reverse) = result_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("snapshot reader should return results within five seconds");
    reader
        .join()
        .expect("snapshot reader should exit after sending results");
    assert_eq!(lookup.as_deref(), Some(["alpha".to_owned()].as_slice()));
    assert_eq!(reverse.as_deref(), Some("a"));
}

#[test]
fn selected_text_commands_accept_lower_and_uppercase_and_preserve_engine_state() {
    for (text, expected) in [
        (",,,x", Command::SelectedCodesToText),
        (",,,X", Command::SelectedCodesToText),
        (",,,z", Command::SelectedTextToCodes),
        (",,,Z", Command::SelectedTextToCodes),
    ] {
        let mut engine = engine();
        engine.set_output_script(OutputScript::Simplified);

        assert_eq!(type_code(&mut engine, text), Action::Command(expected));
        assert_eq!(engine.code(), None);
        assert_eq!(engine.mode(), Mode::Chinese);
        assert_eq!(engine.output_script(), OutputScript::Simplified);
    }
}

#[test]
fn selected_text_commands_are_not_recognized_while_disabled_or_in_english_mode() {
    let mut disabled = engine();
    disabled.set_enabled(false);
    assert_eq!(type_code(&mut disabled, ",,,x"), Action::PassThrough);

    let mut english = engine();
    english.toggle_mode();
    assert_eq!(english.mode(), Mode::English);
    assert_eq!(type_code(&mut english, ",,,z"), Action::PassThrough);
    assert_eq!(english.code(), None);
}

#[test]
fn unfinished_comma_prefix_remains_reserved_and_is_not_committed() {
    let mut engine = engine();
    assert_eq!(type_code(&mut engine, ",,,"), Action::Updated);
    assert_eq!(engine.code(), Some(",,,"));
    assert_eq!(engine.process(Key::Space), Action::Updated);
    assert_eq!(engine.code(), Some(",,,"));
}

#[test]
fn bare_comma_prefix_candidates_support_space_and_numbered_selection() {
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{",,,":["《","«"]}}"#)
        .expect("test dictionary should load");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);

    for (key, expected) in [
        (Key::Space, "《"),
        (Key::Digit(0), "《"),
        (Key::Digit(1), "«"),
    ] {
        assert_eq!(type_code(&mut engine, ",,,"), Action::Updated);
        assert_eq!(engine.candidates().unwrap(), ["《", "«"]);
        assert_eq!(engine.process(key), Action::Commit(expected.to_owned()));
        assert_eq!(engine.code(), None);
    }

    type_code(&mut engine, ",,,");

    assert_eq!(engine.process(Key::Digit(2)), Action::Updated);
    assert_eq!(engine.code(), Some(",,,"));
    assert_eq!(engine.process(Key::Enter), Action::Updated);
    assert_eq!(engine.process(Key::NextPage), Action::Updated);
    assert_eq!(engine.code(), Some(",,,"));
}

#[test]
fn bare_comma_prefix_with_empty_candidates_stays_reserved() {
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{",,,":[]}}"#)
        .expect("test dictionary should load");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);
    type_code(&mut engine, ",,,");

    assert!(
        engine
            .candidates()
            .is_some_and(|candidates| candidates.is_empty())
    );
    for key in [
        Key::Space,
        Key::Digit(0),
        Key::Digit(1),
        Key::Enter,
        Key::NextPage,
    ] {
        assert_eq!(engine.process(key), Action::Updated, "{key:?}");
        assert_eq!(engine.code(), Some(",,,"), "{key:?}");
    }
}

#[test]
fn bare_comma_prefix_keeps_commands_and_restores_candidates_after_unknown_suffix() {
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{",,,":["《","«"]}}"#)
        .expect("test dictionary should load");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);
    assert_eq!(
        type_code(&mut engine, ",,,s"),
        Action::Command(Command::ShortWindow)
    );
    assert_eq!(engine.code(), None);

    type_code(&mut engine, ",,,q");
    assert_eq!(engine.candidates(), None);
    assert_eq!(engine.process(Key::Space), Action::Updated);
    assert_eq!(engine.process(Key::Digit(0)), Action::Updated);
    assert_eq!(engine.code(), Some(",,,q"));

    assert_eq!(engine.process(Key::Backspace), Action::Updated);
    assert_eq!(engine.code(), Some(",,,"));
    assert_eq!(engine.candidates().unwrap(), ["《", "«"]);
    assert_eq!(engine.process(Key::Escape), Action::Cancelled);
    assert_eq!(engine.code(), None);
}

fn type_code(engine: &mut Engine, text: &str) -> Action {
    let mut action = Action::PassThrough;
    for character in text.chars() {
        action = engine.process(Key::Character(character));
    }
    action
}
