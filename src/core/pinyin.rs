use std::{
    collections::{HashMap, HashSet},
    fmt,
};

const FORMAT_VERSION: &str = "VERSION_0.01";

/// A parsed view of the same-sound and Zhuyin data in `pinyi.txt`.
#[derive(Debug, Default)]
pub struct PinyinDictionary {
    entries: HashMap<String, Vec<String>>,
    rows: Vec<PinyinRow>,
    reverse_index: HashMap<String, Vec<String>>,
    key_to_pronunciation: HashMap<char, String>,
}

#[derive(Debug)]
struct PinyinRow {
    candidates: Vec<String>,
}

/// Describes malformed or unsupported `pinyi.txt` input.
#[derive(Debug, Eq, PartialEq)]
pub enum PinyinDictionaryError {
    MissingVersion,
    UnsupportedVersion(String),
    MissingCodeHeader,
    MissingPronunciationHeader,
    EmptyCodeHeader,
    EmptyPronunciationHeader,
    HeaderLengthMismatch {
        keys: usize,
        pronunciations: usize,
    },
    InvalidHeaderKey(String),
    DuplicateHeaderKey(char),
    InvalidEntry {
        line: usize,
        reason: PinyinEntryError,
    },
}

/// Describes a malformed entry row and its source line.
#[derive(Debug, Eq, PartialEq)]
pub enum PinyinEntryError {
    MissingCandidates,
    UnknownCodeKey(char),
}

impl fmt::Display for PinyinDictionaryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingVersion => formatter.write_str("字庫缺少版本標記"),
            Self::UnsupportedVersion(version) => {
                write!(formatter, "不支援的字庫版本：{version}")
            }
            Self::MissingCodeHeader => formatter.write_str("字庫缺少鍵位表頭"),
            Self::MissingPronunciationHeader => formatter.write_str("字庫缺少注音表頭"),
            Self::EmptyCodeHeader => formatter.write_str("鍵位表頭不可為空"),
            Self::EmptyPronunciationHeader => formatter.write_str("注音表頭不可為空"),
            Self::HeaderLengthMismatch {
                keys,
                pronunciations,
            } => write!(
                formatter,
                "鍵位表頭有 {keys} 個項目，注音表頭有 {pronunciations} 個項目"
            ),
            Self::InvalidHeaderKey(key) => {
                write!(formatter, "鍵位表頭項目必須是單一 ASCII 字元：{key:?}")
            }
            Self::DuplicateHeaderKey(key) => write!(formatter, "鍵位表頭含重複項目：{key}"),
            Self::InvalidEntry { line, reason } => {
                write!(formatter, "字庫第 {line} 行格式錯誤：{reason}")
            }
        }
    }
}

impl fmt::Display for PinyinEntryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingCandidates => formatter.write_str("缺少候選字"),
            Self::UnknownCodeKey(key) => write!(formatter, "字碼含表頭未定義的鍵位：{key}"),
        }
    }
}

impl std::error::Error for PinyinDictionaryError {}

impl std::error::Error for PinyinEntryError {}

impl PinyinDictionary {
    /// Parses UTF-8 text in the `pinyi.txt` version 0.01 format.
    ///
    /// The parser accepts LF and CRLF line endings and keeps source row order.
    pub fn from_text(source: &str) -> Result<Self, PinyinDictionaryError> {
        let mut lines = source.lines().enumerate();
        let Some((_, version)) = lines.next() else {
            return Err(PinyinDictionaryError::MissingVersion);
        };
        if version != FORMAT_VERSION {
            return Err(PinyinDictionaryError::UnsupportedVersion(
                version.to_owned(),
            ));
        }

        let Some((_, code_header)) = lines.next() else {
            return Err(PinyinDictionaryError::MissingCodeHeader);
        };
        let Some((_, pronunciation_header)) = lines.next() else {
            return Err(PinyinDictionaryError::MissingPronunciationHeader);
        };

        let keys = code_header.split_whitespace().collect::<Vec<_>>();
        let pronunciations = pronunciation_header.split_whitespace().collect::<Vec<_>>();
        if keys.is_empty() {
            return Err(PinyinDictionaryError::EmptyCodeHeader);
        }
        if pronunciations.is_empty() {
            return Err(PinyinDictionaryError::EmptyPronunciationHeader);
        }
        if keys.len() != pronunciations.len() {
            return Err(PinyinDictionaryError::HeaderLengthMismatch {
                keys: keys.len(),
                pronunciations: pronunciations.len(),
            });
        }

        let mut key_to_pronunciation = HashMap::with_capacity(keys.len());
        for (key, pronunciation) in keys.into_iter().zip(pronunciations) {
            let mut characters = key.chars();
            let Some(character) = characters.next() else {
                return Err(PinyinDictionaryError::InvalidHeaderKey(key.to_owned()));
            };
            if !character.is_ascii() || characters.next().is_some() {
                return Err(PinyinDictionaryError::InvalidHeaderKey(key.to_owned()));
            }
            if key_to_pronunciation
                .insert(character, pronunciation.to_owned())
                .is_some()
            {
                return Err(PinyinDictionaryError::DuplicateHeaderKey(character));
            }
        }

        let mut dictionary = Self {
            entries: HashMap::new(),
            rows: Vec::new(),
            reverse_index: HashMap::new(),
            key_to_pronunciation: HashMap::new(),
        };

        for (zero_based_line, line) in lines {
            let line_number = zero_based_line + 1;
            let mut fields = line.split_whitespace();
            let Some(code) = fields.next() else {
                continue;
            };
            let candidates = fields.map(str::to_owned).collect::<Vec<_>>();
            if candidates.is_empty() {
                return Err(PinyinDictionaryError::InvalidEntry {
                    line: line_number,
                    reason: PinyinEntryError::MissingCandidates,
                });
            }

            let mut pronunciation = String::new();
            for key in code.chars() {
                let Some(symbol) = key_to_pronunciation.get(&key) else {
                    return Err(PinyinDictionaryError::InvalidEntry {
                        line: line_number,
                        reason: PinyinEntryError::UnknownCodeKey(key),
                    });
                };
                pronunciation.push_str(symbol);
            }

            for candidate in &candidates {
                let candidate_pronunciations = dictionary
                    .reverse_index
                    .entry(candidate.clone())
                    .or_default();
                if !candidate_pronunciations.contains(&pronunciation) {
                    candidate_pronunciations.push(pronunciation.clone());
                }
            }

            dictionary.rows.push(PinyinRow {
                candidates: candidates.clone(),
            });
            // The source format can repeat a code. UCL_LIU resolves direct code
            // lookup with the last row, while same-sound lookup sees every row.
            dictionary.entries.insert(code.to_owned(), candidates);
        }

        dictionary.key_to_pronunciation = key_to_pronunciation;

        Ok(dictionary)
    }

    /// Returns candidates for an exact code, preserving that row's file order.
    pub fn lookup(&self, code: &str) -> Option<&[String]> {
        self.entries.get(code).map(Vec::as_slice)
    }

    /// Returns the distinct Zhuyin pronunciations recorded for an exact candidate.
    pub fn pronunciations_for(&self, candidate: &str) -> Option<&[String]> {
        self.reverse_index.get(candidate).map(Vec::as_slice)
    }

    /// Converts physical keys to the Zhuyin symbols declared by the source header.
    pub fn display_code(&self, code: &str) -> String {
        let mut display = String::new();
        for key in code.chars() {
            if let Some(symbol) = self.key_to_pronunciation.get(&key.to_ascii_lowercase()) {
                display.push_str(symbol);
            } else {
                display.push(key);
            }
        }
        display
    }

    /// Returns same-sound candidates in source behavior order.
    ///
    /// Matching rows are ordered by the queried candidate's position in each
    /// row. Rows with equal positions keep their original file order, and
    /// repeated candidates are returned only once at their first occurrence.
    pub fn same_sound_candidates(&self, candidate: &str) -> Vec<&str> {
        let mut matching_rows = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(source_order, row)| {
                row.candidates
                    .iter()
                    .position(|value| value == candidate)
                    .map(|position| (position, source_order, row))
            })
            .collect::<Vec<_>>();
        matching_rows.sort_by_key(|(position, source_order, _)| (*position, *source_order));

        let mut seen = HashSet::new();
        let mut result = Vec::new();
        for (_, _, row) in matching_rows {
            for value in &row.candidates {
                if seen.insert(value.as_str()) {
                    result.push(value.as_str());
                }
            }
        }
        result
    }
}
