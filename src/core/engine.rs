use super::dictionary::Dictionary;

const CANDIDATES_PER_PAGE: usize = 6;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Character(char),
    Digit(u8),
    Backspace,
    Space,
    NextPage,
    Enter,
    Escape,
    Other,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Action {
    PassThrough,
    Updated,
    Cancelled,
    CancelledPassThrough,
    Commit(String),
}

pub struct Engine {
    dictionary: Dictionary,
    enabled: bool,
    code: Option<String>,
    candidate_page: usize,
}

impl Engine {
    pub fn new(dictionary: Dictionary) -> Self {
        Self {
            dictionary,
            enabled: false,
            code: None,
            candidate_page: 0,
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.code = None;
        self.candidate_page = 0;
    }

    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    pub fn candidates(&self) -> Option<&[String]> {
        self.code
            .as_deref()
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
        if !self.enabled {
            return Action::PassThrough;
        }

        match key {
            Key::Character(character) if character.is_ascii_alphabetic() || character == '.' => {
                self.candidate_page = 0;
                let code = self.code.get_or_insert_with(String::new);
                code.push(character);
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
        let candidate = self
            .visible_candidates()
            .and_then(|candidates| candidates.first())
            .cloned();
        self.clear_composition();
        candidate.map(Action::Commit).unwrap_or(Action::Cancelled)
    }

    fn commit_visible_candidate(&mut self, index: usize) -> Action {
        let Some(candidate) = self
            .visible_candidates()
            .and_then(|candidates| candidates.get(index))
            .cloned()
        else {
            return Action::PassThrough;
        };
        self.clear_composition();
        Action::Commit(candidate)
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
        self.code
            .take()
            .map(|code| {
                self.candidate_page = 0;
                Action::Commit(code)
            })
            .unwrap_or(Action::PassThrough)
    }

    fn clear_composition(&mut self) {
        self.code = None;
        self.candidate_page = 0;
    }
}
