use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use liuflow::core::dictionary::{Dictionary, DictionaryError};

#[cfg(test)]
mod tests;

#[derive(Debug, Eq, PartialEq)]
pub(super) enum CustomJsonLoad {
    Absent { path: PathBuf },
    Loaded { path: PathBuf },
    Ignored { path: PathBuf, reason: String },
}

pub(super) struct LoadedDictionary {
    pub(super) dictionary: Dictionary,
    pub(super) custom_json: CustomJsonLoad,
}

pub(super) fn custom_dictionary_path(executable: &Path) -> PathBuf {
    executable.with_file_name("custom.json")
}

pub(super) fn load_with_custom_json(
    base_path: &Path,
    executable: &Path,
) -> Result<LoadedDictionary, DictionaryError> {
    let mut dictionary = Dictionary::from_path(base_path)?;
    let custom_path = custom_dictionary_path(executable);
    let custom_json = match fs::read_to_string(&custom_path) {
        Ok(source) => match dictionary.merge_custom_json_str(&source) {
            Ok(()) => CustomJsonLoad::Loaded { path: custom_path },
            Err(error) => CustomJsonLoad::Ignored {
                path: custom_path,
                reason: error.to_string(),
            },
        },
        Err(error) if error.kind() == ErrorKind::NotFound => {
            CustomJsonLoad::Absent { path: custom_path }
        }
        Err(error) => CustomJsonLoad::Ignored {
            path: custom_path,
            reason: error.to_string(),
        },
    };

    Ok(LoadedDictionary {
        dictionary,
        custom_json,
    })
}
