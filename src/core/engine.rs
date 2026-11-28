use super::dictionary::Dictionary;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Character(char),
    Backspace,
    Space,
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
}

impl Engine {
    pub fn new(dictionary: Dictionary) -> Self {
        Self {
            dictionary,
            enabled: false,
            code: None,
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.code = None;
    }

    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    pub fn candidates(&self) -> Option<&[String]> {
        self.code
            .as_deref()
            .and_then(|code| self.dictionary.lookup(code))
    }

    pub fn process(&mut self, key: Key) -> Action {
        if !self.enabled {
            return Action::PassThrough;
        }

        match key {
            Key::Character(character) if character.is_ascii_alphabetic() || character == '.' => {
                let code = self.code.get_or_insert_with(String::new);
                code.push(character);
                Action::Updated
            }
            Key::Backspace => {
                let Some(code) = self.code.as_mut() else {
                    return Action::PassThrough;
                };
                code.pop();
                if code.is_empty() {
                    self.code = None;
                    Action::Cancelled
                } else {
                    Action::Updated
                }
            }
            Key::Space => self.commit_first_candidate(),
            Key::Enter => self.commit_raw_code(),
            Key::Escape => {
                if self.code.take().is_some() {
                    Action::Cancelled
                } else {
                    Action::PassThrough
                }
            }
            Key::Character(_) | Key::Other => {
                if self.code.take().is_some() {
                    Action::CancelledPassThrough
                } else {
                    Action::PassThrough
                }
            }
        }
    }

    fn commit_first_candidate(&mut self) -> Action {
        let Some(code) = self.code.take() else {
            return Action::PassThrough;
        };
        self.dictionary
            .lookup(&code)
            .and_then(|candidates| candidates.first())
            .cloned()
            .map(Action::Commit)
            .unwrap_or(Action::Cancelled)
    }

    fn commit_raw_code(&mut self) -> Action {
        self.code
            .take()
            .map(Action::Commit)
            .unwrap_or(Action::PassThrough)
    }
}
