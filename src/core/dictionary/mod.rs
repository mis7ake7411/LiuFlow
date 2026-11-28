use std::{collections::HashMap, fmt, fs, io, path::Path};

use super::custom_dictionary::{CustomDictionary, CustomDictionaryError};

/// The source dictionary is an external local file and is never copied into the binary.
#[derive(Debug, Default)]
pub struct Dictionary {
    entries: HashMap<String, Vec<String>>,
    reverse_index: HashMap<String, String>,
    code_aliases: HashMap<String, String>,
}

#[derive(Debug)]
pub enum DictionaryError {
    Io(io::Error),
    InvalidJson,
    InvalidSchema(&'static str),
}

impl fmt::Display for DictionaryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "無法讀取字庫檔案：{error}"),
            Self::InvalidJson => formatter.write_str("字庫不是有效的 JSON"),
            Self::InvalidSchema(message) => write!(formatter, "字庫格式錯誤：{message}"),
        }
    }
}

impl std::error::Error for DictionaryError {}

impl Dictionary {
    pub fn from_json_str(source: &str) -> Result<Self, DictionaryError> {
        let root: serde_json::Value =
            serde_json::from_str(source).map_err(|_| DictionaryError::InvalidJson)?;
        let root = root
            .as_object()
            .ok_or(DictionaryError::InvalidSchema("頂層必須是物件"))?;
        let definitions = root
            .get("chardefs")
            .and_then(serde_json::Value::as_object)
            .ok_or(DictionaryError::InvalidSchema("缺少 chardefs 物件"))?;

        let mut entries = HashMap::with_capacity(definitions.len());
        let mut reverse_index: HashMap<String, String> = HashMap::with_capacity(definitions.len());
        let mut code_aliases: HashMap<String, String> = HashMap::with_capacity(definitions.len());
        for (code, raw_candidates) in definitions {
            let normalized_code = code.to_ascii_lowercase();
            let candidates = raw_candidates
                .as_array()
                .ok_or(DictionaryError::InvalidSchema("每個字碼的候選值必須是陣列"))?;
            let mut values = Vec::with_capacity(candidates.len());
            for candidate in candidates {
                values.push(
                    candidate
                        .as_str()
                        .ok_or(DictionaryError::InvalidSchema("候選值必須是字串"))?
                        .to_owned(),
                );
            }

            for (index, candidate) in values.iter().enumerate() {
                let representation = if index == 0 {
                    normalized_code.clone()
                } else {
                    format!("{normalized_code}{index}")
                };
                let mut records_alias = false;
                if let Some(current) = reverse_index.get_mut(candidate) {
                    if representation.len() < current.len() {
                        *current = representation.clone();
                        records_alias = true;
                    }
                } else {
                    reverse_index.insert(candidate.clone(), representation.clone());
                    records_alias = true;
                }
                if records_alias {
                    code_aliases.insert(representation, candidate.clone());
                }
            }

            entries.insert(normalized_code, values);
        }

        Ok(Self {
            entries,
            reverse_index,
            code_aliases,
        })
    }

    /// Merges a UCL-style custom dictionary after the existing candidates.
    pub fn merge_custom_json_str(&mut self, source: &str) -> Result<(), DictionaryError> {
        let custom_dictionary = CustomDictionary::parse(source).map_err(|error| match error {
            CustomDictionaryError::InvalidJson => DictionaryError::InvalidJson,
            CustomDictionaryError::InvalidSchema(message) => {
                DictionaryError::InvalidSchema(message)
            }
            CustomDictionaryError::InvalidCode => {
                DictionaryError::InvalidSchema("自訂字碼必須是 1 到 5 個 ASCII 字元")
            }
            CustomDictionaryError::EmptyCandidate => {
                DictionaryError::InvalidSchema("候選值不能是空字串")
            }
            CustomDictionaryError::ItemNotFound => {
                DictionaryError::InvalidSchema("找不到要修改的候選")
            }
        })?;

        for (code, candidates) in custom_dictionary.iter() {
            let entry = self.entries.entry(code.to_owned()).or_default();
            for candidate in candidates {
                if entry.contains(candidate) {
                    continue;
                }

                let index = entry.len();
                let representation = if index == 0 {
                    code.to_owned()
                } else {
                    format!("{code}{index}")
                };
                entry.push(candidate.to_owned());

                let should_replace = self
                    .reverse_index
                    .get(candidate)
                    .map(|current| representation.len() < current.len())
                    .unwrap_or(true);
                if should_replace {
                    self.reverse_index
                        .insert(candidate.to_owned(), representation.clone());
                    self.code_aliases
                        .insert(representation, candidate.to_owned());
                }
            }
        }

        Ok(())
    }

    pub fn from_path(path: impl AsRef<Path>) -> Result<Self, DictionaryError> {
        let source = fs::read_to_string(path).map_err(DictionaryError::Io)?;
        Self::from_json_str(&source)
    }

    /// Looks up a case-insensitive ASCII code of one to five characters.
    pub fn lookup(&self, code: &str) -> Option<&[String]> {
        if !(1..=5).contains(&code.len()) || !code.is_ascii() {
            return None;
        }

        let normalized = code.to_ascii_lowercase();
        if let Some(candidates) = self.entries.get(&normalized) {
            return Some(candidates);
        }
        if normalized.len() < 2 {
            return None;
        }

        let (base, suffix) = normalized.split_at(normalized.len() - 1);
        let index = match suffix {
            "v" => 1,
            "r" => 2,
            "s" => 3,
            "f" => 4,
            _ => return None,
        };
        self.entries
            .get(base)
            .and_then(|candidates| candidates.get(index..=index))
    }

    /// Returns the shortest code representation for an exact candidate string.
    ///
    /// Candidate position zero uses the raw code; later positions append their
    /// decimal, zero-based index. Equal-length representations keep the first
    /// form encountered while loading the JSON.
    pub fn shortest_code_for(&self, candidate: &str) -> Option<&str> {
        self.reverse_index.get(candidate).map(String::as_str)
    }

    pub(super) fn selected_candidate_for(&self, code: &str) -> Option<&str> {
        let normalized = code.to_ascii_lowercase();
        if let Some(candidate) = self.code_aliases.get(&normalized) {
            return Some(candidate);
        }
        if let Some(candidates) = self.entries.get(&normalized) {
            return candidates.first().map(String::as_str);
        }

        let suffix = normalized.chars().next_back()?;
        let index = match suffix {
            'v' => 1,
            'r' => 2,
            's' => 3,
            'f' => 4,
            'w' => 5,
            _ => return None,
        };
        let base = &normalized[..normalized.len() - 1];
        self.entries
            .get(base)
            .and_then(|candidates| candidates.get(index))
            .map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}
