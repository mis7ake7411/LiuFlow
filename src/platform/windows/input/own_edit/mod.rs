use std::{cell::RefCell, marker::PhantomData, rc::Rc};

use windows_sys::Win32::{
    Foundation::HWND,
    System::Threading::{GetCurrentProcessId, GetCurrentThreadId},
    UI::WindowsAndMessaging::{
        GUITHREADINFO, GWL_STYLE, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetParent,
        GetWindowLongW, GetWindowThreadProcessId, IsChild, IsWindow, WS_CHILD,
    },
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) struct EditorPermit {
    pub(super) owner: HWND,
    pub(super) candidate: HWND,
    process_id: u32,
    pub(super) thread_id: u32,
    nonce: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) enum RegistrationError {
    NullWindow,
    InvalidWindow,
    WrongProcessOrThread,
    OwnerIsChild,
    CandidateNotDirectEditChild,
    RegistryExhausted,
}

struct Registry {
    next_nonce: Option<u64>,
    current: Option<EditorPermit>,
}

impl Registry {
    const fn new() -> Self {
        Self {
            next_nonce: Some(1),
            current: None,
        }
    }

    fn install(
        &mut self,
        owner: HWND,
        candidate: HWND,
        process_id: u32,
        thread_id: u32,
    ) -> Option<EditorPermit> {
        let nonce = self.next_nonce?;
        self.next_nonce = nonce.checked_add(1);
        let permit = EditorPermit {
            owner,
            candidate,
            process_id,
            thread_id,
            nonce,
        };
        self.current = Some(permit);
        Some(permit)
    }

    fn revoke_if_current(&mut self, permit: EditorPermit) {
        if self.current == Some(permit) {
            self.current = None;
        }
    }
}

thread_local! {
    static REGISTRY: RefCell<Registry> = const { RefCell::new(Registry::new()) };
}

pub(in crate::platform::windows) struct EditorRegistration {
    permit: EditorPermit,
    _not_send: PhantomData<Rc<()>>,
}

impl Drop for EditorRegistration {
    fn drop(&mut self) {
        let _ = REGISTRY.try_with(|registry| {
            registry.borrow_mut().revoke_if_current(self.permit);
        });
    }
}

pub(in crate::platform::windows) fn register_editor(
    owner: HWND,
    candidate: HWND,
) -> Result<EditorRegistration, RegistrationError> {
    let (process_id, thread_id) = validate_editor_windows(owner, candidate)?;
    let permit = REGISTRY
        .with(|registry| {
            registry
                .borrow_mut()
                .install(owner, candidate, process_id, thread_id)
        })
        .ok_or(RegistrationError::RegistryExhausted)?;

    Ok(EditorRegistration {
        permit,
        _not_send: PhantomData,
    })
}

pub(super) fn current_editor_for_owner(owner: HWND) -> Option<EditorPermit> {
    if owner == 0 {
        return None;
    }
    REGISTRY.with(|registry| {
        registry
            .borrow()
            .current
            .filter(|permit| permit.owner == owner)
    })
}

pub(super) fn is_current_permit(permit: EditorPermit) -> bool {
    REGISTRY.with(|registry| registry.borrow().current == Some(permit))
}

pub(super) fn editor_windows_are_current(permit: EditorPermit) -> bool {
    let current_process_id = unsafe { GetCurrentProcessId() };
    let current_thread_id = unsafe { GetCurrentThreadId() };
    if current_process_id != permit.process_id || current_thread_id != permit.thread_id {
        return false;
    }

    validate_editor_windows(permit.owner, permit.candidate).is_ok_and(|(process_id, thread_id)| {
        process_id == permit.process_id && thread_id == permit.thread_id
    })
}

pub(super) fn has_trusted_editor_focus(
    foreground: HWND,
    foreground_thread_id: u32,
    foreground_process_id: u32,
) -> bool {
    let Some(permit) = current_editor_for_owner(foreground) else {
        return false;
    };
    if foreground_process_id != permit.process_id
        || foreground_thread_id != permit.thread_id
        || !editor_windows_are_current(permit)
        || unsafe { GetForegroundWindow() } != foreground
    {
        return false;
    }

    let mut information: GUITHREADINFO = unsafe { std::mem::zeroed() };
    information.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
    if unsafe { GetGUIThreadInfo(foreground_thread_id, &mut information) } == 0
        || information.hwndFocus == 0
    {
        return false;
    }

    let focused = information.hwndFocus;
    let mut focused_process_id = 0u32;
    let focused_thread_id = unsafe { GetWindowThreadProcessId(focused, &mut focused_process_id) };
    let focused_is_owned = focused == foreground || unsafe { IsChild(foreground, focused) } != 0;
    if !focused_is_owned
        || focused_process_id != permit.process_id
        || focused_thread_id != permit.thread_id
        || unsafe { GetForegroundWindow() } != foreground
    {
        return false;
    }

    is_current_permit(permit) && editor_windows_are_current(permit)
}

fn validate_editor_windows(owner: HWND, candidate: HWND) -> Result<(u32, u32), RegistrationError> {
    if owner == 0 || candidate == 0 {
        return Err(RegistrationError::NullWindow);
    }
    if unsafe { IsWindow(owner) } == 0 || unsafe { IsWindow(candidate) } == 0 {
        return Err(RegistrationError::InvalidWindow);
    }

    let current_process_id = unsafe { GetCurrentProcessId() };
    let current_thread_id = unsafe { GetCurrentThreadId() };
    let mut owner_process_id = 0u32;
    let owner_thread_id = unsafe { GetWindowThreadProcessId(owner, &mut owner_process_id) };
    let mut candidate_process_id = 0u32;
    let candidate_thread_id =
        unsafe { GetWindowThreadProcessId(candidate, &mut candidate_process_id) };
    if owner_process_id != current_process_id
        || candidate_process_id != current_process_id
        || owner_thread_id != current_thread_id
        || candidate_thread_id != current_thread_id
    {
        return Err(RegistrationError::WrongProcessOrThread);
    }

    let owner_style = unsafe { GetWindowLongW(owner, GWL_STYLE) as u32 };
    let candidate_style = unsafe { GetWindowLongW(candidate, GWL_STYLE) as u32 };
    if owner_style & WS_CHILD != 0 {
        return Err(RegistrationError::OwnerIsChild);
    }
    if unsafe { GetParent(candidate) } != owner
        || candidate_style & WS_CHILD == 0
        || class_name(candidate).as_deref() != Some("Edit")
    {
        return Err(RegistrationError::CandidateNotDirectEditChild);
    }

    Ok((current_process_id, current_thread_id))
}

fn class_name(window: HWND) -> Option<String> {
    let mut buffer = [0u16; 64];
    let copied = unsafe { GetClassNameW(window, buffer.as_mut_ptr(), buffer.len() as i32) };
    if copied <= 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buffer[..copied as usize]))
}

#[cfg(test)]
mod tests;
