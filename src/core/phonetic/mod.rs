const RAW_CODE_PREFIX: &str = "';";
const MAX_CODE_LENGTH: usize = 4;

#[derive(Debug)]
pub(crate) struct PhoneticComposition {
    initial: Option<char>,
    medial: Option<char>,
    final_sound: Option<char>,
    tone: Option<char>,
    ready: bool,
    code: String,
}

impl Default for PhoneticComposition {
    fn default() -> Self {
        let mut code = String::with_capacity(RAW_CODE_PREFIX.len() + MAX_CODE_LENGTH);
        code.push_str(RAW_CODE_PREFIX);
        Self {
            initial: None,
            medial: None,
            final_sound: None,
            tone: None,
            ready: false,
            code,
        }
    }
}

impl PhoneticComposition {
    /// Adds a physical Zhuyin key, replacing any earlier key in the same group.
    pub(crate) fn input_key(&mut self, key: char) -> bool {
        if self.ready {
            return false;
        }

        let key = key.to_ascii_lowercase();
        let changed = if is_tone_key(key) {
            self.tone = Some(key);
            self.ready = true;
            true
        } else if is_initial_key(key) {
            replace(&mut self.initial, key)
        } else if is_medial_key(key) {
            replace(&mut self.medial, key)
        } else if is_final_key(key) {
            replace(&mut self.final_sound, key)
        } else {
            return false;
        };

        if changed {
            self.refresh_code();
        }
        true
    }

    pub(crate) fn complete_first_tone(&mut self) {
        self.ready = true;
        self.refresh_code();
    }

    /// Removes the last normalized symbol, with tone following the final.
    pub(crate) fn backspace(&mut self) -> bool {
        let removed = if self.tone.take().is_some() {
            true
        } else if self.final_sound.take().is_some() {
            true
        } else if self.medial.take().is_some() {
            true
        } else if self.initial.take().is_some() {
            true
        } else {
            false
        };

        if removed {
            self.ready = false;
            self.refresh_code();
        }
        removed
    }

    pub(crate) fn is_ready(&self) -> bool {
        self.ready
    }

    pub(crate) fn code(&self) -> &str {
        &self.code[RAW_CODE_PREFIX.len()..]
    }

    pub(crate) fn raw_code(&self) -> &str {
        &self.code
    }

    fn refresh_code(&mut self) {
        self.code.truncate(RAW_CODE_PREFIX.len());
        self.code.extend(
            [self.initial, self.medial, self.final_sound, self.tone]
                .into_iter()
                .flatten(),
        );
    }
}

fn replace(slot: &mut Option<char>, key: char) -> bool {
    if *slot == Some(key) {
        false
    } else {
        *slot = Some(key);
        true
    }
}

fn is_initial_key(key: char) -> bool {
    "1qaz2wsxedcrfv5tgbyhn".contains(key)
}

fn is_medial_key(key: char) -> bool {
    "ujm".contains(key)
}

fn is_final_key(key: char) -> bool {
    "8ik,9ol.0p;/-".contains(key)
}

fn is_tone_key(key: char) -> bool {
    "6347".contains(key)
}

#[cfg(test)]
mod tests;
