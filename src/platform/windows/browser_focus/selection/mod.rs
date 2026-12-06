#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::time::{Duration, Instant};

use super::{ElementToken, Request, TokenRegistry, WORKER_SENDER};
use crate::platform::windows::input::focus::FocusTarget;
use windows::Win32::Foundation::HWND as UiaHwnd;
use windows::Win32::System::Variant::{VARIANT, VARIANT_0_0, VT_BOOL, VariantClear};
use windows::Win32::UI::Accessibility::{
    IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern, IUIAutomationTextRange,
    IUIAutomationTreeWalker, UIA_IsReadOnlyAttributeId, UIA_TextPatternId,
};
use windows::core::BSTR;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

pub(super) const LEASE_CLEANUP_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) enum SelectionError {
    Cancelled,
    Expired,
    Unavailable,
    NoSelection,
    MultipleSelections,
    NotWritable,
    Changed,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(in crate::platform::windows) struct SelectionToken(u64);

pub(in crate::platform::windows) struct CapturedSelection {
    token: SelectionToken,
    text: String,
}

impl CapturedSelection {
    pub(in crate::platform::windows) fn token(&self) -> SelectionToken {
        self.token
    }

    pub(in crate::platform::windows) fn into_text(self) -> String {
        self.text
    }
}

pub(super) struct CaptureRequest {
    target: FocusTarget,
    cancelled: Arc<AtomicBool>,
    deadline: Instant,
    reply_sender: SyncSender<Result<CapturedSelection, SelectionError>>,
}

pub(super) struct ValidationRequest {
    token: SelectionToken,
    reply_sender: SyncSender<Result<(), SelectionError>>,
}

struct RetainedLease<T> {
    token: SelectionToken,
    value: T,
    cancelled: Arc<AtomicBool>,
    deadline: Instant,
}

pub(super) struct LeaseBook<T> {
    next_token: Option<u64>,
    retained: Option<RetainedLease<T>>,
}

impl<T> LeaseBook<T> {
    pub(super) fn new() -> Self {
        Self {
            next_token: Some(1),
            retained: None,
        }
    }

    fn begin_capture(&mut self) -> Result<SelectionToken, SelectionError> {
        self.retained.take();
        let id = self.next_token.ok_or(SelectionError::Unavailable)?;
        self.next_token = id.checked_add(1);
        Ok(SelectionToken(id))
    }

    fn install(&mut self, lease: RetainedLease<T>) {
        self.retained = Some(lease);
    }

    fn take_for_validation(
        &mut self,
        token: SelectionToken,
        now: Instant,
    ) -> Result<RetainedLease<T>, SelectionError> {
        let lease = self.retained.take().ok_or(SelectionError::Changed)?;
        if lease.token != token {
            self.retained = Some(lease);
            return Err(SelectionError::Changed);
        }
        if lease.cancelled.load(Ordering::Acquire) {
            return Err(SelectionError::Cancelled);
        }
        if now >= lease.deadline {
            return Err(SelectionError::Expired);
        }
        Ok(lease)
    }

    pub(super) fn discard_if_inactive(&mut self, now: Instant) -> bool {
        let should_discard = self
            .retained
            .as_ref()
            .is_some_and(|lease| lease.cancelled.load(Ordering::Acquire) || now >= lease.deadline);
        if should_discard {
            self.retained.take();
        }
        should_discard
    }

    fn discard_matching(&mut self, token: SelectionToken) -> bool {
        if self
            .retained
            .as_ref()
            .is_some_and(|lease| lease.token == token)
        {
            self.retained.take();
            true
        } else {
            false
        }
    }

    #[cfg(test)]
    fn retained_token(&self) -> Option<SelectionToken> {
        self.retained.as_ref().map(|lease| lease.token)
    }
}

fn classify_selection_snapshot(
    selection_count: i32,
    text: &str,
    is_read_only: Option<bool>,
) -> Result<(), SelectionError> {
    match selection_count {
        count if count < 0 => return Err(SelectionError::Unavailable),
        0 => return Err(SelectionError::NoSelection),
        1 => {}
        _ => return Err(SelectionError::MultipleSelections),
    }
    if text.is_empty() {
        return Err(SelectionError::NoSelection);
    }
    match is_read_only {
        Some(false) => Ok(()),
        Some(true) => Err(SelectionError::NotWritable),
        None => Err(SelectionError::Unavailable),
    }
}

fn decode_bstr(value: &BSTR) -> Result<String, SelectionError> {
    String::try_from(value).map_err(|_| SelectionError::Unavailable)
}

fn compare_cached_element<E, Error>(
    tokens: &TokenRegistry<E>,
    expected_token: ElementToken,
    current: &E,
    same_element: impl FnOnce(&E, &E) -> Result<bool, Error>,
) -> Result<Option<bool>, Error> {
    let Some(cached) = tokens.cached_element(expected_token) else {
        return Ok(None);
    };
    same_element(cached, current).map(Some)
}

fn focus_identity_matches(
    target: FocusTarget,
    focused_token: Option<ElementToken>,
    focused_is_within_target_focus: bool,
    target_focus_is_within_foreground: bool,
    focused_is_within_foreground: bool,
) -> bool {
    if !focused_is_within_foreground {
        return false;
    }
    match target.uia_token {
        Some(expected) => focused_token == Some(expected),
        None => focused_is_within_target_focus && target_focus_is_within_foreground,
    }
}

fn try_send_selection_request<Request>(
    sender: &SyncSender<Request>,
    request: Request,
) -> Result<(), SelectionError> {
    sender.try_send(request).map_err(|error| match error {
        TrySendError::Full(_) | TrySendError::Disconnected(_) => SelectionError::Unavailable,
    })
}

pub(in crate::platform::windows) fn capture_selection(
    target: FocusTarget,
    cancelled: Arc<AtomicBool>,
    deadline: Instant,
) -> Result<Receiver<Result<CapturedSelection, SelectionError>>, SelectionError> {
    let context = OperationContext {
        cancelled: Arc::clone(&cancelled),
        deadline,
    };
    context.ensure_active()?;
    let Some(sender) = WORKER_SENDER.get().and_then(Option::as_ref) else {
        return Err(SelectionError::Unavailable);
    };
    let (reply_sender, reply_receiver) = mpsc::sync_channel(1);
    try_send_selection_request(
        sender,
        Request::CaptureSelection(CaptureRequest {
            target,
            cancelled,
            deadline,
            reply_sender,
        }),
    )?;
    Ok(reply_receiver)
}

pub(in crate::platform::windows) fn validate_selection(
    token: SelectionToken,
) -> Result<Receiver<Result<(), SelectionError>>, SelectionError> {
    let Some(sender) = WORKER_SENDER.get().and_then(Option::as_ref) else {
        return Err(SelectionError::Unavailable);
    };
    let (reply_sender, reply_receiver) = mpsc::sync_channel(1);
    try_send_selection_request(
        sender,
        Request::ValidateSelection(ValidationRequest {
            token,
            reply_sender,
        }),
    )?;
    Ok(reply_receiver)
}

struct OperationContext {
    cancelled: Arc<AtomicBool>,
    deadline: Instant,
}

impl OperationContext {
    fn ensure_active(&self) -> Result<(), SelectionError> {
        if self.cancelled.load(Ordering::Acquire) {
            Err(SelectionError::Cancelled)
        } else if Instant::now() >= self.deadline {
            Err(SelectionError::Expired)
        } else {
            Ok(())
        }
    }

    fn call<T>(
        &self,
        operation: impl FnOnce() -> windows::core::Result<T>,
    ) -> Result<T, SelectionError> {
        self.ensure_active()?;
        let result = operation();
        self.ensure_active()?;
        result.map_err(|_| SelectionError::Unavailable)
    }
}

pub(super) struct SelectionData {
    target: FocusTarget,
    focused: IUIAutomationElement,
    range: IUIAutomationTextRange,
    text: String,
}

pub(super) fn handle_capture(
    automation: &IUIAutomation,
    tokens: &TokenRegistry<IUIAutomationElement>,
    leases: &mut LeaseBook<SelectionData>,
    request: CaptureRequest,
) {
    let context = OperationContext {
        cancelled: Arc::clone(&request.cancelled),
        deadline: request.deadline,
    };
    let token = match leases.begin_capture() {
        Ok(token) => token,
        Err(error) => {
            let error = context.ensure_active().err().unwrap_or(error);
            let _ = request.reply_sender.try_send(Err(error));
            return;
        }
    };
    let result = capture_one(automation, tokens, &request.target, &context);
    let data = match result {
        Ok(data) => data,
        Err(error) => {
            let error = context.ensure_active().err().unwrap_or(error);
            let _ = request.reply_sender.try_send(Err(error));
            return;
        }
    };
    if let Err(error) = context.ensure_active() {
        let _ = request.reply_sender.try_send(Err(error));
        return;
    }

    let text = data.text.clone();
    leases.install(RetainedLease {
        token,
        value: data,
        cancelled: request.cancelled,
        deadline: request.deadline,
    });
    if let Err(error) = context.ensure_active() {
        leases.discard_matching(token);
        let _ = request.reply_sender.try_send(Err(error));
        return;
    }
    if request
        .reply_sender
        .try_send(Ok(CapturedSelection { token, text }))
        .is_err()
    {
        leases.discard_matching(token);
    }
}

pub(super) fn handle_validation(
    automation: &IUIAutomation,
    tokens: &TokenRegistry<IUIAutomationElement>,
    leases: &mut LeaseBook<SelectionData>,
    request: ValidationRequest,
) {
    let lease = match leases.take_for_validation(request.token, Instant::now()) {
        Ok(lease) => lease,
        Err(error) => {
            let _ = request.reply_sender.try_send(Err(error));
            return;
        }
    };
    let context = OperationContext {
        cancelled: Arc::clone(&lease.cancelled),
        deadline: lease.deadline,
    };
    let result = validate_one(automation, tokens, &lease.value, &context);
    let result = match context.ensure_active() {
        Ok(()) => result,
        Err(error) => Err(error),
    };
    let _ = request.reply_sender.try_send(result);
}

fn capture_one(
    automation: &IUIAutomation,
    tokens: &TokenRegistry<IUIAutomationElement>,
    target: &FocusTarget,
    context: &OperationContext,
) -> Result<SelectionData, SelectionError> {
    let source = read_source(automation, tokens, target, context)?;
    ensure_focused_writable(&source.focused, context)?;
    let pattern = text_pattern(&source.focused, context)?;
    let range = selected_range(&pattern, context)?;
    let text_bstr = context.call(|| unsafe { range.GetText(-1) })?;
    let text = decode_bstr(&text_bstr)?;
    let is_read_only = read_only_attribute(&range, context)?;
    classify_selection_snapshot(1, &text, is_read_only)?;
    let cloned_range = context.call(|| unsafe { range.Clone() })?;

    let source_after_read = read_source(automation, tokens, target, context)?;
    ensure_same_focused_element(
        automation,
        &source.focused,
        &source_after_read.focused,
        context,
    )?;
    context.ensure_active()?;

    Ok(SelectionData {
        target: *target,
        focused: source.focused,
        range: cloned_range,
        text,
    })
}

fn validate_one(
    automation: &IUIAutomation,
    tokens: &TokenRegistry<IUIAutomationElement>,
    saved: &SelectionData,
    context: &OperationContext,
) -> Result<(), SelectionError> {
    let source = read_source(automation, tokens, &saved.target, context)?;
    ensure_same_focused_element(automation, &saved.focused, &source.focused, context)?;
    ensure_focused_writable(&source.focused, context)?;
    let pattern = text_pattern(&source.focused, context)?;
    let range = selected_range(&pattern, context)?;
    let text_bstr = context.call(|| unsafe { range.GetText(-1) })?;
    let text = decode_bstr(&text_bstr)?;
    let is_read_only = read_only_attribute(&range, context)?;
    classify_selection_snapshot(1, &text, is_read_only)?;

    let same_range = context.call(|| unsafe { range.Compare(&saved.range) })?;
    if same_range.0 == 0 || text != saved.text {
        return Err(SelectionError::Changed);
    }

    let source_after_read = read_source(automation, tokens, &saved.target, context)?;
    ensure_same_focused_element(
        automation,
        &saved.focused,
        &source_after_read.focused,
        context,
    )?;
    context.ensure_active()
}

struct SourceSnapshot {
    focused: IUIAutomationElement,
}

fn read_source(
    automation: &IUIAutomation,
    tokens: &TokenRegistry<IUIAutomationElement>,
    target: &FocusTarget,
    context: &OperationContext,
) -> Result<SourceSnapshot, SelectionError> {
    context.ensure_active()?;
    let foreground = unsafe { GetForegroundWindow() };
    context.ensure_active()?;
    if foreground == 0 || foreground != target.foreground || target.process_id == 0 {
        return Err(SelectionError::Changed);
    }

    let mut process_id = 0u32;
    context.ensure_active()?;
    let foreground_thread = unsafe { GetWindowThreadProcessId(foreground, &mut process_id) };
    context.ensure_active()?;
    if foreground_thread == 0 || process_id == 0 {
        return Err(SelectionError::Unavailable);
    }
    if process_id != target.process_id {
        return Err(SelectionError::Changed);
    }

    let focused = context.call(|| unsafe { automation.GetFocusedElement() })?;
    let foreground_root =
        context.call(|| unsafe { automation.ElementFromHandle(UiaHwnd(target.foreground)) })?;
    let raw_walker = context.call(|| unsafe { automation.RawViewWalker() })?;
    let focused_is_within_foreground = focused_is_descendant_of_checked(
        automation,
        &raw_walker,
        &focused,
        &foreground_root,
        context,
    )?;

    let (focused_token, focused_is_within_target_focus, target_focus_is_within_foreground) =
        if let Some(expected_token) = target.uia_token {
            let matches_expected =
                compare_cached_element(tokens, expected_token, &focused, |cached, current| {
                    context
                        .call(|| unsafe { automation.CompareElements(cached, current) })
                        .map(|same| same.0 != 0)
                })?;
            if matches_expected != Some(true) {
                return Err(SelectionError::Changed);
            }
            (Some(expected_token), false, false)
        } else {
            if target.focus == 0 {
                return Err(SelectionError::Unavailable);
            }
            let target_focus =
                context.call(|| unsafe { automation.ElementFromHandle(UiaHwnd(target.focus)) })?;
            let target_focus_is_within_foreground = focused_is_descendant_of_checked(
                automation,
                &raw_walker,
                &target_focus,
                &foreground_root,
                context,
            )?;
            let focused_is_within_target_focus = focused_is_descendant_of_checked(
                automation,
                &raw_walker,
                &focused,
                &target_focus,
                context,
            )?;
            (
                None,
                focused_is_within_target_focus,
                target_focus_is_within_foreground,
            )
        };

    let identity_matches = focus_identity_matches(
        *target,
        focused_token,
        focused_is_within_target_focus,
        target_focus_is_within_foreground,
        focused_is_within_foreground,
    );
    if !identity_matches {
        return Err(SelectionError::Changed);
    }
    if let (Some(expected), Some(actual)) = (target.uia_token, focused_token) {
        if expected != actual {
            return Err(SelectionError::Changed);
        }
    }
    Ok(SourceSnapshot { focused })
}

fn focused_is_descendant_of_checked(
    automation: &IUIAutomation,
    raw_walker: &IUIAutomationTreeWalker,
    focused: &IUIAutomationElement,
    window_root: &IUIAutomationElement,
    context: &OperationContext,
) -> Result<bool, SelectionError> {
    let mut current = focused.clone();
    for _ in 0..super::MAX_ANCESTRY_DEPTH {
        let same = context.call(|| unsafe { automation.CompareElements(&current, window_root) })?;
        if same.0 != 0 {
            return Ok(true);
        }
        current = context.call(|| unsafe { raw_walker.GetParentElement(&current) })?;
    }
    Ok(false)
}

fn ensure_same_focused_element(
    automation: &IUIAutomation,
    expected: &IUIAutomationElement,
    actual: &IUIAutomationElement,
    context: &OperationContext,
) -> Result<(), SelectionError> {
    let same = context.call(|| unsafe { automation.CompareElements(expected, actual) })?;
    if same.0 != 0 {
        Ok(())
    } else {
        Err(SelectionError::Changed)
    }
}

fn ensure_focused_writable(
    focused: &IUIAutomationElement,
    context: &OperationContext,
) -> Result<(), SelectionError> {
    let has_keyboard_focus = context.call(|| unsafe { focused.CurrentHasKeyboardFocus() })?;
    if has_keyboard_focus.0 == 0 {
        return Err(SelectionError::Changed);
    }
    let is_enabled = context.call(|| unsafe { focused.CurrentIsEnabled() })?;
    if is_enabled.0 == 0 {
        return Err(SelectionError::NotWritable);
    }
    let is_password = context.call(|| unsafe { focused.CurrentIsPassword() })?;
    if is_password.0 != 0 {
        return Err(SelectionError::NotWritable);
    }
    Ok(())
}

fn text_pattern(
    focused: &IUIAutomationElement,
    context: &OperationContext,
) -> Result<IUIAutomationTextPattern, SelectionError> {
    context.call(|| unsafe {
        focused.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
    })
}

fn selected_range(
    pattern: &IUIAutomationTextPattern,
    context: &OperationContext,
) -> Result<IUIAutomationTextRange, SelectionError> {
    let selections = context.call(|| unsafe { pattern.GetSelection() })?;
    let count = context.call(|| unsafe { selections.Length() })?;
    match count {
        count if count < 0 => return Err(SelectionError::Unavailable),
        0 => return Err(SelectionError::NoSelection),
        1 => {}
        _ => return Err(SelectionError::MultipleSelections),
    }
    context.call(|| unsafe { selections.GetElement(0) })
}

fn read_only_attribute(
    range: &IUIAutomationTextRange,
    context: &OperationContext,
) -> Result<Option<bool>, SelectionError> {
    context.ensure_active()?;
    let value = unsafe { range.GetAttributeValue(UIA_IsReadOnlyAttributeId) }.map(VariantGuard);
    context.ensure_active()?;
    let value = value.map_err(|_| SelectionError::Unavailable)?;
    let is_read_only = value.as_bool();
    context.ensure_active()?;
    drop(value);
    context.ensure_active()?;
    Ok(is_read_only)
}

pub(super) struct VariantGuard(pub(super) VARIANT);

impl VariantGuard {
    pub(super) fn as_bool(&self) -> Option<bool> {
        let fields = unsafe {
            let value = &self.0.Anonymous.Anonymous;
            &*(value as *const std::mem::ManuallyDrop<VARIANT_0_0> as *const VARIANT_0_0)
        };
        if fields.vt != VT_BOOL {
            return None;
        }
        let bool_value = unsafe { fields.Anonymous.boolVal };
        Some(bool_value.0 != 0)
    }
}

impl Drop for VariantGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = VariantClear(&mut self.0);
        }
    }
}
