use liuflow::core::exclusions::{ExclusionReason, ExclusionRules};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, HANDLE, HWND, SetLastError},
    System::Threading::{
        GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    },
    UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId, IsWindow,
    },
};

use super::own_edit;

const MAX_METADATA_BUFFER: usize = 32_768;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) enum ExclusionDecision {
    Allowed,
    Excluded(ExclusionReason),
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ForegroundIdentity {
    window: HWND,
    thread_id: u32,
    process_id: u32,
}

struct ForegroundMetadata {
    process_path: String,
    title: String,
}

struct OwnedProcessHandle(HANDLE);

impl Drop for OwnedProcessHandle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn query_process_image_path(process_id: u32) -> Option<String> {
    if process_id == 0 {
        return None;
    }

    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id) };
    if process == 0 {
        return None;
    }
    let _process = OwnedProcessHandle(process);

    let mut buffer = vec![0u16; MAX_METADATA_BUFFER];
    let mut length = buffer.len() as u32;
    let succeeded =
        unsafe { QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut length) };
    if succeeded == 0 {
        return None;
    }

    decode_utf16_buffer(&buffer, length as usize)
}

fn query_window_title(window: HWND) -> Option<String> {
    if window == 0 || unsafe { IsWindow(window) } == 0 {
        return None;
    }

    let mut buffer = vec![0u16; MAX_METADATA_BUFFER];
    unsafe { SetLastError(0) };
    let copied = unsafe { GetWindowTextW(window, buffer.as_mut_ptr(), buffer.len() as i32) };
    if copied < 0 {
        return None;
    }
    if copied == 0 {
        if unsafe { GetLastError() } != 0 || unsafe { IsWindow(window) } == 0 {
            return None;
        }
        return Some(String::new());
    }

    decode_utf16_buffer(&buffer, copied as usize)
}

fn decode_utf16_buffer(buffer: &[u16], used: usize) -> Option<String> {
    if used >= buffer.len().saturating_sub(1) {
        return None;
    }
    String::from_utf16(buffer.get(..used)?).ok()
}

fn classify_foreground<I, T, M>(
    rules: &ExclusionRules,
    current_process_id: u32,
    mut identity: I,
    mut trusted_own_focus: T,
    mut metadata: M,
) -> ExclusionDecision
where
    I: FnMut() -> Option<ForegroundIdentity>,
    T: FnMut(ForegroundIdentity) -> bool,
    M: FnMut(ForegroundIdentity) -> Option<ForegroundMetadata>,
{
    if rules.is_empty() {
        return ExclusionDecision::Allowed;
    }

    let Some(initial_identity) = identity() else {
        return ExclusionDecision::Unavailable;
    };
    if initial_identity.window == 0
        || initial_identity.thread_id == 0
        || initial_identity.process_id == 0
    {
        return ExclusionDecision::Unavailable;
    }
    let is_own_process = initial_identity.process_id == current_process_id;
    if is_own_process && !trusted_own_focus(initial_identity) {
        return ExclusionDecision::Unavailable;
    }

    let Some(metadata) = metadata(initial_identity) else {
        return ExclusionDecision::Unavailable;
    };
    if identity() != Some(initial_identity)
        || (is_own_process && !trusted_own_focus(initial_identity))
    {
        return ExclusionDecision::Unavailable;
    }

    match rules.exclusion_reason(&metadata.process_path, &metadata.title) {
        Some(reason) => ExclusionDecision::Excluded(reason),
        None => ExclusionDecision::Allowed,
    }
}

pub(in crate::platform::windows) fn current_exclusion_decision(
    rules: &ExclusionRules,
) -> ExclusionDecision {
    if rules.is_empty() {
        return ExclusionDecision::Allowed;
    }

    classify_foreground(
        rules,
        unsafe { GetCurrentProcessId() },
        current_foreground_identity,
        |identity| {
            own_edit::has_trusted_editor_focus(
                identity.window,
                identity.thread_id,
                identity.process_id,
            )
        },
        |identity| {
            Some(ForegroundMetadata {
                process_path: query_process_image_path(identity.process_id)?,
                title: query_window_title(identity.window)?,
            })
        },
    )
}

fn current_foreground_identity() -> Option<ForegroundIdentity> {
    let window = unsafe { GetForegroundWindow() };
    if window == 0 {
        return None;
    }

    let mut process_id = 0u32;
    let thread_id = unsafe { GetWindowThreadProcessId(window, &mut process_id) };
    if thread_id == 0 || process_id == 0 {
        return None;
    }

    Some(ForegroundIdentity {
        window,
        thread_id,
        process_id,
    })
}

#[cfg(test)]
mod tests;
