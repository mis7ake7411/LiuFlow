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
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTreeWalker,
    IUIAutomationValuePattern, UIA_EditControlTypeId, UIA_ValuePatternId,
};
use windows_sys::Win32::Foundation::HWND;

const MAX_CACHED_ELEMENTS: usize = 64;
const MAX_ANCESTRY_DEPTH: usize = 64;
const PROBE_REPLY_TIMEOUT: Duration = Duration::from_millis(25);
const WORKER_START_TIMEOUT: Duration = Duration::from_millis(500);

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
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum EditClassification {
    Editable,
    Ineligible,
    Unavailable,
}

fn classify_edit_properties(properties: EditProperties) -> EditClassification {
    let (
        Some(control_type),
        Some(has_keyboard_focus),
        Some(is_enabled),
        Some(is_password),
        Some(value_is_read_only),
    ) = (
        properties.control_type,
        properties.has_keyboard_focus,
        properties.is_enabled,
        properties.is_password,
        properties.value_is_read_only,
    )
    else {
        return EditClassification::Unavailable;
    };

    if control_type == UIA_EditControlTypeId.0 as i32
        && has_keyboard_focus
        && is_enabled
        && !is_password
        && !value_is_read_only
    {
        EditClassification::Editable
    } else {
        EditClassification::Ineligible
    }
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
    while let Ok(request) = receiver.recv() {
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

    let Ok(control_type) = (unsafe { focused.CurrentControlType() }) else {
        return ProbeResult::Unavailable;
    };
    if control_type != UIA_EditControlTypeId {
        return ProbeResult::Ineligible(token);
    }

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

    match classify_edit_properties(EditProperties {
        control_type: Some(control_type.0 as i32),
        has_keyboard_focus,
        is_enabled,
        is_password,
        value_is_read_only,
    }) {
        EditClassification::Editable => ProbeResult::Editable(token),
        EditClassification::Ineligible => ProbeResult::Ineligible(token),
        EditClassification::Unavailable => ProbeResult::Unavailable,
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
mod tests {
    use super::{
        EditClassification, EditProperties, ElementToken, ExchangeError, TokenRegistry,
        classify_edit_properties, exchange,
    };
    use std::sync::mpsc::{self, SyncSender};
    use std::time::{Duration, Instant};

    fn editable_properties() -> EditProperties {
        EditProperties {
            control_type: Some(50004),
            has_keyboard_focus: Some(true),
            is_enabled: Some(true),
            is_password: Some(false),
            value_is_read_only: Some(false),
        }
    }

    #[test]
    fn accepts_only_focused_enabled_non_password_writable_edit() {
        assert_eq!(
            classify_edit_properties(editable_properties()),
            EditClassification::Editable
        );

        for properties in [
            EditProperties {
                control_type: Some(50000),
                ..editable_properties()
            },
            EditProperties {
                has_keyboard_focus: Some(false),
                ..editable_properties()
            },
            EditProperties {
                is_enabled: Some(false),
                ..editable_properties()
            },
            EditProperties {
                is_password: Some(true),
                ..editable_properties()
            },
            EditProperties {
                value_is_read_only: Some(true),
                ..editable_properties()
            },
        ] {
            assert_eq!(
                classify_edit_properties(properties),
                EditClassification::Ineligible
            );
        }
    }

    #[test]
    fn missing_required_property_fails_closed_as_unavailable() {
        let properties = EditProperties {
            is_password: None,
            ..editable_properties()
        };

        assert_eq!(
            classify_edit_properties(properties),
            EditClassification::Unavailable
        );
    }

    #[test]
    fn equivalent_elements_keep_the_same_opaque_token() {
        let mut registry = TokenRegistry::new();
        let first = registry.token_for(41_u32, |left, right| Ok(left == right));
        let same = registry.token_for(41_u32, |left, right| Ok(left == right));
        let other = registry.token_for(42_u32, |left, right| Ok(left == right));

        assert_eq!(first, same);
        assert_ne!(first, other);
        assert_eq!(first, Ok(ElementToken(1)));
    }

    #[test]
    fn token_lookup_compares_most_recent_element_first() {
        let mut registry = TokenRegistry::new();
        registry
            .token_for(1_u32, |left, right| Ok(left == right))
            .unwrap();
        let most_recent = registry
            .token_for(2_u32, |left, right| Ok(left == right))
            .unwrap();
        let mut compared = Vec::new();

        let found = registry.token_for(2_u32, |cached, current| {
            compared.push(*cached);
            Ok(cached == current)
        });

        assert_eq!(found, Ok(most_recent));
        assert_eq!(compared, [2]);
    }

    #[test]
    fn failed_comparison_evicts_only_the_unavailable_cached_element() {
        let mut registry = TokenRegistry::new();
        let older = registry
            .token_for(1_u32, |left, right| Ok(left == right))
            .unwrap();
        let stale = registry
            .token_for(2_u32, |left, right| Ok(left == right))
            .unwrap();

        let newcomer = registry.token_for(3_u32, |cached, current| {
            if *cached == 2 {
                Err(())
            } else {
                Ok(cached == current)
            }
        });
        let older_again = registry.token_for(1_u32, |left, right| Ok(left == right));
        let stale_reintroduced = registry.token_for(2_u32, |left, right| Ok(left == right));

        assert_eq!(newcomer, Ok(ElementToken(3)));
        assert_eq!(older_again, Ok(older));
        assert_ne!(stale_reintroduced, Ok(stale));
        assert_eq!(stale_reintroduced, Ok(ElementToken(4)));
    }

    #[test]
    fn probe_reply_timeout_is_bounded() {
        let (sender, receiver) = mpsc::sync_channel::<SyncSender<()>>(1);
        let started = Instant::now();

        let result = exchange(
            &sender,
            |reply_sender: SyncSender<()>| reply_sender,
            Duration::from_millis(25),
        );

        assert_eq!(result, Err(ExchangeError::Timeout));
        assert!(started.elapsed() < Duration::from_millis(250));
        assert!(receiver.try_recv().is_ok());
    }

    #[test]
    fn full_request_queue_returns_without_waiting_for_the_worker() {
        let (sender, _receiver) = mpsc::sync_channel::<()>(1);
        sender.try_send(()).unwrap();
        let started = Instant::now();

        let result = exchange(&sender, |_: SyncSender<()>| (), Duration::from_millis(25));

        assert_eq!(result, Err(ExchangeError::Full));
        assert!(started.elapsed() < Duration::from_millis(250));
    }

    #[test]
    fn disconnected_worker_returns_unavailable() {
        let (sender, receiver) = mpsc::sync_channel::<()>(1);
        drop(receiver);

        assert_eq!(
            exchange(&sender, |_: SyncSender<()>| (), Duration::from_millis(25)),
            Err(ExchangeError::Disconnected)
        );
    }

    #[test]
    fn worker_reply_disconnect_returns_unavailable() {
        let (sender, receiver) = mpsc::sync_channel::<SyncSender<()>>(1);
        let worker = std::thread::spawn(move || drop(receiver.recv().unwrap()));

        assert_eq!(
            exchange(
                &sender,
                |reply_sender: SyncSender<()>| reply_sender,
                Duration::from_millis(25)
            ),
            Err(ExchangeError::Disconnected)
        );
        worker.join().unwrap();
    }
}
