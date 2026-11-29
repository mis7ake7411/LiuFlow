use super::conversion::traditional_to_simplified;
use super::dictionary::Dictionary;
use super::phonetic::PhoneticComposition;
use super::pinyin::PinyinDictionary;
use std::sync::Arc;

const CANDIDATES_PER_PAGE: usize = 6;
const RESERVED_PREFIX_MAX_BYTES: usize = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Character(char),
    Digit(u8),
    Backspace,
    Space,
    NextPage,
    Enter,
    Escape,
    Shortcut,
    Other,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Chinese,
    English,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutputScript {
    Traditional,
    Simplified,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueryKind {
    Liu,
    SameSound,
    Zhuyin,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    About,
    ToggleDiagnostics,
    ShortWindow,
    LongWindow,
    IncreaseZoom,
    DecreaseZoom,
    OpenCustomDictionary,
    SimplifiedOutput,
    TraditionalOutput,
    SelectedCodesToText,
    SelectedTextToCodes,
    ToggleCompatibilityInput,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Action {
    PassThrough,
    Updated,
    Cancelled,
    CancelledPassThrough,
    Commit(String),
    Command(Command),
}

pub struct Engine {
    dictionary: Arc<Dictionary>,
    enabled: bool,
    mode: Mode,
    output_script: OutputScript,
    mixed_input: bool,
    pinyin_dictionary: Option<PinyinDictionary>,
    phonetic: Option<PhoneticComposition>,
    expanded_same_sound: Option<Vec<String>>,
    code: Option<String>,
    candidate_page: usize,
}

impl Engine {
    pub fn new(dictionary: Dictionary) -> Self {
        Self {
            dictionary: Arc::new(dictionary),
            enabled: false,
            mode: Mode::Chinese,
            output_script: OutputScript::Traditional,
            mixed_input: false,
            pinyin_dictionary: None,
            phonetic: None,
            expanded_same_sound: None,
            code: None,
            candidate_page: 0,
        }
    }

    /// 替換字庫並清除目前組字與候選頁，保留其他輸入狀態。
    pub fn replace_dictionary(&mut self, dictionary: Dictionary) {
        self.dictionary = Arc::new(dictionary);
        self.clear_composition();
    }

    /// 取得目前字庫的不可變快照，可交由背景工作讀取。
    pub fn dictionary_snapshot(&self) -> Arc<Dictionary> {
        Arc::clone(&self.dictionary)
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn output_script(&self) -> OutputScript {
        self.output_script
    }

    pub fn set_output_script(&mut self, output_script: OutputScript) {
        if self.output_script != output_script {
            self.output_script = output_script;
            self.clear_composition();
        }
    }

    pub fn mixed_input(&self) -> bool {
        self.mixed_input
    }

    pub fn set_mixed_input(&mut self, mixed_input: bool) {
        if self.mixed_input != mixed_input {
            self.mixed_input = mixed_input;
            self.clear_composition();
        }
    }

    /// Switches input mode and returns any Chinese raw code that was composing.
    pub fn toggle_mode(&mut self) -> Option<String> {
        let previous_code = if self.mode == Mode::Chinese {
            self.code
                .as_deref()
                .filter(|code| !is_reserved_prefix(code))
                .map(str::to_owned)
        } else {
            None
        };
        self.mode = match self.mode {
            Mode::Chinese => Mode::English,
            Mode::English => Mode::Chinese,
        };
        self.clear_composition();
        previous_code
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.clear_composition();
    }

    pub fn set_pinyin_dictionary(&mut self, dictionary: Option<PinyinDictionary>) {
        self.pinyin_dictionary = dictionary;
        self.clear_composition();
    }

    pub fn pinyin_available(&self) -> bool {
        self.pinyin_dictionary.is_some()
    }

    pub fn query_kind(&self) -> QueryKind {
        match self.code.as_deref() {
            Some(code) if code.starts_with("';") => QueryKind::Zhuyin,
            Some(code) if code.starts_with('\'') => QueryKind::SameSound,
            _ => QueryKind::Liu,
        }
    }

    pub fn composition_display(&self) -> String {
        match self.query_kind() {
            QueryKind::Zhuyin => self
                .code
                .as_deref()
                .and_then(|code| code.strip_prefix("';"))
                .map(|code| {
                    self.pinyin_dictionary
                        .as_ref()
                        .map(|dictionary| dictionary.display_code(code))
                        .unwrap_or_default()
                })
                .unwrap_or_default(),
            QueryKind::Liu | QueryKind::SameSound => self.code.clone().unwrap_or_default(),
        }
    }

    pub fn pronunciations_for(&self, candidate: &str) -> Option<&[String]> {
        self.pinyin_dictionary
            .as_ref()?
            .pronunciations_for(candidate)
    }

    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    pub fn candidates(&self) -> Option<&[String]> {
        if let Some(phonetic) = &self.phonetic {
            if !phonetic.is_ready() {
                return None;
            }
            return self.pinyin_dictionary.as_ref()?.lookup(phonetic.code());
        }

        let code = self.code.as_deref()?;
        if code.starts_with("';") {
            return None;
        }
        if let Some(seed_code) = code.strip_prefix('\'') {
            if self.pinyin_dictionary.is_none() {
                return None;
            }
            return self
                .expanded_same_sound
                .as_deref()
                .or_else(|| self.dictionary.lookup(seed_code));
        }
        if is_reserved_prefix(code) {
            return None;
        }
        self.dictionary.lookup(code)
    }

    pub fn visible_candidates(&self) -> Option<&[String]> {
        let candidates = self.candidates()?;
        let start = self
            .candidate_page
            .saturating_mul(CANDIDATES_PER_PAGE)
            .min(candidates.len());
        let end = start
            .saturating_add(CANDIDATES_PER_PAGE)
            .min(candidates.len());
        Some(&candidates[start..end])
    }

    pub fn shortest_code_for(&self, text: &str) -> Option<&str> {
        self.dictionary.shortest_code_for(text)
    }

    /// Returns the zero-based current page and total page count.
    pub fn candidate_page_info(&self) -> (usize, usize) {
        let page_count = self
            .candidates()
            .map(|candidates| candidates.len().div_ceil(CANDIDATES_PER_PAGE))
            .unwrap_or(0);
        let page = if page_count == 0 {
            0
        } else {
            self.candidate_page.min(page_count - 1)
        };
        (page, page_count)
    }

    pub fn process(&mut self, key: Key) -> Action {
        if !self.enabled || self.mode == Mode::English {
            return Action::PassThrough;
        }

        if self.phonetic.is_some() {
            return self.process_phonetic_key(key);
        }

        match key {
            Key::Character(';')
                if self.code.as_deref() == Some("'") && self.pinyin_dictionary.is_some() =>
            {
                self.code = Some("';".to_owned());
                self.phonetic = Some(PhoneticComposition::default());
                self.expanded_same_sound = None;
                self.candidate_page = 0;
                Action::Updated
            }
            Key::Character(character)
                if is_raw_code_character(character)
                    || (matches!(character, '+' | '-') && self.code.as_deref() == Some(",,,")) =>
            {
                self.candidate_page = 0;
                let code = self.code.get_or_insert_with(String::new);
                let reserved_prefix = is_reserved_prefix(code)
                    || (code.is_empty() && character == '\'')
                    || (code == ",," && character == ',');
                let max_length = if reserved_prefix {
                    RESERVED_PREFIX_MAX_BYTES
                } else {
                    5
                };
                if code.len() >= max_length && (!self.mixed_input || reserved_prefix) {
                    return Action::Updated;
                }
                code.push(character);
                self.expanded_same_sound = None;
                if let Some(command) = comma_command(code) {
                    match command {
                        Command::SimplifiedOutput => {
                            self.output_script = OutputScript::Simplified;
                        }
                        Command::TraditionalOutput => {
                            self.output_script = OutputScript::Traditional;
                        }
                        _ => {}
                    }
                    self.clear_composition();
                    return Action::Command(command);
                }
                Action::Updated
            }
            Key::Digit(digit) => self.commit_visible_candidate(digit as usize),
            Key::Backspace => {
                let Some(code) = self.code.as_mut() else {
                    return Action::PassThrough;
                };
                code.pop();
                self.candidate_page = 0;
                self.expanded_same_sound = None;
                if code.is_empty() {
                    self.code = None;
                    Action::Cancelled
                } else {
                    Action::Updated
                }
            }
            Key::Space => {
                if self.query_kind() == QueryKind::SameSound {
                    self.expand_or_advance_same_sound()
                } else {
                    self.commit_first_candidate()
                }
            }
            Key::NextPage => self.next_candidate_page(),
            Key::Enter => self.commit_raw_code(),
            Key::Escape => {
                if self.code.is_some() {
                    self.clear_composition();
                    Action::Cancelled
                } else {
                    Action::PassThrough
                }
            }
            Key::Shortcut => Action::PassThrough,
            Key::Character(_) | Key::Other => {
                if self.code.is_some() {
                    self.clear_composition();
                    Action::CancelledPassThrough
                } else {
                    Action::PassThrough
                }
            }
        }
    }

    fn commit_first_candidate(&mut self) -> Action {
        if self.code.is_none() {
            return Action::PassThrough;
        }
        if self.code.as_deref().is_some_and(is_reserved_prefix) {
            return Action::Updated;
        }
        let candidate = self
            .visible_candidates()
            .and_then(|candidates| candidates.first())
            .cloned();
        self.clear_composition();
        candidate
            .map(|candidate| Action::Commit(self.output_text(candidate)))
            .unwrap_or(Action::Cancelled)
    }

    fn commit_visible_candidate(&mut self, index: usize) -> Action {
        let same_sound_query = self.query_kind() == QueryKind::SameSound;
        if self.code.as_deref().is_some_and(is_reserved_prefix)
            && !(same_sound_query && self.pinyin_dictionary.is_some())
        {
            return Action::Updated;
        }
        let Some(candidate) = self
            .visible_candidates()
            .and_then(|candidates| candidates.get(index))
            .cloned()
        else {
            return if same_sound_query {
                Action::Updated
            } else {
                Action::PassThrough
            };
        };
        self.clear_composition();
        Action::Commit(self.output_text(candidate))
    }

    fn next_candidate_page(&mut self) -> Action {
        if self.code.is_none() {
            return Action::PassThrough;
        }
        let page_count = self
            .candidates()
            .map(|candidates| candidates.len().div_ceil(CANDIDATES_PER_PAGE))
            .unwrap_or(0);
        if page_count > 1 {
            self.candidate_page = (self.candidate_page + 1) % page_count;
        }
        Action::Updated
    }

    fn expand_or_advance_same_sound(&mut self) -> Action {
        if self.expanded_same_sound.is_some() {
            return self.next_candidate_page();
        }

        let Some(seed) = self
            .visible_candidates()
            .and_then(|candidates| candidates.first())
            .cloned()
        else {
            return Action::Updated;
        };
        let Some(dictionary) = self.pinyin_dictionary.as_ref() else {
            return Action::Updated;
        };

        self.expanded_same_sound = Some(
            dictionary
                .same_sound_candidates(&seed)
                .into_iter()
                .map(str::to_owned)
                .collect(),
        );
        self.candidate_page = 0;
        Action::Updated
    }

    fn process_phonetic_key(&mut self, key: Key) -> Action {
        match key {
            Key::Digit(digit) => {
                if self
                    .phonetic
                    .as_ref()
                    .is_some_and(PhoneticComposition::is_ready)
                {
                    return self.commit_phonetic_candidate(digit as usize);
                }
                if digit <= 9 {
                    self.input_phonetic_key(char::from(b'0' + digit));
                }
                Action::Updated
            }
            Key::Character(character) => {
                if self
                    .phonetic
                    .as_ref()
                    .is_some_and(PhoneticComposition::is_ready)
                {
                    return Action::Updated;
                }
                self.input_phonetic_key(character);
                Action::Updated
            }
            Key::Backspace => {
                let removed = self
                    .phonetic
                    .as_mut()
                    .is_some_and(PhoneticComposition::backspace);
                self.candidate_page = 0;
                self.expanded_same_sound = None;
                if removed {
                    self.sync_phonetic_code();
                } else {
                    self.phonetic = None;
                    self.code = Some("'".to_owned());
                }
                Action::Updated
            }
            Key::Space => {
                if self
                    .phonetic
                    .as_ref()
                    .is_some_and(PhoneticComposition::is_ready)
                {
                    let candidate = self
                        .visible_candidates()
                        .and_then(|candidates| candidates.first())
                        .cloned();
                    self.clear_composition();
                    candidate
                        .map(|candidate| Action::Commit(self.output_text(candidate)))
                        .unwrap_or(Action::Cancelled)
                } else {
                    if let Some(phonetic) = self.phonetic.as_mut() {
                        phonetic.complete_first_tone();
                    }
                    self.sync_phonetic_code();
                    self.candidate_page = 0;
                    Action::Updated
                }
            }
            Key::NextPage => self.next_candidate_page(),
            Key::Enter => Action::Updated,
            Key::Escape => {
                self.clear_composition();
                Action::Cancelled
            }
            Key::Shortcut => Action::PassThrough,
            Key::Other => {
                self.clear_composition();
                Action::CancelledPassThrough
            }
        }
    }

    fn input_phonetic_key(&mut self, key: char) {
        if let Some(phonetic) = self.phonetic.as_mut() {
            phonetic.input_key(key);
        }
        self.sync_phonetic_code();
        self.candidate_page = 0;
    }

    fn sync_phonetic_code(&mut self) {
        if let Some(phonetic) = &self.phonetic {
            self.code = Some(format!("';{}", phonetic.code()));
        }
    }

    fn commit_phonetic_candidate(&mut self, index: usize) -> Action {
        if index >= CANDIDATES_PER_PAGE {
            return Action::Updated;
        }
        let candidate = self
            .visible_candidates()
            .and_then(|candidates| candidates.get(index))
            .cloned();
        let Some(candidate) = candidate else {
            return Action::Updated;
        };
        self.clear_composition();
        Action::Commit(self.output_text(candidate))
    }

    fn commit_raw_code(&mut self) -> Action {
        if self.code.as_deref().is_some_and(is_reserved_prefix) {
            return Action::Updated;
        }
        let Some(code) = self.code.take() else {
            return Action::PassThrough;
        };
        self.clear_composition();
        Action::Commit(self.output_text(code))
    }

    fn output_text(&self, text: String) -> String {
        match self.output_script {
            OutputScript::Traditional => text,
            OutputScript::Simplified => traditional_to_simplified(&text),
        }
    }

    fn clear_composition(&mut self) {
        self.code = None;
        self.candidate_page = 0;
        self.phonetic = None;
        self.expanded_same_sound = None;
    }
}

fn is_raw_code_character(character: char) -> bool {
    character.is_ascii_alphabetic() || matches!(character, '.' | ',' | ';' | '\'')
}

fn is_reserved_prefix(code: &str) -> bool {
    code.starts_with(",,,") || code.starts_with('\'')
}

fn comma_command(code: &str) -> Option<Command> {
    if code.eq_ignore_ascii_case(",,,s") {
        Some(Command::ShortWindow)
    } else if code.eq_ignore_ascii_case(",,,l") {
        Some(Command::LongWindow)
    } else if code.eq_ignore_ascii_case(",,,x") {
        Some(Command::SelectedCodesToText)
    } else if code.eq_ignore_ascii_case(",,,z") {
        Some(Command::SelectedTextToCodes)
    } else if code.eq_ignore_ascii_case(",,,version") {
        Some(Command::About)
    } else if code.eq_ignore_ascii_case(",,,debug") {
        Some(Command::ToggleDiagnostics)
    } else if code.eq_ignore_ascii_case(",,,box") {
        Some(Command::OpenCustomDictionary)
    } else if code.eq_ignore_ascii_case(",,,c") {
        Some(Command::SimplifiedOutput)
    } else if code.eq_ignore_ascii_case(",,,t") {
        Some(Command::TraditionalOutput)
    } else if code.eq_ignore_ascii_case(",,,adapt") {
        Some(Command::ToggleCompatibilityInput)
    } else if code == ",,,+" {
        Some(Command::IncreaseZoom)
    } else if code == ",,,-" {
        Some(Command::DecreaseZoom)
    } else {
        None
    }
}
