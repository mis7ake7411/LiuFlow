use std::collections::HashMap;

#[cfg(windows)]
use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{CloseHandle, FILETIME, HANDLE},
    System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    },
};

pub(super) const UNKNOWN_EXE: &str = "unknown";

#[cfg(windows)]
const MAX_EXE_BASENAME_CHARS: usize = 128;
#[cfg(windows)]
const MAX_METADATA_BUFFER: usize = 32_768;
const MAX_CACHED_PROCESSES: usize = 128;

#[derive(Default)]
pub(super) struct ProcessNameCache {
    entries: HashMap<u32, CachedProcessName>,
}

struct CachedProcessName {
    creation_time: u64,
    basename: String,
}

impl ProcessNameCache {
    pub(super) fn get(&self, process_id: u32, creation_time: u64) -> Option<&str> {
        self.entries
            .get(&process_id)
            .filter(|entry| entry.creation_time == creation_time)
            .map(|entry| entry.basename.as_str())
    }

    pub(super) fn insert(&mut self, process_id: u32, creation_time: u64, basename: String) {
        if !self.entries.contains_key(&process_id) && self.entries.len() >= MAX_CACHED_PROCESSES {
            self.entries.clear();
        }
        self.entries.insert(
            process_id,
            CachedProcessName {
                creation_time,
                basename,
            },
        );
    }

    pub(super) fn resolve(&mut self, process_id: u32) -> String {
        if process_id == 0 {
            return UNKNOWN_EXE.to_owned();
        }

        #[cfg(windows)]
        {
            let Some(process) = OpenedProcess::open(process_id) else {
                return UNKNOWN_EXE.to_owned();
            };
            if let Some(cached) = self.get(process_id, process.creation_time) {
                return cached.to_owned();
            }
            let Some(basename) = process.exe_basename() else {
                return UNKNOWN_EXE.to_owned();
            };
            self.insert(process_id, process.creation_time, basename.clone());
            basename
        }

        #[cfg(not(windows))]
        {
            let _ = self;
            UNKNOWN_EXE.to_owned()
        }
    }
}

#[cfg(windows)]
struct OpenedProcess {
    handle: HANDLE,
    creation_time: u64,
}

#[cfg(windows)]
impl OpenedProcess {
    fn open(process_id: u32) -> Option<Self> {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id) };
        if handle == 0 {
            return None;
        }

        let mut creation = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut exit = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut kernel = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut user = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let succeeded =
            unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) };
        if succeeded == 0 {
            unsafe {
                CloseHandle(handle);
            }
            return None;
        }

        Some(Self {
            handle,
            creation_time: ((creation.dwHighDateTime as u64) << 32) | creation.dwLowDateTime as u64,
        })
    }

    fn exe_basename(&self) -> Option<String> {
        let mut buffer = vec![0u16; MAX_METADATA_BUFFER];
        let mut length = buffer.len() as u32;
        let succeeded =
            unsafe { QueryFullProcessImageNameW(self.handle, 0, buffer.as_mut_ptr(), &mut length) };
        if succeeded == 0 || length as usize > buffer.len() {
            return None;
        }

        let path = PathBuf::from(OsString::from_wide(&buffer[..length as usize]));
        let basename = path.file_name()?.to_string_lossy();
        let sanitized = sanitize_exe_basename(&basename);
        (!sanitized.is_empty()).then_some(sanitized)
    }
}

#[cfg(windows)]
impl Drop for OpenedProcess {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.handle);
        }
    }
}

#[cfg(windows)]
fn sanitize_exe_basename(basename: &str) -> String {
    let sanitized: String = basename
        .chars()
        .take(MAX_EXE_BASENAME_CHARS)
        .map(|ch| {
            if ch.is_control() || matches!(ch, '/' | '\\' | '\t' | '\r' | '\n') {
                '_'
            } else {
                ch
            }
        })
        .collect();
    if sanitized.trim().is_empty() {
        UNKNOWN_EXE.to_owned()
    } else {
        sanitized
    }
}
