use std::{collections::HashMap, fmt, fs, io, path::Path};

/// The source dictionary is an external local file and is never copied into the binary.
#[derive(Debug, Default)]
pub struct Dictionary {
    entries: HashMap<String, Vec<String>>,
    reverse_index: HashMap<String, String>,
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
                if let Some(current) = reverse_index.get_mut(candidate) {
                    if representation.len() < current.len() {
                        *current = representation;
                    }
                } else {
                    reverse_index.insert(candidate.clone(), representation);
                }
            }

            entries.insert(normalized_code, values);
        }

        Ok(Self {
            entries,
            reverse_index,
        })
    }

    /// Merges a UCL-style custom dictionary after the existing candidates.
    pub fn merge_custom_json_str(&mut self, source: &str) -> Result<(), DictionaryError> {
        let root: serde_json::Value =
            serde_json::from_str(source).map_err(|_| DictionaryError::InvalidJson)?;
        let definitions = root
            .as_object()
            .ok_or(DictionaryError::InvalidSchema("頂層必須是物件"))?;

        let mut custom_entries = Vec::with_capacity(definitions.len());
        for (code, raw_candidates) in definitions {
            if code.is_empty() || !code.is_ascii() || code.len() > 5 {
                return Err(DictionaryError::InvalidSchema(
                    "自訂字碼必須是 1 到 5 個 ASCII 字元",
                ));
            }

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
            custom_entries.push((code.to_ascii_lowercase(), values));
        }

        for (code, candidates) in custom_entries {
            let entry = self.entries.entry(code.clone()).or_default();
            for candidate in candidates {
                if entry.contains(&candidate) {
                    continue;
                }

                let index = entry.len();
                let representation = if index == 0 {
                    code.clone()
                } else {
                    format!("{code}{index}")
                };
                entry.push(candidate.clone());

                let should_replace = self
                    .reverse_index
                    .get(&candidate)
                    .map(|current| representation.len() < current.len())
                    .unwrap_or(true);
                if should_replace {
                    self.reverse_index.insert(candidate, representation);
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

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}
