use std::{
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use windows_sys::Win32::{
    Foundation::GetLastError,
    Storage::FileSystem::{MoveFileW, ReplaceFileW},
};

#[cfg(test)]
mod tests;

const TEMP_FILE_ATTEMPTS: usize = 128;
const ERROR_UNABLE_TO_REMOVE_REPLACED: i32 = 1175;
const ERROR_UNABLE_TO_MOVE_REPLACEMENT: i32 = 1176;
const ERROR_UNABLE_TO_MOVE_REPLACEMENT_2: i32 = 1177;

static NEXT_TEMP_FILE_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Debug)]
pub(super) struct CustomDictionarySnapshot {
    path: PathBuf,
    original: Option<Vec<u8>>,
}

impl CustomDictionarySnapshot {
    pub(super) fn load(path: impl AsRef<Path>) -> Result<Self, CustomDictionaryStorageError> {
        let path = path.as_ref().to_path_buf();
        let original = read_optional(&path, "read")?;
        Ok(Self { path, original })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn original_bytes(&self) -> Option<&[u8]> {
        self.original.as_deref()
    }

    pub(super) fn save(&mut self, bytes: &[u8]) -> Result<(), CustomDictionaryStorageError> {
        let current = read_optional(&self.path, "check for external changes")?;
        if current.as_deref() != self.original.as_deref() {
            return Err(CustomDictionaryStorageError::Conflict {
                path: self.path.clone(),
                expected_len: self.original.as_ref().map(Vec::len),
                actual_len: current.as_ref().map(Vec::len),
            });
        }

        let (temporary_path, mut temporary_file) = create_temporary_file(&self.path)?;
        if let Err(source) = temporary_file.write_all(bytes) {
            drop(temporary_file);
            let recovery_path = remove_temporary_file(&temporary_path);
            return Err(CustomDictionaryStorageError::io(
                "write temporary file",
                temporary_path,
                source,
                recovery_path,
            ));
        }
        if let Err(source) = temporary_file.flush() {
            drop(temporary_file);
            let recovery_path = remove_temporary_file(&temporary_path);
            return Err(CustomDictionaryStorageError::io(
                "flush temporary file",
                temporary_path,
                source,
                recovery_path,
            ));
        }
        if let Err(source) = temporary_file.sync_all() {
            drop(temporary_file);
            let recovery_path = remove_temporary_file(&temporary_path);
            return Err(CustomDictionaryStorageError::io(
                "sync temporary file",
                temporary_path,
                source,
                recovery_path,
            ));
        }
        drop(temporary_file);

        let temporary_wide = wide_path(&temporary_path);
        let target_wide = wide_path(&self.path);
        let replacing_existing = self.original.is_some();
        let succeeded = unsafe {
            if replacing_existing {
                ReplaceFileW(
                    target_wide.as_ptr(),
                    temporary_wide.as_ptr(),
                    std::ptr::null(),
                    0,
                    std::ptr::null(),
                    std::ptr::null(),
                )
            } else {
                MoveFileW(temporary_wide.as_ptr(), target_wide.as_ptr())
            }
        };

        if succeeded == 0 {
            let code = unsafe { GetLastError() };
            let source = io::Error::from_raw_os_error(code as i32);
            let operation = if replacing_existing {
                "replace custom dictionary"
            } else {
                "move custom dictionary into place"
            };
            let recovery_path = if replacing_existing && is_partial_replace_error(&source) {
                Some(temporary_path)
            } else {
                remove_temporary_file(&temporary_path)
            };
            return Err(CustomDictionaryStorageError::io(
                operation,
                self.path.clone(),
                source,
                recovery_path,
            ));
        }

        self.original = Some(bytes.to_vec());
        Ok(())
    }
}

#[derive(Debug)]
pub(super) enum CustomDictionaryStorageError {
    Io {
        operation: &'static str,
        path: PathBuf,
        source: io::Error,
        recovery_path: Option<PathBuf>,
    },
    Conflict {
        path: PathBuf,
        expected_len: Option<usize>,
        actual_len: Option<usize>,
    },
}

impl CustomDictionaryStorageError {
    fn io(
        operation: &'static str,
        path: PathBuf,
        source: io::Error,
        recovery_path: Option<PathBuf>,
    ) -> Self {
        Self::Io {
            operation,
            path,
            source,
            recovery_path,
        }
    }
}

impl std::fmt::Display for CustomDictionaryStorageError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io {
                operation,
                path,
                source,
                recovery_path,
            } => {
                write!(formatter, "failed to {operation} {path:?}: {source}")?;
                if let Some(recovery_path) = recovery_path {
                    write!(
                        formatter,
                        "; temporary data was retained at {recovery_path:?}"
                    )?;
                }
                Ok(())
            }
            Self::Conflict {
                path,
                expected_len,
                actual_len,
            } => write!(
                formatter,
                "custom dictionary changed since it was loaded at {path:?} (expected {}, found {}); reload it before saving",
                describe_snapshot_len(*expected_len),
                describe_snapshot_len(*actual_len),
            ),
        }
    }
}

impl std::error::Error for CustomDictionaryStorageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Conflict { .. } => None,
        }
    }
}

fn describe_snapshot_len(length: Option<usize>) -> String {
    match length {
        Some(length) => format!("{length} bytes"),
        None => "no file".to_owned(),
    }
}

fn read_optional(
    path: &Path,
    operation: &'static str,
) -> Result<Option<Vec<u8>>, CustomDictionaryStorageError> {
    match fs::read(path) {
        Ok(contents) => Ok(Some(contents)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(source) => Err(CustomDictionaryStorageError::io(
            operation,
            path.to_path_buf(),
            source,
            None,
        )),
    }
}

fn create_temporary_file(target: &Path) -> Result<(PathBuf, File), CustomDictionaryStorageError> {
    let parent = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let base_name = target
        .file_name()
        .unwrap_or_else(|| OsStr::new("custom.json"));
    let mut last_candidate = parent.join(base_name);

    for _ in 0..TEMP_FILE_ATTEMPTS {
        let mut temporary_name: OsString = base_name.to_os_string();
        temporary_name.push(format!(
            ".liuflow-{}-{}.tmp",
            std::process::id(),
            NEXT_TEMP_FILE_ID.fetch_add(1, Ordering::Relaxed)
        ));
        last_candidate = parent.join(temporary_name);

        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&last_candidate)
        {
            Ok(file) => return Ok((last_candidate, file)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(source) => {
                return Err(CustomDictionaryStorageError::io(
                    "create temporary file",
                    last_candidate,
                    source,
                    None,
                ));
            }
        }
    }

    Err(CustomDictionaryStorageError::io(
        "create temporary file",
        last_candidate,
        io::Error::new(
            ErrorKind::AlreadyExists,
            "could not reserve a unique temporary file name",
        ),
        None,
    ))
}

fn remove_temporary_file(path: &Path) -> Option<PathBuf> {
    match fs::remove_file(path) {
        Ok(()) => None,
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(_) => Some(path.to_path_buf()),
    }
}

fn is_partial_replace_error(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(ERROR_UNABLE_TO_REMOVE_REPLACED)
            | Some(ERROR_UNABLE_TO_MOVE_REPLACEMENT)
            | Some(ERROR_UNABLE_TO_MOVE_REPLACEMENT_2)
    )
}

fn wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}
