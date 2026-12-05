use super::conversion::traditional_to_simplified;
use super::dictionary::Dictionary;
use super::phonetic::PhoneticComposition;
use super::pinyin::PinyinDictionary;
use std::sync::Arc;

const CANDIDATES_PER_PAGE: usize = 6;
const RESERVED_PREFIX_MAX_BYTES: usize = 32;

#[derive(Debug)]
enum Composition {
    Empty,
    Liu(String),
    SameSound {
        code: String,
        expanded_candidates: Option<Vec<String>>,
    },
    Zhuyin(PhoneticComposition),
    MissingPinyinZhuyin(String),
}

impl Composition {
    fn code(&self) -> Option<&str> {
        match self {
            Self::Empty => None,
            Self::Liu(code) | Self::SameSound { code, .. } | Self::MissingPinyinZhuyin(code) => {
                Some(code)
            }
            Self::Zhuyin(phonetic) => Some(phonetic.raw_code()),
        }
    }

    fn code_mut(&mut self) -> Option<&mut String> {
        match self {
            Self::Liu(code) | Self::SameSound { code, .. } | Self::MissingPinyinZhuyin(code) => {
                Some(code)
            }
            Self::Empty | Self::Zhuyin(_) => None,
        }
    }
}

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
    composition: Composition,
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
            composition: Composition::Empty,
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
            self.code()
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
        match &self.composition {
            Composition::Empty | Composition::Liu(_) => QueryKind::Liu,
            Composition::SameSound { .. } => QueryKind::SameSound,
            Composition::Zhuyin(_) | Composition::MissingPinyinZhuyin(_) => QueryKind::Zhuyin,
        }
    }

    pub fn composition_display(&self) -> String {
        match &self.composition {
            Composition::Empty => String::new(),
            Composition::Liu(code) | Composition::SameSound { code, .. } => code.clone(),
            Composition::Zhuyin(phonetic) => self
                .pinyin_dictionary
                .as_ref()
                .map(|dictionary| dictionary.display_code(phonetic.code()))
                .unwrap_or_default(),
            Composition::MissingPinyinZhuyin(_) => String::new(),
        }
    }

    pub fn pronunciations_for(&self, candidate: &str) -> Option<&[String]> {
        self.pinyin_dictionary
            .as_ref()?
            .pronunciations_for(candidate)
    }

    pub fn code(&self) -> Option<&str> {
        self.composition.code()
    }

    pub fn candidates(&self) -> Option<&[String]> {
        match &self.composition {
            Composition::Empty => None,
            Composition::Zhuyin(phonetic) => {
                if !phonetic.is_ready() {
                    return None;
                }
                self.pinyin_dictionary.as_ref()?.lookup(phonetic.code())
            }
            Composition::Liu(code) => {
                if code.starts_with(",,,") && code != ",,," {
                    return None;
                }
                self.dictionary.lookup(code)
            }
            Composition::SameSound {
                code,
                expanded_candidates,
            } => {
                if self.pinyin_dictionary.is_none() {
                    return None;
                }
                let seed_code = code.strip_prefix('\'')?;
                expanded_candidates
                    .as_deref()
                    .or_else(|| self.dictionary.lookup(seed_code))
            }
            Composition::MissingPinyinZhuyin(_) => None,
        }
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

        if let Some(action) = self.process_phonetic_key(key) {
            return action;
        }

        match key {
            Key::Character(';') if self.code() == Some("'") => {
                self.composition = if self.pinyin_dictionary.is_some() {
                    Composition::Zhuyin(PhoneticComposition::default())
                } else {
                    Composition::MissingPinyinZhuyin("';".to_owned())
                };
                self.candidate_page = 0;
                Action::Updated
            }
            Key::Character(character)
                if is_raw_code_character(character)
                    || (matches!(character, '+' | '-') && self.code() == Some(",,,")) =>
            {
                self.input_code_character(character)
            }
            Key::Digit(digit) => self.commit_visible_candidate(digit as usize),
            Key::Backspace => self.backspace_code(),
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
                if self.code().is_some() {
                    self.clear_composition();
                    Action::Cancelled
                } else {
                    Action::PassThrough
                }
            }
            Key::Shortcut => Action::PassThrough,
            Key::Character(_) | Key::Other => {
                if self.code().is_some() {
                    self.clear_composition();
                    Action::CancelledPassThrough
                } else {
                    Action::PassThrough
                }
            }
        }
    }

    fn input_code_character(&mut self, character: char) -> Action {
        self.candidate_page = 0;
        if matches!(&self.composition, Composition::Empty) {
            self.composition = if character == '\'' {
                Composition::SameSound {
                    code: String::new(),
                    expanded_candidates: None,
                }
            } else {
                Composition::Liu(String::new())
            };
        }

        {
            let Some(code) = self.composition.code_mut() else {
                return Action::Updated;
            };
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
        }

        if let Composition::SameSound {
            expanded_candidates,
            ..
        } = &mut self.composition
        {
            *expanded_candidates = None;
        }

        if let Some(command) = self.code().and_then(comma_command) {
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

    fn backspace_code(&mut self) -> Action {
        let mut same_sound_code = None;
        let is_empty = match &mut self.composition {
            Composition::Empty | Composition::Zhuyin(_) => return Action::PassThrough,
            Composition::Liu(code) => {
                code.pop();
                code.is_empty()
            }
            Composition::SameSound {
                code,
                expanded_candidates,
            } => {
                code.pop();
                *expanded_candidates = None;
                code.is_empty()
            }
            Composition::MissingPinyinZhuyin(code) => {
                code.pop();
                if code == "'" {
                    same_sound_code = Some(std::mem::take(code));
                    false
                } else {
                    code.is_empty()
                }
            }
        };
        self.candidate_page = 0;
        if is_empty {
            self.composition = Composition::Empty;
            Action::Cancelled
        } else if let Some(code) = same_sound_code {
            self.composition = Composition::SameSound {
                code,
                expanded_candidates: None,
            };
            Action::Updated
        } else {
            Action::Updated
        }
    }

    fn commit_first_candidate(&mut self) -> Action {
        if self.code().is_none() {
            return Action::PassThrough;
        }
        let candidate = self
            .visible_candidates()
            .and_then(|candidates| candidates.first())
            .cloned();
        if candidate.is_none() && self.code().is_some_and(is_reserved_prefix) {
            return Action::Updated;
        }
        self.clear_composition();
        candidate
            .map(|candidate| Action::Commit(self.output_text(candidate)))
            .unwrap_or(Action::Cancelled)
    }

    fn commit_visible_candidate(&mut self, index: usize) -> Action {
        let Some(candidate) = self
            .visible_candidates()
            .and_then(|candidates| candidates.get(index))
            .cloned()
        else {
            return if self.code().is_some_and(is_reserved_prefix) {
                Action::Updated
            } else {
                Action::PassThrough
            };
        };
        self.clear_composition();
        Action::Commit(self.output_text(candidate))
    }

    fn next_candidate_page(&mut self) -> Action {
        if self.code().is_none() {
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
        if matches!(
            &self.composition,
            Composition::SameSound {
                expanded_candidates: Some(_),
                ..
            }
        ) {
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

        let expanded_candidates = dictionary
            .same_sound_candidates(&seed)
            .into_iter()
            .map(str::to_owned)
            .collect();
        if let Composition::SameSound {
            expanded_candidates: cached_candidates,
            ..
        } = &mut self.composition
        {
            *cached_candidates = Some(expanded_candidates);
        }
        self.candidate_page = 0;
        Action::Updated
    }

    fn process_phonetic_key(&mut self, key: Key) -> Option<Action> {
        let Composition::Zhuyin(phonetic) = &mut self.composition else {
            return None;
        };

        Some(match key {
            Key::Digit(digit) if phonetic.is_ready() => {
                self.commit_visible_candidate(digit as usize)
            }
            Key::Digit(digit) => {
                if digit <= 9 {
                    phonetic.input_key(char::from(b'0' + digit));
                    self.candidate_page = 0;
                }
                Action::Updated
            }
            Key::Character(_) if phonetic.is_ready() => Action::Updated,
            Key::Character(character) => {
                phonetic.input_key(character);
                self.candidate_page = 0;
                Action::Updated
            }
            Key::Backspace => {
                if !phonetic.backspace() {
                    self.composition = Composition::SameSound {
                        code: "'".to_owned(),
                        expanded_candidates: None,
                    };
                }
                self.candidate_page = 0;
                Action::Updated
            }
            Key::Space if phonetic.is_ready() => {
                let candidate = self
                    .visible_candidates()
                    .and_then(|candidates| candidates.first())
                    .cloned();
                self.clear_composition();
                candidate
                    .map(|candidate| Action::Commit(self.output_text(candidate)))
                    .unwrap_or(Action::Cancelled)
            }
            Key::Space => {
                phonetic.complete_first_tone();
                self.candidate_page = 0;
                Action::Updated
            }
            Key::NextPage => self.next_candidate_page(),
            Key::Enter => Action::Updated,
            Key::Escape => {
                self.clear_composition();
                Action::Cancelled
            }
            Key::Other => {
                self.clear_composition();
                Action::CancelledPassThrough
            }
            Key::Shortcut => Action::PassThrough,
        })
    }

    fn commit_raw_code(&mut self) -> Action {
        let code = match &mut self.composition {
            Composition::Empty => return Action::PassThrough,
            Composition::Liu(code) => {
                if is_reserved_prefix(code) {
                    return Action::Updated;
                }
                std::mem::take(code)
            }
            Composition::SameSound { .. }
            | Composition::Zhuyin(_)
            | Composition::MissingPinyinZhuyin(_) => return Action::Updated,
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
        self.composition = Composition::Empty;
        self.candidate_page = 0;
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
