use std::ops::Range;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use super::{
    MessageTransport, NativeSelectionError, SCI_COUNTCODEUNITS, SCI_GETCODEPAGE, SCI_GETDOCPOINTER,
    SCI_GETLENGTH, SCI_GETREADONLY, SCI_GETSELECTIONMODE, SCI_GETSELECTIONNANCHORVIRTUALSPACE,
    SCI_GETSELECTIONNCARETVIRTUALSPACE, SCI_GETSELECTIONNEND, SCI_GETSELECTIONNSTART,
    SCI_GETSELECTIONS, SCI_POSITIONRELATIVECODEUNITS, STREAM_SELECTION_MODE, Snapshot, WM_GETTEXT,
    WM_GETTEXTLENGTH, capture_with_transport, validate_with_transport,
};
use crate::platform::windows::input::focus::FocusTarget;

#[derive(Clone, Copy)]
enum ByteEncoding {
    Utf8,
    SingleByte,
}

struct FakeState {
    text: Vec<u16>,
    byte_to_utf16: Vec<(isize, isize)>,
    document_pointer: isize,
    codepage: isize,
    selection_count: isize,
    selection_mode: isize,
    caret_virtual_space: isize,
    anchor_virtual_space: isize,
    read_only: isize,
    byte_start: isize,
    byte_end: isize,
}

impl FakeState {
    fn from_str(
        text: &str,
        selection_chars: Range<usize>,
        codepage: isize,
        encoding: ByteEncoding,
    ) -> Self {
        let mut byte_to_utf16 = vec![(0, 0)];
        let (mut bytes, mut units) = (0isize, 0isize);
        for character in text.chars() {
            bytes += match encoding {
                ByteEncoding::Utf8 => character.len_utf8() as isize,
                ByteEncoding::SingleByte => 1,
            };
            units += character.len_utf16() as isize;
            byte_to_utf16.push((bytes, units));
        }

        let byte_start = byte_to_utf16[selection_chars.start].0;
        let byte_end = byte_to_utf16[selection_chars.end].0;
        Self {
            text: text.encode_utf16().collect(),
            byte_to_utf16,
            document_pointer: 0x1234,
            codepage,
            selection_count: 1,
            selection_mode: STREAM_SELECTION_MODE,
            caret_virtual_space: 0,
            anchor_virtual_space: 0,
            read_only: 0,
            byte_start,
            byte_end,
        }
    }

    fn from_raw_utf16(text: Vec<u16>, byte_length: isize) -> Self {
        Self {
            text,
            byte_to_utf16: vec![(0, 0), (byte_length, 1)],
            document_pointer: 0x1234,
            codepage: 65001,
            selection_count: 1,
            selection_mode: STREAM_SELECTION_MODE,
            caret_virtual_space: 0,
            anchor_virtual_space: 0,
            read_only: 0,
            byte_start: 0,
            byte_end: byte_length,
        }
    }

    fn document_length(&self) -> isize {
        self.byte_to_utf16.last().expect("mapping has origin").0
    }

    fn set_range(&mut self, characters: Range<usize>) {
        self.byte_start = self.byte_to_utf16[characters.start].0;
        self.byte_end = self.byte_to_utf16[characters.end].0;
    }

    fn utf16_at_byte(&self, byte_position: isize) -> Option<isize> {
        self.byte_to_utf16
            .iter()
            .find_map(|(bytes, units)| (*bytes == byte_position).then_some(*units))
    }

    fn byte_at_utf16(&self, unit_position: isize) -> Option<isize> {
        self.byte_to_utf16
            .iter()
            .find_map(|(bytes, units)| (*units == unit_position).then_some(*bytes))
    }
}

#[derive(Clone, Copy)]
enum AfterText {
    ChangeSource,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ScalarCall {
    message: u32,
    wparam: usize,
    lparam: isize,
}

struct FakeTransport {
    state: FakeState,
    source_current: bool,
    fail_message: Option<u32>,
    mapping_api_returns_zero: bool,
    count_override: Option<(isize, isize)>,
    truncate_to: Option<usize>,
    after_text: Option<AfterText>,
    messages: Vec<u32>,
    scalar_calls: Vec<ScalarCall>,
    timeouts: Vec<u32>,
    text_reads: usize,
}

impl FakeTransport {
    fn new(state: FakeState) -> Self {
        Self {
            state,
            source_current: true,
            fail_message: None,
            mapping_api_returns_zero: false,
            count_override: None,
            truncate_to: None,
            after_text: None,
            messages: Vec::new(),
            scalar_calls: Vec::new(),
            timeouts: Vec::new(),
            text_reads: 0,
        }
    }
}

impl MessageTransport for FakeTransport {
    fn source_matches(&mut self, _target: FocusTarget) -> bool {
        self.source_current
    }

    fn send_scalar(
        &mut self,
        _hwnd: windows_sys::Win32::Foundation::HWND,
        message: u32,
        wparam: usize,
        lparam: isize,
        timeout_ms: u32,
    ) -> Option<isize> {
        self.messages.push(message);
        self.scalar_calls.push(ScalarCall {
            message,
            wparam,
            lparam,
        });
        self.timeouts.push(timeout_ms);
        if self.fail_message == Some(message) {
            self.fail_message = None;
            return None;
        }

        let result = match message {
            SCI_GETDOCPOINTER => self.state.document_pointer,
            SCI_GETCODEPAGE => self.state.codepage,
            SCI_GETLENGTH => self.state.document_length(),
            SCI_GETSELECTIONS => self.state.selection_count,
            SCI_GETSELECTIONMODE => self.state.selection_mode,
            SCI_GETSELECTIONNCARETVIRTUALSPACE => self.state.caret_virtual_space,
            SCI_GETSELECTIONNANCHORVIRTUALSPACE => self.state.anchor_virtual_space,
            SCI_GETREADONLY => self.state.read_only,
            SCI_GETSELECTIONNSTART => self.state.byte_start,
            SCI_GETSELECTIONNEND => self.state.byte_end,
            SCI_COUNTCODEUNITS if self.mapping_api_returns_zero => 0,
            SCI_COUNTCODEUNITS
                if self
                    .count_override
                    .is_some_and(|(position, _)| position == lparam) =>
            {
                self.count_override.expect("matched override").1
            }
            SCI_COUNTCODEUNITS => self.state.utf16_at_byte(lparam).unwrap_or(-1),
            SCI_POSITIONRELATIVECODEUNITS if self.mapping_api_returns_zero => 0,
            SCI_POSITIONRELATIVECODEUNITS => self.state.byte_at_utf16(lparam).unwrap_or(-1),
            WM_GETTEXTLENGTH => self.state.text.len() as isize,
            _ => 0,
        };
        Some(result)
    }

    fn read_text(
        &mut self,
        _hwnd: windows_sys::Win32::Foundation::HWND,
        capacity: usize,
        buffer: &mut [u16],
        timeout_ms: u32,
    ) -> Option<usize> {
        self.messages.push(WM_GETTEXT);
        self.timeouts.push(timeout_ms);
        if capacity != buffer.len() || capacity == 0 {
            return None;
        }

        let requested = capacity - 1;
        let count = self
            .truncate_to
            .unwrap_or(requested)
            .min(requested)
            .min(self.state.text.len());
        buffer[..count].copy_from_slice(&self.state.text[..count]);
        buffer[count] = 0;
        self.text_reads += 1;

        if matches!(self.after_text.take(), Some(AfterText::ChangeSource)) {
            self.source_current = false;
        }
        Some(count)
    }
}

fn target() -> FocusTarget {
    FocusTarget::win32(10, 11, 20)
}

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

fn error(result: Result<Snapshot, NativeSelectionError>) -> NativeSelectionError {
    result.err().expect("operation should fail")
}

fn capture_state(state: FakeState) -> (FakeTransport, Result<Snapshot, NativeSelectionError>) {
    let mut transport = FakeTransport::new(state);
    let result = capture_with_transport(
        &mut transport,
        target(),
        &AtomicBool::new(false),
        deadline(),
    );
    (transport, result)
}

#[test]
fn captures_non_bmp_text_after_large_byte_and_utf16_offsets() {
    let prefix = format!("{}🙂", "q".repeat(70_000));
    let text = format!("{prefix}selected🌟");
    let start = prefix.chars().count();
    let state = FakeState::from_str(
        &text,
        start..text.chars().count(),
        65001,
        ByteEncoding::Utf8,
    );
    let expected_start_byte = state.byte_start;
    let expected_start_units = state
        .utf16_at_byte(state.byte_start)
        .expect("selection begins on a character boundary");

    let (transport, result) = capture_state(state);
    let snapshot = result.expect("selection should be captured");
    assert_eq!(snapshot.text(), "selected🌟");
    assert!(expected_start_byte > 65_535);
    assert!(expected_start_units > 65_535);
    assert!(
        transport
            .timeouts
            .iter()
            .all(|timeout| (1..=100).contains(timeout))
    );
}

#[test]
fn accepts_a_non_utf8_scintilla_codepage_when_the_mapping_roundtrips() {
    let state = FakeState::from_str("plain selected text", 6..14, 1252, ByteEncoding::SingleByte);
    let (_, result) = capture_state(state);
    assert_eq!(
        result
            .expect("supported codepage should be accepted")
            .text(),
        "selected"
    );
}

#[test]
fn rejects_empty_multiple_non_stream_virtual_and_read_only_ranges() {
    let empty = FakeState::from_str("selected", 0..0, 65001, ByteEncoding::Utf8);
    assert_eq!(
        error(capture_state(empty).1),
        NativeSelectionError::NoSelection
    );

    let mut no_ranges = FakeState::from_str("selected", 0..8, 65001, ByteEncoding::Utf8);
    no_ranges.selection_count = 0;
    assert_eq!(
        error(capture_state(no_ranges).1),
        NativeSelectionError::NoSelection
    );

    let mut multiple = FakeState::from_str("selected", 0..8, 65001, ByteEncoding::Utf8);
    multiple.selection_count = 2;
    assert_eq!(
        error(capture_state(multiple).1),
        NativeSelectionError::UnsupportedSelection
    );

    let mut rectangle = FakeState::from_str("selected", 0..8, 65001, ByteEncoding::Utf8);
    rectangle.selection_mode = 1;
    assert_eq!(
        error(capture_state(rectangle).1),
        NativeSelectionError::UnsupportedSelection
    );

    let mut virtual_space = FakeState::from_str("selected", 0..8, 65001, ByteEncoding::Utf8);
    virtual_space.caret_virtual_space = 1;
    assert_eq!(
        error(capture_state(virtual_space).1),
        NativeSelectionError::UnsupportedSelection
    );

    let mut read_only = FakeState::from_str("selected", 0..8, 65001, ByteEncoding::Utf8);
    read_only.read_only = 1;
    assert_eq!(
        error(capture_state(read_only).1),
        NativeSelectionError::NotWritable
    );
}

#[test]
fn rejects_mapping_api_that_returns_unknown_zero_values() {
    let state = FakeState::from_str("before selected", 7..15, 65001, ByteEncoding::Utf8);
    let mut transport = FakeTransport::new(state);
    transport.mapping_api_returns_zero = true;
    let mapping_error = capture_with_transport(
        &mut transport,
        target(),
        &AtomicBool::new(false),
        deadline(),
    )
    .err()
    .expect("mapping should be rejected");

    assert_eq!(mapping_error, NativeSelectionError::UnsupportedSelection);
    assert!(!transport.messages.contains(&WM_GETTEXT));
}

#[test]
fn rejects_bad_raw_bounds_before_issuing_code_unit_mapping_queries() {
    let mut negative_start = FakeState::from_str("selected", 0..8, 65001, ByteEncoding::Utf8);
    negative_start.byte_start = -1;
    let mut transport = FakeTransport::new(negative_start);
    let result = capture_with_transport(
        &mut transport,
        target(),
        &AtomicBool::new(false),
        deadline(),
    );
    assert_eq!(error(result), NativeSelectionError::Unavailable);
    assert!(
        !transport
            .scalar_calls
            .iter()
            .any(|call| call.message == SCI_COUNTCODEUNITS)
    );

    let mut past_document_end = FakeState::from_str("selected", 0..8, 65001, ByteEncoding::Utf8);
    past_document_end.byte_end += 1;
    let mut transport = FakeTransport::new(past_document_end);
    let result = capture_with_transport(
        &mut transport,
        target(),
        &AtomicBool::new(false),
        deadline(),
    );
    assert_eq!(error(result), NativeSelectionError::Unavailable);
    assert!(
        !transport
            .scalar_calls
            .iter()
            .any(|call| call.message == SCI_COUNTCODEUNITS)
    );
}

#[test]
fn rejects_negative_or_out_of_range_unit_counts_before_reverse_mapping() {
    let state = FakeState::from_str("before selected after", 7..15, 65001, ByteEncoding::Utf8);
    let mut negative_count = FakeTransport::new(state);
    negative_count.count_override = Some((15, -1));
    let result = capture_with_transport(
        &mut negative_count,
        target(),
        &AtomicBool::new(false),
        deadline(),
    );
    assert_eq!(error(result), NativeSelectionError::UnsupportedSelection);
    assert!(
        !negative_count
            .scalar_calls
            .iter()
            .any(|call| call.message == SCI_POSITIONRELATIVECODEUNITS)
    );

    let state = FakeState::from_str("before selected after", 7..15, 65001, ByteEncoding::Utf8);
    let mut oversized_count = FakeTransport::new(state);
    oversized_count.count_override = Some((15, 30));
    let result = capture_with_transport(
        &mut oversized_count,
        target(),
        &AtomicBool::new(false),
        deadline(),
    );
    assert_eq!(error(result), NativeSelectionError::UnsupportedSelection);
    assert!(
        !oversized_count
            .scalar_calls
            .iter()
            .any(|call| call.message == SCI_POSITIONRELATIVECODEUNITS)
    );
}

#[test]
fn rejects_truncated_and_invalid_utf16_reads() {
    let state = FakeState::from_str("selected", 0..8, 65001, ByteEncoding::Utf8);
    let mut truncated = FakeTransport::new(state);
    truncated.truncate_to = Some(2);
    let truncated_error = capture_with_transport(
        &mut truncated,
        target(),
        &AtomicBool::new(false),
        deadline(),
    )
    .err()
    .expect("capture should fail");
    assert_eq!(truncated_error, NativeSelectionError::Unavailable);

    let state = FakeState::from_raw_utf16(vec![0xD800], 1);
    let (_, result) = capture_state(state);
    assert_eq!(error(result), NativeSelectionError::InvalidText);
}

#[test]
fn validation_rejects_same_text_moved_to_a_different_range() {
    let state = FakeState::from_str("selected then selected", 0..8, 65001, ByteEncoding::Utf8);
    let (_, snapshot) = capture_state(state);
    let snapshot = snapshot.expect("initial range should be captured");

    let mut changed =
        FakeState::from_str("selected then selected", 0..8, 65001, ByteEncoding::Utf8);
    changed.set_range(14..22);
    let mut transport = FakeTransport::new(changed);
    let result = validate_with_transport(
        &mut transport,
        &snapshot,
        &AtomicBool::new(false),
        deadline(),
    );
    assert_eq!(result, Err(NativeSelectionError::Changed));
}

#[test]
fn validation_rejects_changed_text_at_the_same_range_and_length() {
    let state = FakeState::from_str("selected", 0..8, 65001, ByteEncoding::Utf8);
    let (_, snapshot) = capture_state(state);
    let snapshot = snapshot.expect("initial range should be captured");

    let mut changed = FakeState::from_str("replaced", 0..8, 65001, ByteEncoding::Utf8);
    changed.document_pointer = 0x1234;
    let mut transport = FakeTransport::new(changed);
    let result = validate_with_transport(
        &mut transport,
        &snapshot,
        &AtomicBool::new(false),
        deadline(),
    );
    assert_eq!(result, Err(NativeSelectionError::Changed));
}

#[test]
fn validation_rejects_changed_document_identity_and_codepage() {
    let state = FakeState::from_str("selected", 0..8, 65001, ByteEncoding::Utf8);
    let (_, snapshot) = capture_state(state);
    let snapshot = snapshot.expect("initial range should be captured");

    let mut changed_document = FakeState::from_str("selected", 0..8, 65001, ByteEncoding::Utf8);
    changed_document.document_pointer = 0x5678;
    let mut transport = FakeTransport::new(changed_document);
    assert_eq!(
        validate_with_transport(
            &mut transport,
            &snapshot,
            &AtomicBool::new(false),
            deadline()
        ),
        Err(NativeSelectionError::Changed)
    );

    let mut changed_codepage = FakeState::from_str("selected", 0..8, 65001, ByteEncoding::Utf8);
    changed_codepage.codepage = 1252;
    let mut transport = FakeTransport::new(changed_codepage);
    assert_eq!(
        validate_with_transport(
            &mut transport,
            &snapshot,
            &AtomicBool::new(false),
            deadline()
        ),
        Err(NativeSelectionError::Changed)
    );
}

#[test]
fn capture_rejects_source_change_after_text_read() {
    let state = FakeState::from_str("selected", 0..8, 65001, ByteEncoding::Utf8);
    let mut transport = FakeTransport::new(state);
    transport.after_text = Some(AfterText::ChangeSource);
    let result = capture_with_transport(
        &mut transport,
        target(),
        &AtomicBool::new(false),
        deadline(),
    );

    assert_eq!(error(result), NativeSelectionError::Changed);
    assert_eq!(transport.text_reads, 1);
}

#[test]
fn cancellation_deadline_and_message_timeout_do_not_retry() {
    let state = FakeState::from_str("selected", 0..8, 65001, ByteEncoding::Utf8);
    let mut cancelled_transport = FakeTransport::new(state);
    let error = capture_with_transport(
        &mut cancelled_transport,
        target(),
        &AtomicBool::new(true),
        deadline(),
    )
    .err()
    .expect("capture should fail");
    assert_eq!(error, NativeSelectionError::Cancelled);
    assert!(cancelled_transport.messages.is_empty());

    let state = FakeState::from_str("selected", 0..8, 65001, ByteEncoding::Utf8);
    let mut expired_transport = FakeTransport::new(state);
    let error = capture_with_transport(
        &mut expired_transport,
        target(),
        &AtomicBool::new(false),
        Instant::now() - Duration::from_millis(1),
    )
    .err()
    .expect("capture should fail");
    assert_eq!(error, NativeSelectionError::Unavailable);
    assert!(expired_transport.messages.is_empty());

    let state = FakeState::from_str("selected", 0..8, 65001, ByteEncoding::Utf8);
    let mut timed_out_transport = FakeTransport::new(state);
    timed_out_transport.fail_message = Some(SCI_GETDOCPOINTER);
    let error = capture_with_transport(
        &mut timed_out_transport,
        target(),
        &AtomicBool::new(false),
        deadline(),
    )
    .err()
    .expect("capture should fail");
    assert_eq!(error, NativeSelectionError::Unavailable);
    assert_eq!(
        timed_out_transport
            .messages
            .iter()
            .filter(|message| **message == SCI_GETDOCPOINTER)
            .count(),
        1
    );
}
