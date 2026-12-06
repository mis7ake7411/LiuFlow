use std::collections::VecDeque;
use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::thread;
use std::time::Duration;
use windows::Win32::Foundation::HWND as UiaHwnd;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern,
    IUIAutomationTreeWalker, IUIAutomationValuePattern, UIA_AppBarControlTypeId,
    UIA_ButtonControlTypeId, UIA_ComboBoxControlTypeId, UIA_CustomControlTypeId,
    UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_IsReadOnlyAttributeId,
    UIA_PaneControlTypeId, UIA_TextControlTypeId, UIA_TextPatternId, UIA_ValuePatternId,
    UIA_WindowControlTypeId,
};
use windows_sys::Win32::Foundation::HWND;

mod selection;

pub(in crate::platform::windows) use selection::{
    CapturedSelection, SelectionError, SelectionToken, capture_selection, validate_selection,
};

const MAX_CACHED_ELEMENTS: usize = 64;
const MAX_ANCESTRY_DEPTH: usize = 64;
const PROBE_REPLY_TIMEOUT: Duration = Duration::from_millis(25);
const WORKER_START_TIMEOUT: Duration = Duration::from_millis(500);
const GUARDED_UNKNOWN_CONTROL_TYPES: &[i32] = &[
    UIA_TextControlTypeId.0 as i32,
    UIA_CustomControlTypeId.0 as i32,
    UIA_DocumentControlTypeId.0 as i32,
    UIA_WindowControlTypeId.0 as i32,
    UIA_PaneControlTypeId.0 as i32,
];
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct ElementToken(u64);

#[cfg(test)]
pub(super) const fn test_element_token(value: u64) -> ElementToken {
    ElementToken(value)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ProbeResult {
    Editable(ElementToken),
    Ineligible(ElementToken),
    Unknown(ElementToken),
    Unavailable,
    Timeout,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct EditProperties {
    control_type: Option<i32>,
    has_keyboard_focus: Option<bool>,
    is_enabled: Option<bool>,
    is_password: Option<bool>,
    value_is_read_only: Option<bool>,
    text_pattern_is_read_only: Option<bool>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum EditClassification {
    Editable,
    Ineligible,
    Unavailable,
}

fn classify_edit_properties(properties: EditProperties) -> EditClassification {
    if properties.has_keyboard_focus == Some(false)
        || properties.is_enabled == Some(false)
        || properties.is_password == Some(true)
        || properties.value_is_read_only == Some(true)
        || properties.text_pattern_is_read_only == Some(true)
    {
        return EditClassification::Ineligible;
    }

    let Some(control_type) = properties.control_type else {
        return EditClassification::Unavailable;
    };
    if is_supported_value_edit_control_type(control_type) {
        return match (
            properties.has_keyboard_focus,
            properties.is_enabled,
            properties.is_password,
            properties.value_is_read_only,
        ) {
            (Some(true), Some(true), Some(false), Some(false)) => EditClassification::Editable,
            _ => EditClassification::Unavailable,
        };
    }

    if is_guarded_unknown_control_type(control_type) {
        EditClassification::Unavailable
    } else {
        EditClassification::Ineligible
    }
}

fn classify_edit_properties_with_text_pattern(
    mut properties: EditProperties,
    read_text_pattern_is_read_only: impl FnOnce() -> Option<bool>,
) -> EditClassification {
    match classify_edit_properties(properties) {
        EditClassification::Editable => EditClassification::Editable,
        EditClassification::Ineligible => EditClassification::Ineligible,
        EditClassification::Unavailable => {
            properties.text_pattern_is_read_only = read_text_pattern_is_read_only();
            classify_edit_properties(properties)
        }
    }
}

fn is_supported_value_edit_control_type(control_type: i32) -> bool {
    control_type == UIA_EditControlTypeId.0 as i32
        || control_type == UIA_ComboBoxControlTypeId.0 as i32
}

fn is_guarded_unknown_control_type(control_type: i32) -> bool {
    // Text and container controls are also used for focused terminal/editor
    // surfaces, so they need the native focus guard before they can be editable.
    GUARDED_UNKNOWN_CONTROL_TYPES.contains(&control_type)
        || !(UIA_ButtonControlTypeId.0 as i32..=UIA_AppBarControlTypeId.0 as i32)
            .contains(&control_type)
}

fn text_pattern_is_read_only(focused: &IUIAutomationElement) -> Option<bool> {
    let pattern =
        unsafe { focused.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) }
            .ok()?;
    let range = unsafe { pattern.DocumentRange() }.ok()?;
    let value = unsafe { range.GetAttributeValue(UIA_IsReadOnlyAttributeId) }.ok()?;
    selection::VariantGuard(value).as_bool()
}

struct TokenRegistry<E> {
    next_token: u64,
    entries: VecDeque<(ElementToken, E)>,
}

impl<E> TokenRegistry<E> {
    fn new() -> Self {
        Self {
            next_token: 1,
            entries: VecDeque::new(),
        }
    }

    fn token_for(
        &mut self,
        element: E,
        mut same_element: impl FnMut(&E, &E) -> Result<bool, ()>,
    ) -> Result<ElementToken, ()> {
        let mut index = self.entries.len();
        while index > 0 {
            index -= 1;
            match same_element(&self.entries[index].1, &element) {
                Ok(true) => {
                    let entry = self.entries.remove(index).ok_or(())?;
                    let token = entry.0;
                    self.entries.push_back(entry);
                    return Ok(token);
                }
                Ok(false) => {}
                Err(()) => {
                    self.entries.remove(index);
                }
            }
        }

        let token = ElementToken(self.next_token);
        self.next_token = self.next_token.checked_add(1).ok_or(())?;
        if self.entries.len() == MAX_CACHED_ELEMENTS {
            self.entries.pop_front();
        }
        self.entries.push_back((token, element));
        Ok(token)
    }

    fn cached_element(&self, token: ElementToken) -> Option<&E> {
        self.entries
            .iter()
            .find(|(candidate, _)| *candidate == token)
            .map(|(_, element)| element)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ExchangeError {
    Full,
    Disconnected,
    Timeout,
}

fn exchange<Request, Reply>(
    sender: &SyncSender<Request>,
    make_request: impl FnOnce(SyncSender<Reply>) -> Request,
    timeout: Duration,
) -> Result<Reply, ExchangeError> {
    let (reply_sender, reply_receiver) = mpsc::sync_channel(1);
    match sender.try_send(make_request(reply_sender)) {
        Ok(()) => {}
        Err(TrySendError::Full(_)) => return Err(ExchangeError::Full),
        Err(TrySendError::Disconnected(_)) => return Err(ExchangeError::Disconnected),
    }

    receive_reply(&reply_receiver, timeout)
}

fn receive_reply<T>(receiver: &Receiver<T>, timeout: Duration) -> Result<T, ExchangeError> {
    match receiver.recv_timeout(timeout) {
        Ok(result) => Ok(result),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(ExchangeError::Timeout),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(ExchangeError::Disconnected),
    }
}

enum Request {
    Probe {
        foreground_window: HWND,
        reply_sender: SyncSender<ProbeResult>,
    },
    WarmUp(SyncSender<()>),
    CaptureSelection(selection::CaptureRequest),
    ValidateSelection(selection::ValidationRequest),
}

static WORKER_SENDER: OnceLock<Option<SyncSender<Request>>> = OnceLock::new();

pub(super) fn probe_foreground_edit(foreground_window: HWND) -> ProbeResult {
    if foreground_window == 0 {
        return ProbeResult::Unavailable;
    }

    // Never start COM or create a worker on the keyboard caller. Startup must
    // call `warm_up`; until then, fail closed without waiting.
    let Some(sender) = WORKER_SENDER.get().and_then(Option::as_ref) else {
        return ProbeResult::Unavailable;
    };

    match exchange(
        sender,
        |reply_sender| Request::Probe {
            foreground_window,
            reply_sender,
        },
        PROBE_REPLY_TIMEOUT,
    ) {
        Ok(result) => result,
        Err(ExchangeError::Timeout) => ProbeResult::Timeout,
        Err(ExchangeError::Full | ExchangeError::Disconnected) => ProbeResult::Unavailable,
    }
}

pub(super) fn warm_up() -> bool {
    let Some(sender) = start_worker() else {
        return false;
    };

    matches!(
        exchange(sender, Request::WarmUp, WORKER_START_TIMEOUT),
        Ok(())
    )
}

fn start_worker() -> Option<&'static SyncSender<Request>> {
    WORKER_SENDER
        .get_or_init(|| {
            let (sender, receiver) = mpsc::sync_channel(1);
            thread::Builder::new()
                .name("liuflow-uia-probe".to_owned())
                .spawn(move || worker_main(receiver))
                .ok()?;
            Some(sender)
        })
        .as_ref()
}

fn worker_main(receiver: Receiver<Request>) {
    if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
        return;
    }
    let _apartment = ComApartment;

    let Ok(automation) = (unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) })
    else {
        return;
    };

    let mut tokens = TokenRegistry::new();
    let mut selection_leases = selection::LeaseBook::new();
    loop {
        selection_leases.discard_if_inactive(std::time::Instant::now());
        let request = match receiver.recv_timeout(selection::LEASE_CLEANUP_INTERVAL) {
            Ok(request) => request,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        match request {
            Request::Probe {
                foreground_window,
                reply_sender,
            } => {
                let result = probe_one(&automation, foreground_window, &mut tokens);
                let _ = reply_sender.try_send(result);
            }
            Request::WarmUp(reply_sender) => {
                let _ = reply_sender.try_send(());
            }
            Request::CaptureSelection(request) => {
                selection::handle_capture(&automation, &mut tokens, &mut selection_leases, request);
            }
            Request::ValidateSelection(request) => {
                selection::handle_validation(
                    &automation,
                    &mut tokens,
                    &mut selection_leases,
                    request,
                );
            }
        }
    }
}

struct ComApartment;

impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn probe_one(
    automation: &IUIAutomation,
    foreground_window: HWND,
    tokens: &mut TokenRegistry<IUIAutomationElement>,
) -> ProbeResult {
    let Ok(focused) = (unsafe { automation.GetFocusedElement() }) else {
        return ProbeResult::Unavailable;
    };

    let token = match tokens.token_for(focused.clone(), |cached, current| {
        unsafe { automation.CompareElements(cached, current) }
            .map(|same| same.0 != 0)
            .map_err(|_| ())
    }) {
        Ok(token) => token,
        Err(()) => return ProbeResult::Unavailable,
    };

    let Ok(window_root) = (unsafe { automation.ElementFromHandle(UiaHwnd(foreground_window)) })
    else {
        return ProbeResult::Unavailable;
    };
    let Ok(raw_walker) = (unsafe { automation.RawViewWalker() }) else {
        return ProbeResult::Unavailable;
    };
    match focused_is_descendant_of(automation, &raw_walker, &focused, &window_root) {
        Ok(true) => {}
        Ok(false) => return ProbeResult::Ineligible(token),
        Err(()) => return ProbeResult::Unavailable,
    }

    let control_type = unsafe { focused.CurrentControlType() }
        .ok()
        .map(|value| value.0 as i32);

    let has_keyboard_focus = unsafe { focused.CurrentHasKeyboardFocus() }
        .ok()
        .map(|value| value.0 != 0);
    let is_enabled = unsafe { focused.CurrentIsEnabled() }
        .ok()
        .map(|value| value.0 != 0);
    let is_password = unsafe { focused.CurrentIsPassword() }
        .ok()
        .map(|value| value.0 != 0);
    let value_is_read_only =
        unsafe { focused.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
            .and_then(|pattern| unsafe { pattern.CurrentIsReadOnly() })
            .ok()
            .map(|value| value.0 != 0);
    match classify_edit_properties_with_text_pattern(
        EditProperties {
            control_type,
            has_keyboard_focus,
            is_enabled,
            is_password,
            value_is_read_only,
            text_pattern_is_read_only: None,
        },
        || text_pattern_is_read_only(&focused),
    ) {
        EditClassification::Editable => ProbeResult::Editable(token),
        EditClassification::Ineligible => ProbeResult::Ineligible(token),
        EditClassification::Unavailable => ProbeResult::Unknown(token),
    }
}

fn focused_is_descendant_of(
    automation: &IUIAutomation,
    raw_walker: &IUIAutomationTreeWalker,
    focused: &IUIAutomationElement,
    window_root: &IUIAutomationElement,
) -> Result<bool, ()> {
    let mut current = focused.clone();
    for _ in 0..MAX_ANCESTRY_DEPTH {
        if unsafe { automation.CompareElements(&current, window_root) }
            .map_err(|_| ())?
            .0
            != 0
        {
            return Ok(true);
        }
        current = unsafe { raw_walker.GetParentElement(&current) }.map_err(|_| ())?;
    }
    Ok(false)
}

#[cfg(test)]
mod tests;
