use liuflow::core::{
    dictionary::Dictionary,
    engine::{Action, Engine, Key},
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
fn enter_commits_the_full_original_case_code_beyond_the_lookup_limit() {
    let mut engine = engine();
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
fn non_composition_key_clears_code_and_passes_through() {
    let mut engine = engine();
    engine.process(Key::Character('a'));
    assert_eq!(
        engine.process(Key::Character(',')),
        Action::CancelledPassThrough
    );
    assert_eq!(engine.code(), None);
}
