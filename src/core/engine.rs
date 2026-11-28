use super::conversion::traditional_to_simplified;
use super::dictionary::Dictionary;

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
pub enum Command {
    About,
    ShortWindow,
    LongWindow,
    IncreaseZoom,
    DecreaseZoom,
    OpenCustomDictionary,
    SimplifiedOutput,
    TraditionalOutput,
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
    dictionary: Dictionary,
    enabled: bool,
    mode: Mode,
    output_script: OutputScript,
    mixed_input: bool,
    code: Option<String>,
    candidate_page: usize,
}

impl Engine {
    pub fn new(dictionary: Dictionary) -> Self {
        Self {
            dictionary,
            enabled: false,
            mode: Mode::Chinese,
            output_script: OutputScript::Traditional,
            mixed_input: false,
            code: None,
            candidate_page: 0,
        }
    }

    /// 替換字庫並清除目前組字與候選頁，保留其他輸入狀態。
    pub fn replace_dictionary(&mut self, dictionary: Dictionary) {
        self.dictionary = dictionary;
        self.clear_composition();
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

    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    pub fn candidates(&self) -> Option<&[String]> {
        self.code
            .as_deref()
            .filter(|code| !is_reserved_prefix(code))
            .and_then(|code| self.dictionary.lookup(code))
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

        match key {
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
                if code.is_empty() {
                    self.code = None;
                    Action::Cancelled
                } else {
                    Action::Updated
                }
            }
            Key::Space => self.commit_first_candidate(),
            Key::NextPage => self.next_candidate_page(),
            Key::Enter => self.commit_raw_code(),
            Key::Escape => {
                if self.code.take().is_some() {
                    self.candidate_page = 0;
                    Action::Cancelled
                } else {
                    Action::PassThrough
                }
            }
            Key::Shortcut => Action::PassThrough,
            Key::Character(_) | Key::Other => {
                if self.code.take().is_some() {
                    self.candidate_page = 0;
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
        if self.code.as_deref().is_some_and(is_reserved_prefix) {
            return Action::Updated;
        }
        let Some(candidate) = self
            .visible_candidates()
            .and_then(|candidates| candidates.get(index))
            .cloned()
        else {
            return Action::PassThrough;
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

    fn commit_raw_code(&mut self) -> Action {
        if self.code.as_deref().is_some_and(is_reserved_prefix) {
            return Action::Updated;
        }
        self.code
            .take()
            .map(|code| {
                self.candidate_page = 0;
                Action::Commit(self.output_text(code))
            })
            .unwrap_or(Action::PassThrough)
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
    } else if code.eq_ignore_ascii_case(",,,version") {
        Some(Command::About)
    } else if code.eq_ignore_ascii_case(",,,box") {
        Some(Command::OpenCustomDictionary)
    } else if code.eq_ignore_ascii_case(",,,c") {
        Some(Command::SimplifiedOutput)
    } else if code.eq_ignore_ascii_case(",,,t") {
        Some(Command::TraditionalOutput)
    } else if code == ",,,+" {
        Some(Command::IncreaseZoom)
    } else if code == ",,,-" {
        Some(Command::DecreaseZoom)
    } else {
        None
    }
}
