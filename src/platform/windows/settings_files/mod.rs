use std::path::{Path, PathBuf};

use liuflow::core::settings::Settings;

use super::file_storage::FileSnapshot;

#[cfg(test)]
mod tests;

pub(super) struct LoadedSettings {
    pub(super) settings: Settings,
    pub(super) file: SettingsFile,
    pub(super) warning: Option<String>,
}

#[derive(Debug)]
pub(super) struct SettingsFile {
    path: PathBuf,
    snapshot: Option<FileSnapshot>,
    blocked_reason: Option<String>,
}

impl SettingsFile {
    pub(super) fn blocked(path: PathBuf, reason: String) -> Self {
        Self {
            path,
            snapshot: None,
            blocked_reason: Some(reason),
        }
    }

    fn from_snapshot(snapshot: FileSnapshot) -> Self {
        let path = snapshot.path().to_path_buf();
        Self {
            path,
            snapshot: Some(snapshot),
            blocked_reason: None,
        }
    }

    fn blocked_snapshot(snapshot: FileSnapshot, reason: String) -> Self {
        let path = snapshot.path().to_path_buf();
        Self {
            path,
            snapshot: Some(snapshot),
            blocked_reason: Some(reason),
        }
    }

    #[cfg(test)]
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn save(&mut self, settings: &Settings) -> Result<(), String> {
        if let Some(reason) = &self.blocked_reason {
            return Err(session_only_error(
                &self.path,
                format!("載入時已停用保存，必須重新啟動後才能重試：{reason}"),
            ));
        }

        let contents = settings
            .to_json_string()
            .map_err(|error| session_only_error(&self.path, format!("設定值無效：{error}")))?;

        let Some(snapshot) = self.snapshot.as_mut() else {
            return Err(session_only_error(
                &self.path,
                "沒有可用的檔案快照".to_owned(),
            ));
        };

        snapshot
            .save(contents.as_bytes())
            .map_err(|error| session_only_error(&self.path, error.to_string()))
    }
}

pub(super) fn settings_path(executable: &Path) -> PathBuf {
    executable.with_file_name("liuflow.json")
}

pub(super) fn load(executable: &Path) -> LoadedSettings {
    let path = settings_path(executable);
    match FileSnapshot::load(&path) {
        Ok(snapshot) => load_snapshot(snapshot),
        Err(error) => load_error(path, error.to_string()),
    }
}

fn load_snapshot(snapshot: FileSnapshot) -> LoadedSettings {
    let Some(bytes) = snapshot.original_bytes() else {
        return LoadedSettings {
            settings: Settings::default(),
            file: SettingsFile::from_snapshot(snapshot),
            warning: None,
        };
    };

    let path = snapshot.path().to_path_buf();
    let parsed = std::str::from_utf8(bytes)
        .map_err(|error| format!("設定檔不是有效的 UTF-8：{error}"))
        .and_then(|source| Settings::from_json_str(source).map_err(|error| error.to_string()));

    match parsed {
        Ok(settings) => LoadedSettings {
            settings,
            file: SettingsFile::from_snapshot(snapshot),
            warning: None,
        },
        Err(reason) => {
            let warning = load_warning(&path, &reason);
            LoadedSettings {
                settings: Settings::default(),
                file: SettingsFile::blocked_snapshot(snapshot, reason),
                warning: Some(warning),
            }
        }
    }
}

fn load_error(path: PathBuf, reason: String) -> LoadedSettings {
    let warning = load_warning(&path, &reason);
    LoadedSettings {
        settings: Settings::default(),
        file: SettingsFile::blocked(path, reason),
        warning: Some(warning),
    }
}

fn load_warning(path: &Path, reason: &str) -> String {
    format!(
        "無法讀取設定檔 {}，本次使用預設值且暫停保存：{reason}",
        path.display()
    )
}

fn session_only_error(path: &Path, reason: String) -> String {
    format!(
        "偏好設定僅在本次工作階段生效；無法保存設定檔 {}：{reason}",
        path.display()
    )
}
