#[cfg(test)]
mod tests;

use std::mem::{size_of, zeroed};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::platform::windows::input::focus::FocusTarget;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GUITHREADINFO, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId,
    IsChild, SMTO_ABORTIFHUNG, SMTO_BLOCK, SMTO_ERRORONEXIT, SendMessageTimeoutW,
};

const SCI_GETLENGTH: u32 = 2006;
const SCI_GETDOCPOINTER: u32 = 2357;
const SCI_GETCODEPAGE: u32 = 2137;
const SCI_GETREADONLY: u32 = 2140;
const SCI_GETSELECTIONMODE: u32 = 2423;
const SCI_GETSELECTIONS: u32 = 2570;
const SCI_GETSELECTIONNCARETVIRTUALSPACE: u32 = 2581;
const SCI_GETSELECTIONNANCHORVIRTUALSPACE: u32 = 2583;
const SCI_GETSELECTIONNSTART: u32 = 2585;
const SCI_GETSELECTIONNEND: u32 = 2587;
const SCI_COUNTCODEUNITS: u32 = 2715;
const SCI_POSITIONRELATIVECODEUNITS: u32 = 2716;

const WM_GETTEXT: u32 = 0x000D;
const WM_GETTEXTLENGTH: u32 = 0x000E;
const STREAM_SELECTION_MODE: isize = 0;
const MESSAGE_TIMEOUT: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) enum NativeSelectionError {
    Cancelled,
    Unavailable,
    NoSelection,
    NotWritable,
    Changed,
    UnsupportedSelection,
    InvalidText,
}

/// A text snapshot tied to the original external Scintilla control and range.
///
/// This type deliberately does not implement `Debug`: selected text must not
/// leak through diagnostics or formatted error context.
pub(in crate::platform::windows) struct Snapshot {
    source: FocusTarget,
    metadata: Metadata,
    text: String,
}

impl Snapshot {
    pub(in crate::platform::windows) fn text(&self) -> &str {
        &self.text
    }

    pub(in crate::platform::windows) fn into_text(self) -> String {
        self.text
    }
}

pub(in crate::platform::windows) fn capture(
    target: FocusTarget,
    cancelled: &AtomicBool,
    deadline: Instant,
) -> Result<Snapshot, NativeSelectionError> {
    capture_with_transport(&mut NativeTransport, target, cancelled, deadline)
}

pub(in crate::platform::windows) fn validate(
    snapshot: &Snapshot,
    cancelled: &AtomicBool,
    deadline: Instant,
) -> Result<(), NativeSelectionError> {
    validate_with_transport(&mut NativeTransport, snapshot, cancelled, deadline)
}

// This synchronous adapter is intended to run only on a background conversion
// worker. It must not be called from the keyboard hook, UI thread, or UIA worker.
fn capture_with_transport<T: MessageTransport>(
    transport: &mut T,
    target: FocusTarget,
    cancelled: &AtomicBool,
    deadline: Instant,
) -> Result<Snapshot, NativeSelectionError> {
    capture_with_transport_and_source_error(
        transport,
        target,
        cancelled,
        deadline,
        NativeSelectionError::Unavailable,
    )
}

fn capture_with_transport_and_source_error<T: MessageTransport>(
    transport: &mut T,
    target: FocusTarget,
    cancelled: &AtomicBool,
    deadline: Instant,
    initial_source_error: NativeSelectionError,
) -> Result<Snapshot, NativeSelectionError> {
    check_control(cancelled, deadline)?;
    if !transport.source_matches(target) {
        return Err(initial_source_error);
    }
    check_control(cancelled, deadline)?;

    let metadata = read_metadata(transport, target, cancelled, deadline)?;
    let text = read_selected_text(transport, target, &metadata, cancelled, deadline)?;

    let after_read = read_metadata(transport, target, cancelled, deadline)
        .map_err(|error| remap_read_error_after_capture(error))?;
    if metadata != after_read {
        return Err(NativeSelectionError::Changed);
    }

    Ok(Snapshot {
        source: target,
        metadata,
        text,
    })
}

fn validate_with_transport<T: MessageTransport>(
    transport: &mut T,
    snapshot: &Snapshot,
    cancelled: &AtomicBool,
    deadline: Instant,
) -> Result<(), NativeSelectionError> {
    let current = match capture_with_transport_and_source_error(
        transport,
        snapshot.source,
        cancelled,
        deadline,
        NativeSelectionError::Changed,
    ) {
        Ok(current) => current,
        Err(NativeSelectionError::Cancelled) => return Err(NativeSelectionError::Cancelled),
        Err(NativeSelectionError::Unavailable) => return Err(NativeSelectionError::Unavailable),
        Err(_) => return Err(NativeSelectionError::Changed),
    };

    if current.metadata != snapshot.metadata || current.text != snapshot.text {
        return Err(NativeSelectionError::Changed);
    }
    Ok(())
}

fn remap_read_error_after_capture(error: NativeSelectionError) -> NativeSelectionError {
    match error {
        NativeSelectionError::Cancelled | NativeSelectionError::Unavailable => error,
        _ => NativeSelectionError::Changed,
    }
}

fn classify_raw_metadata(metadata: &RawMetadata) -> Result<(), NativeSelectionError> {
    if metadata.document_pointer == 0
        || metadata.codepage < 0
        || metadata.document_length < 0
        || metadata.selection_count < 0
        || metadata.read_only < 0
        || metadata.byte_start < 0
        || metadata.byte_end < 0
        || metadata.text_length < 0
    {
        return Err(NativeSelectionError::Unavailable);
    }

    match metadata.selection_count {
        0 => return Err(NativeSelectionError::NoSelection),
        1 => {}
        _ => return Err(NativeSelectionError::UnsupportedSelection),
    }
    if metadata.selection_mode != STREAM_SELECTION_MODE
        || metadata.caret_virtual_space != 0
        || metadata.anchor_virtual_space != 0
    {
        return Err(NativeSelectionError::UnsupportedSelection);
    }
    if metadata.read_only != 0 {
        return Err(NativeSelectionError::NotWritable);
    }
    if metadata.byte_start == metadata.byte_end {
        return Err(NativeSelectionError::NoSelection);
    }
    if metadata.byte_start > metadata.byte_end || metadata.byte_end > metadata.document_length {
        return Err(NativeSelectionError::Unavailable);
    }
    Ok(())
}

fn classify_unit_metadata(
    raw: &RawMetadata,
    unit_start: isize,
    unit_end: isize,
    full_units: isize,
) -> Result<(), NativeSelectionError> {
    if unit_start < 0 || unit_end <= unit_start || full_units < unit_end {
        return Err(NativeSelectionError::UnsupportedSelection);
    }
    if raw.text_length < unit_end || raw.text_length != full_units {
        return Err(NativeSelectionError::UnsupportedSelection);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RawMetadata {
    document_pointer: isize,
    codepage: isize,
    document_length: isize,
    selection_count: isize,
    selection_mode: isize,
    caret_virtual_space: isize,
    anchor_virtual_space: isize,
    read_only: isize,
    byte_start: isize,
    byte_end: isize,
    text_length: isize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Metadata {
    raw: RawMetadata,
    unit_start: isize,
    unit_end: isize,
    full_units: isize,
}

fn read_metadata<T: MessageTransport>(
    transport: &mut T,
    target: FocusTarget,
    cancelled: &AtomicBool,
    deadline: Instant,
) -> Result<Metadata, NativeSelectionError> {
    let document_pointer = query_scalar(
        transport,
        target,
        SCI_GETDOCPOINTER,
        0,
        0,
        cancelled,
        deadline,
    )?;
    let codepage = query_scalar(
        transport,
        target,
        SCI_GETCODEPAGE,
        0,
        0,
        cancelled,
        deadline,
    )?;
    let document_length =
        query_scalar(transport, target, SCI_GETLENGTH, 0, 0, cancelled, deadline)?;
    let selection_count = query_scalar(
        transport,
        target,
        SCI_GETSELECTIONS,
        0,
        0,
        cancelled,
        deadline,
    )?;
    let selection_mode = query_scalar(
        transport,
        target,
        SCI_GETSELECTIONMODE,
        0,
        0,
        cancelled,
        deadline,
    )?;
    let caret_virtual_space = query_scalar(
        transport,
        target,
        SCI_GETSELECTIONNCARETVIRTUALSPACE,
        0,
        0,
        cancelled,
        deadline,
    )?;
    let anchor_virtual_space = query_scalar(
        transport,
        target,
        SCI_GETSELECTIONNANCHORVIRTUALSPACE,
        0,
        0,
        cancelled,
        deadline,
    )?;
    let read_only = query_scalar(
        transport,
        target,
        SCI_GETREADONLY,
        0,
        0,
        cancelled,
        deadline,
    )?;
    let byte_start = query_scalar(
        transport,
        target,
        SCI_GETSELECTIONNSTART,
        0,
        0,
        cancelled,
        deadline,
    )?;
    let byte_end = query_scalar(
        transport,
        target,
        SCI_GETSELECTIONNEND,
        0,
        0,
        cancelled,
        deadline,
    )?;
    let text_length = query_scalar(
        transport,
        target,
        WM_GETTEXTLENGTH,
        0,
        0,
        cancelled,
        deadline,
    )?;
    let raw = RawMetadata {
        document_pointer,
        codepage,
        document_length,
        selection_count,
        selection_mode,
        caret_virtual_space,
        anchor_virtual_space,
        read_only,
        byte_start,
        byte_end,
        text_length,
    };
    classify_raw_metadata(&raw)?;

    let unit_start = query_scalar(
        transport,
        target,
        SCI_COUNTCODEUNITS,
        0,
        raw.byte_start,
        cancelled,
        deadline,
    )?;
    let unit_end = query_scalar(
        transport,
        target,
        SCI_COUNTCODEUNITS,
        0,
        raw.byte_end,
        cancelled,
        deadline,
    )?;
    let full_units = query_scalar(
        transport,
        target,
        SCI_COUNTCODEUNITS,
        0,
        raw.document_length,
        cancelled,
        deadline,
    )?;
    classify_unit_metadata(&raw, unit_start, unit_end, full_units)?;

    let roundtrip_start = query_scalar(
        transport,
        target,
        SCI_POSITIONRELATIVECODEUNITS,
        0,
        unit_start,
        cancelled,
        deadline,
    )?;
    let roundtrip_end = query_scalar(
        transport,
        target,
        SCI_POSITIONRELATIVECODEUNITS,
        0,
        unit_end,
        cancelled,
        deadline,
    )?;
    let roundtrip_full = query_scalar(
        transport,
        target,
        SCI_POSITIONRELATIVECODEUNITS,
        0,
        full_units,
        cancelled,
        deadline,
    )?;
    let metadata = Metadata {
        raw,
        unit_start,
        unit_end,
        full_units,
    };

    if roundtrip_start != metadata.raw.byte_start
        || roundtrip_end != metadata.raw.byte_end
        || roundtrip_full != metadata.raw.document_length
    {
        return Err(NativeSelectionError::UnsupportedSelection);
    }
    Ok(metadata)
}

fn read_selected_text<T: MessageTransport>(
    transport: &mut T,
    target: FocusTarget,
    metadata: &Metadata,
    cancelled: &AtomicBool,
    deadline: Instant,
) -> Result<String, NativeSelectionError> {
    let end_units =
        usize::try_from(metadata.unit_end).map_err(|_| NativeSelectionError::Unavailable)?;
    let start_units =
        usize::try_from(metadata.unit_start).map_err(|_| NativeSelectionError::Unavailable)?;
    let capacity = end_units
        .checked_add(1)
        .ok_or(NativeSelectionError::Unavailable)?;
    let mut buffer = Vec::new();
    buffer
        .try_reserve_exact(capacity)
        .map_err(|_| NativeSelectionError::Unavailable)?;
    // A nonzero sentinel ensures the terminator is observed from WM_GETTEXT,
    // rather than inherited from an initialized buffer.
    buffer.resize(capacity, 0xFFFF);

    check_control(cancelled, deadline)?;
    if !transport.source_matches(target) {
        return Err(NativeSelectionError::Changed);
    }
    check_control(cancelled, deadline)?;
    let timeout_ms = timeout_ms(deadline)?;
    let received = transport
        .read_text(target.focus, capacity, &mut buffer, timeout_ms)
        .ok_or(NativeSelectionError::Unavailable)?;
    check_control(cancelled, deadline)?;
    if !transport.source_matches(target) {
        return Err(NativeSelectionError::Changed);
    }
    check_control(cancelled, deadline)?;

    if received != end_units || buffer.get(end_units) != Some(&0) {
        return Err(NativeSelectionError::Unavailable);
    }
    if buffer[..end_units].contains(&0) {
        return Err(NativeSelectionError::InvalidText);
    }
    let selected = buffer
        .get(start_units..end_units)
        .ok_or(NativeSelectionError::Unavailable)?;
    exact_string_from_utf16(selected)
}

fn exact_string_from_utf16(units: &[u16]) -> Result<String, NativeSelectionError> {
    let mut utf8_length = 0usize;
    for decoded in char::decode_utf16(units.iter().copied()) {
        let character = decoded.map_err(|_| NativeSelectionError::InvalidText)?;
        utf8_length = utf8_length
            .checked_add(character.len_utf8())
            .ok_or(NativeSelectionError::Unavailable)?;
    }

    let mut text = String::new();
    text.try_reserve_exact(utf8_length)
        .map_err(|_| NativeSelectionError::Unavailable)?;
    for decoded in char::decode_utf16(units.iter().copied()) {
        let character = decoded.map_err(|_| NativeSelectionError::InvalidText)?;
        text.push(character);
    }
    Ok(text)
}

fn query_scalar<T: MessageTransport>(
    transport: &mut T,
    target: FocusTarget,
    message: u32,
    wparam: usize,
    lparam: isize,
    cancelled: &AtomicBool,
    deadline: Instant,
) -> Result<isize, NativeSelectionError> {
    check_control(cancelled, deadline)?;
    if !transport.source_matches(target) {
        return Err(NativeSelectionError::Changed);
    }
    check_control(cancelled, deadline)?;
    let timeout_ms = timeout_ms(deadline)?;
    let result = transport
        .send_scalar(target.focus, message, wparam, lparam, timeout_ms)
        .ok_or(NativeSelectionError::Unavailable)?;
    check_control(cancelled, deadline)?;
    if !transport.source_matches(target) {
        return Err(NativeSelectionError::Changed);
    }
    check_control(cancelled, deadline)?;
    Ok(result)
}

fn check_control(cancelled: &AtomicBool, deadline: Instant) -> Result<(), NativeSelectionError> {
    if cancelled.load(Ordering::Acquire) {
        return Err(NativeSelectionError::Cancelled);
    }
    if Instant::now() >= deadline {
        return Err(NativeSelectionError::Unavailable);
    }
    Ok(())
}

fn timeout_ms(deadline: Instant) -> Result<u32, NativeSelectionError> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(NativeSelectionError::Unavailable);
    }
    let millis = remaining.as_millis().min(MESSAGE_TIMEOUT.as_millis());
    if millis == 0 {
        return Err(NativeSelectionError::Unavailable);
    }
    Ok(millis as u32)
}

trait MessageTransport {
    fn source_matches(&mut self, target: FocusTarget) -> bool;
    fn send_scalar(
        &mut self,
        hwnd: windows_sys::Win32::Foundation::HWND,
        message: u32,
        wparam: usize,
        lparam: isize,
        timeout_ms: u32,
    ) -> Option<isize>;
    fn read_text(
        &mut self,
        hwnd: windows_sys::Win32::Foundation::HWND,
        capacity: usize,
        buffer: &mut [u16],
        timeout_ms: u32,
    ) -> Option<usize>;
}

struct NativeTransport;

impl MessageTransport for NativeTransport {
    fn source_matches(&mut self, target: FocusTarget) -> bool {
        native_source_matches(target)
    }

    fn send_scalar(
        &mut self,
        hwnd: windows_sys::Win32::Foundation::HWND,
        message: u32,
        wparam: usize,
        lparam: isize,
        timeout_ms: u32,
    ) -> Option<isize> {
        let mut result = 0usize;
        let succeeded = unsafe {
            SendMessageTimeoutW(
                hwnd,
                message,
                wparam,
                lparam,
                SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
                timeout_ms,
                &mut result,
            )
        };
        (succeeded != 0).then_some(result as isize)
    }

    fn read_text(
        &mut self,
        hwnd: windows_sys::Win32::Foundation::HWND,
        capacity: usize,
        buffer: &mut [u16],
        timeout_ms: u32,
    ) -> Option<usize> {
        if capacity != buffer.len() {
            return None;
        }
        let mut result = 0usize;
        let succeeded = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_GETTEXT,
                capacity,
                buffer.as_mut_ptr() as isize,
                SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
                timeout_ms,
                &mut result,
            )
        };
        (succeeded != 0).then_some(result)
    }
}

fn native_source_matches(target: FocusTarget) -> bool {
    if target.uia_token.is_some()
        || target.foreground == 0
        || target.focus == 0
        || target.process_id == 0
        || target.process_id == unsafe { GetCurrentProcessId() }
    {
        return false;
    }

    unsafe {
        if GetForegroundWindow() != target.foreground {
            return false;
        }

        let mut foreground_pid = 0u32;
        let foreground_thread = GetWindowThreadProcessId(target.foreground, &mut foreground_pid);
        if foreground_thread == 0 || foreground_pid != target.process_id {
            return false;
        }

        let mut information: GUITHREADINFO = zeroed();
        information.cbSize = size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(foreground_thread, &mut information) == 0
            || information.hwndFocus != target.focus
        {
            return false;
        }

        let mut focus_pid = 0u32;
        if GetWindowThreadProcessId(target.focus, &mut focus_pid) == 0
            || focus_pid != target.process_id
            || (target.focus != target.foreground && IsChild(target.foreground, target.focus) == 0)
        {
            return false;
        }

        let mut class_name = [0u16; 16];
        let class_length = GetClassNameW(
            target.focus,
            class_name.as_mut_ptr(),
            class_name.len() as i32,
        );
        class_length == 9
            && class_name[..9]
                .iter()
                .copied()
                .eq("Scintilla".encode_utf16())
    }
}
