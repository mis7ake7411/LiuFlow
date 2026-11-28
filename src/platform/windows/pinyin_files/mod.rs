use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use liuflow::core::pinyin::PinyinDictionary;

#[cfg(test)]
mod tests;

#[derive(Debug, Eq, PartialEq)]
pub(super) enum PinyinLoad {
    Absent { path: PathBuf },
    Loaded { path: PathBuf },
    Ignored { path: PathBuf, reason: String },
}

#[derive(Debug)]
pub(super) struct LoadedPinyin {
    pub(super) dictionary: Option<PinyinDictionary>,
    pub(super) status: PinyinLoad,
}

pub(super) fn load_optional(executable: &Path) -> LoadedPinyin {
    let path = executable.with_file_name("pinyi.txt");
    match fs::read_to_string(&path) {
        Ok(source) => match PinyinDictionary::from_text(&source) {
            Ok(dictionary) => LoadedPinyin {
                dictionary: Some(dictionary),
                status: PinyinLoad::Loaded { path },
            },
            Err(error) => LoadedPinyin {
                dictionary: None,
                status: PinyinLoad::Ignored {
                    path,
                    reason: error.to_string(),
                },
            },
        },
        Err(error) if error.kind() == ErrorKind::NotFound => LoadedPinyin {
            dictionary: None,
            status: PinyinLoad::Absent { path },
        },
        Err(error) => LoadedPinyin {
            dictionary: None,
            status: PinyinLoad::Ignored {
                path,
                reason: error.to_string(),
            },
        },
    }
}
