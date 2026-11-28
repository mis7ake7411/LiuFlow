use std::{collections::BTreeMap, fmt};

const INVALID_CODE_MESSAGE: &str = "自訂字碼必須是 1 到 5 個 ASCII 字元";

#[derive(Debug, Eq, PartialEq)]
pub enum CustomDictionaryError {
    InvalidJson,
    InvalidSchema(&'static str),
    InvalidCode,
    EmptyCandidate,
    ItemNotFound,
}

impl fmt::Display for CustomDictionaryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidJson => formatter.write_str("自訂字庫不是有效的 JSON"),
            Self::InvalidSchema(message) => write!(formatter, "自訂字庫格式錯誤：{message}"),
            Self::InvalidCode => formatter.write_str(INVALID_CODE_MESSAGE),
            Self::EmptyCandidate => formatter.write_str("自訂候選不能是空字串"),
            Self::ItemNotFound => formatter.write_str("找不到要修改的候選"),
        }
    }
}

impl std::error::Error for CustomDictionaryError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AddOutcome {
    Added,
    Duplicate,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReplaceOutcome {
    Replaced,
    Duplicate,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemoveOutcome {
    Removed,
    NotFound,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MoveOutcome {
    Moved,
    AtBoundary,
    NotFound,
}

/// 可編輯的 UCL 自訂字碼候選；字碼以小寫 ASCII 儲存。
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CustomDictionary {
    entries: BTreeMap<String, Vec<String>>,
}

impl CustomDictionary {
    /// 解析 UCL 格式的根物件，並合併大小寫相同的字碼及重複候選。
    ///
    /// 載入時允許既有空字串候選，以維持與字庫合併器相同的接受規則。
    pub fn parse(source: &str) -> Result<Self, CustomDictionaryError> {
        let root: serde_json::Value =
            serde_json::from_str(source).map_err(|_| CustomDictionaryError::InvalidJson)?;
        let definitions = root
            .as_object()
            .ok_or(CustomDictionaryError::InvalidSchema("頂層必須是物件"))?;

        let mut entries = BTreeMap::<String, Vec<String>>::new();
        for (code, raw_candidates) in definitions {
            let normalized_code = normalize_code(code)
                .map_err(|_| CustomDictionaryError::InvalidSchema(INVALID_CODE_MESSAGE))?;
            let candidates =
                raw_candidates
                    .as_array()
                    .ok_or(CustomDictionaryError::InvalidSchema(
                        "每個字碼的候選值必須是陣列",
                    ))?;
            let entry = entries.entry(normalized_code).or_default();
            for candidate in candidates {
                let candidate = candidate
                    .as_str()
                    .ok_or(CustomDictionaryError::InvalidSchema("候選值必須是字串"))?;
                if !entry.iter().any(|current| current == candidate) {
                    entry.push(candidate.to_owned());
                }
            }
        }

        Ok(Self { entries })
    }

    /// 將候選資料輸出為易讀的 UCL JSON。
    pub fn to_pretty_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(&self.entries)
    }

    /// 依字碼排序走訪候選清單；候選順序與資料模型一致。
    pub fn iter(&self) -> impl Iterator<Item = (&str, &[String])> {
        self.entries
            .iter()
            .map(|(code, candidates)| (code.as_str(), candidates.as_slice()))
    }

    /// 依字碼及候選順序走訪列資料；候選索引從零開始。
    pub fn rows(&self) -> impl Iterator<Item = (&str, usize, &str)> {
        self.entries.iter().flat_map(|(code, candidates)| {
            candidates
                .iter()
                .enumerate()
                .map(move |(index, candidate)| (code.as_str(), index, candidate.as_str()))
        })
    }

    /// 新增候選；已存在時回傳 `Duplicate` 且保留原資料。
    pub fn add(
        &mut self,
        code: &str,
        candidate: impl Into<String>,
    ) -> Result<AddOutcome, CustomDictionaryError> {
        let code = normalize_code(code)?;
        let candidate = candidate.into();
        validate_candidate(&candidate)?;

        let entry = self.entries.entry(code).or_default();
        if entry.contains(&candidate) {
            return Ok(AddOutcome::Duplicate);
        }
        entry.push(candidate);
        Ok(AddOutcome::Added)
    }

    /// 修改候選；舊列移除後，新值追加到目標字碼尾端。
    ///
    /// 若目標字碼已含有新值，回傳 `Duplicate` 並保留原資料。
    pub fn replace(
        &mut self,
        old_code: &str,
        candidate_index: usize,
        new_code: &str,
        candidate: impl Into<String>,
    ) -> Result<ReplaceOutcome, CustomDictionaryError> {
        let old_code = normalize_code(old_code)?;
        let new_code = normalize_code(new_code)?;
        let candidate = candidate.into();
        validate_candidate(&candidate)?;

        let Some(old_candidates) = self.entries.get(&old_code) else {
            return Err(CustomDictionaryError::ItemNotFound);
        };
        let Some(old_candidate) = old_candidates.get(candidate_index) else {
            return Err(CustomDictionaryError::ItemNotFound);
        };
        let already_present = self.entries.get(&new_code).is_some_and(|candidates| {
            candidates.iter().enumerate().any(|(index, existing)| {
                existing == &candidate
                    && !(old_code == new_code
                        && index == candidate_index
                        && old_candidate == &candidate)
            })
        });
        if already_present {
            return Ok(ReplaceOutcome::Duplicate);
        }

        let old_candidates = self
            .entries
            .get_mut(&old_code)
            .expect("old entry was checked above");
        old_candidates.remove(candidate_index);
        if old_candidates.is_empty() {
            self.entries.remove(&old_code);
        }
        self.entries.entry(new_code).or_default().push(candidate);
        Ok(ReplaceOutcome::Replaced)
    }

    /// 刪除一列；依 UCL 刪除行為，最後一列刪除後保留空候選清單。
    pub fn remove(
        &mut self,
        code: &str,
        candidate_index: usize,
    ) -> Result<RemoveOutcome, CustomDictionaryError> {
        let code = normalize_code(code)?;
        let Some(candidates) = self.entries.get_mut(&code) else {
            return Ok(RemoveOutcome::NotFound);
        };
        if candidate_index >= candidates.len() {
            return Ok(RemoveOutcome::NotFound);
        }
        candidates.remove(candidate_index);
        Ok(RemoveOutcome::Removed)
    }

    /// 將指定候選上移一列。
    pub fn move_up(
        &mut self,
        code: &str,
        candidate_index: usize,
    ) -> Result<MoveOutcome, CustomDictionaryError> {
        let code = normalize_code(code)?;
        let Some(candidates) = self.entries.get_mut(&code) else {
            return Ok(MoveOutcome::NotFound);
        };
        if candidate_index >= candidates.len() {
            return Ok(MoveOutcome::NotFound);
        }
        if candidate_index == 0 {
            return Ok(MoveOutcome::AtBoundary);
        }
        candidates.swap(candidate_index, candidate_index - 1);
        Ok(MoveOutcome::Moved)
    }

    /// 將指定候選下移一列。
    pub fn move_down(
        &mut self,
        code: &str,
        candidate_index: usize,
    ) -> Result<MoveOutcome, CustomDictionaryError> {
        let code = normalize_code(code)?;
        let Some(candidates) = self.entries.get_mut(&code) else {
            return Ok(MoveOutcome::NotFound);
        };
        if candidate_index >= candidates.len() {
            return Ok(MoveOutcome::NotFound);
        }
        if candidate_index + 1 == candidates.len() {
            return Ok(MoveOutcome::AtBoundary);
        }
        candidates.swap(candidate_index, candidate_index + 1);
        Ok(MoveOutcome::Moved)
    }

    /// 當所有字碼都沒有候選時回傳 `true`。
    pub fn is_empty(&self) -> bool {
        self.entries.values().all(Vec::is_empty)
    }
}

fn normalize_code(code: &str) -> Result<String, CustomDictionaryError> {
    if !(1..=5).contains(&code.len()) || !code.is_ascii() {
        return Err(CustomDictionaryError::InvalidCode);
    }
    Ok(code.to_ascii_lowercase())
}

fn validate_candidate(candidate: &str) -> Result<(), CustomDictionaryError> {
    if candidate.is_empty() {
        return Err(CustomDictionaryError::EmptyCandidate);
    }
    Ok(())
}
