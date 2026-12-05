use std::{
    cell::RefCell,
    collections::HashMap,
    mem::{size_of, zeroed},
};

use windows_sys::Win32::{
    Foundation::{HWND, RECT, SIZE},
    Graphics::Gdi::{
        BeginPaint, BitBlt, COLOR_GRAYTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT, CreateCompatibleBitmap,
        CreateCompatibleDC, CreateFontIndirectW, CreateSolidBrush, DEFAULT_GUI_FONT, DeleteDC,
        DeleteObject, DrawTextW, EndPaint, FillRect, GetDC, GetDeviceCaps, GetObjectW,
        GetStockObject, GetSysColor, GetSysColorBrush, GetTextExtentPoint32W, HBRUSH, HDC, HFONT,
        HGDIOBJ, InvalidateRect, LOGFONTW, OUT_TT_ONLY_PRECIS, PAINTSTRUCT, ReleaseDC, SRCCOPY,
        SelectObject, SetBkMode, SetTextColor, TRANSPARENT, TextOutW,
    },
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            DefWindowProcW, GetClientRect, SendMessageW, WM_ERASEBKGND, WM_GETFONT, WM_NCDESTROY,
            WM_PAINT, WM_PRINTCLIENT, WM_SETFONT, WM_SETTEXT, WM_SETTINGCHANGE, WM_SYSCOLORCHANGE,
        },
    },
};

use super::{CandidateDocument, create_zoom_font, scale_dimension, wide};

const SUBCLASS_ID: usize = 0x4c49_5546;
const POPUP_SUBCLASS_ID: usize = 0x4c49_5547;
const CONTENT_PADDING: i32 = 3;
const HEADER_GAP: i32 = 2;
const ROW_GAP: i32 = 1;
const TEXT_GAP: i32 = 4;
const METADATA_GAP: i32 = 5;
const LOGPIXELSX: i32 = 88;
const LOGPIXELSY: i32 = 90;
pub(super) const ACCENT_BACKGROUND: u32 = rgb(225, 244, 241);
pub(super) const ACCENT_TEXT: u32 = rgb(18, 70, 67);

thread_local! {
    static RENDERERS: RefCell<HashMap<HWND, RendererState>> = RefCell::new(HashMap::new());
}

struct RendererState {
    document: CandidateDocument,
    base_font: HFONT,
    owns_base_font: bool,
    heading_font: HFONT,
    owns_heading_font: bool,
    accent_brush: HBRUSH,
    layout_cache: Option<LayoutCache>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TextSize {
    width: i32,
    height: i32,
}

#[derive(Clone, Debug)]
struct MeasuredText {
    text: String,
    size: TextSize,
    font: HFONT,
}

#[derive(Clone, Debug)]
struct MeasuredRow {
    index_text: String,
    index_size: TextSize,
    candidate: MeasuredText,
    metadata: Vec<MeasuredText>,
    metadata_width: i32,
    first: bool,
}

#[derive(Clone, Debug)]
struct MeasuredDocument {
    heading: MeasuredText,
    page: Option<MeasuredText>,
    rows: Vec<MeasuredRow>,
    hint: Option<MeasuredText>,
    index_width: i32,
    natural_width: i32,
}

struct PreparedDocument {
    height: i32,
    heading: Vec<DrawTextSpec>,
    rows: Vec<CandidateRowLayout>,
    accent_rect: Option<RECT>,
    hint: Option<DrawTextSpec>,
}

struct LayoutCache {
    body_font: HFONT,
    width: i32,
    maximum_width: i32,
    dpi: (i32, i32),
    layout: PreparedDocument,
}

#[derive(Clone, Debug)]
struct DrawTextSpec {
    text: String,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    wrap: bool,
    right_aligned: bool,
    color: u32,
    font: HFONT,
}

#[derive(Clone, Debug)]
struct CandidateRowLayout {
    height: i32,
    index: DrawTextSpec,
    candidate: DrawTextSpec,
    metadata: Vec<DrawTextSpec>,
}

pub(super) fn install(popup: HWND, label: HWND) -> bool {
    if popup == 0 || label == 0 {
        return false;
    }

    let (base_font, owns_base_font) = create_cjk_font();
    if base_font == 0 {
        return false;
    }
    let heading_font = create_zoom_font(base_font, 8).unwrap_or(0);
    let accent_brush = unsafe { CreateSolidBrush(ACCENT_BACKGROUND) };
    let state = RendererState {
        document: CandidateDocument::default(),
        base_font,
        owns_base_font,
        heading_font,
        owns_heading_font: heading_font != 0,
        accent_brush,
        layout_cache: None,
    };

    if unsafe { SetWindowSubclass(popup, Some(popup_subclass_proc), POPUP_SUBCLASS_ID, 0) } == 0 {
        destroy_renderer_state(state);
        return false;
    }
    if unsafe { SetWindowSubclass(label, Some(candidate_subclass_proc), SUBCLASS_ID, 0) } == 0 {
        unsafe { RemoveWindowSubclass(popup, Some(popup_subclass_proc), POPUP_SUBCLASS_ID) };
        destroy_renderer_state(state);
        return false;
    }
    RENDERERS.with_borrow_mut(|renderers| {
        renderers.insert(label, state);
    });
    unsafe {
        SendMessageW(label, WM_SETFONT, base_font as _, 1);
    }
    true
}

fn create_cjk_font() -> (HFONT, bool) {
    let mut log_font: LOGFONTW = unsafe { zeroed() };
    let stock_font = unsafe { GetStockObject(DEFAULT_GUI_FONT) as HFONT };
    let copied = if stock_font == 0 {
        0
    } else {
        unsafe {
            GetObjectW(
                stock_font as HGDIOBJ,
                size_of::<LOGFONTW>() as i32,
                (&mut log_font as *mut LOGFONTW).cast(),
            )
        }
    };
    if copied != size_of::<LOGFONTW>() as i32 {
        return (stock_font, false);
    }

    log_font.lfFaceName.fill(0);
    let face_name: Vec<u16> = "Microsoft JhengHei UI".encode_utf16().collect();
    for (target, source) in log_font.lfFaceName.iter_mut().zip(face_name.into_iter()) {
        *target = source;
    }
    log_font.lfHeight = scale_dimension(log_font.lfHeight, 12);
    log_font.lfWidth = scale_dimension(log_font.lfWidth, 12);
    log_font.lfOutPrecision = OUT_TT_ONLY_PRECIS as u8;
    let font = unsafe { CreateFontIndirectW(&log_font) };
    if font == 0 {
        (stock_font, false)
    } else {
        (font, true)
    }
}

pub(super) fn update_heading_font(label: HWND, base_font: HFONT, zoom_steps: i32) {
    let heading_steps = scale_dimension(zoom_steps, 8).max(1);
    let next_font = create_zoom_font(base_font, heading_steps).unwrap_or(0);
    RENDERERS.with_borrow_mut(|renderers| {
        if let Some(state) = renderers.get_mut(&label) {
            if state.owns_heading_font && state.heading_font != 0 {
                unsafe { DeleteObject(state.heading_font as HGDIOBJ) };
            }
            state.heading_font = next_font;
            state.owns_heading_font = next_font != 0;
            state.layout_cache = None;
        } else if next_font != 0 {
            unsafe { DeleteObject(next_font as HGDIOBJ) };
        }
    });
}

pub(super) fn update_document(label: HWND, document: &CandidateDocument) -> bool {
    RENDERERS.with_borrow_mut(|renderers| {
        let Some(state) = renderers.get_mut(&label) else {
            return false;
        };
        if state.document == *document {
            return false;
        }
        state.document.clone_from(document);
        state.layout_cache = None;
        true
    })
}

pub(super) fn invalidate(label: HWND) {
    unsafe { InvalidateRect(label, std::ptr::null(), 0) };
}

pub(super) fn measure_document(
    label: HWND,
    document: &CandidateDocument,
    maximum_width: i32,
) -> Option<(i32, i32)> {
    if label == 0 || maximum_width <= 0 {
        return None;
    }
    let device_context = unsafe { GetDC(label) };
    if device_context == 0 {
        return None;
    }
    let active_font = unsafe { SendMessageW(label, WM_GETFONT, 0, 0) as HFONT };
    let dpi = device_dpi(device_context);
    let result = RENDERERS.with_borrow_mut(|renderers| {
        let state = renderers.get_mut(&label)?;
        let body_font = if active_font == 0 {
            state.base_font
        } else {
            active_font
        };
        if state.layout_cache.as_ref().is_some_and(|cached| {
            cached.body_font == body_font
                && cached.maximum_width == maximum_width
                && cached.dpi == dpi
        }) {
            let cached = state.layout_cache.as_ref()?;
            return Some((cached.width, cached.layout.height));
        }

        let measured = measure_document_parts(device_context, document, state, body_font)?;
        let width = measured.natural_width.max(1).min(maximum_width.max(1));
        let layout = prepare_document(device_context, &measured, width)?;
        let height = layout.height;
        state.layout_cache = Some(LayoutCache {
            body_font,
            width,
            maximum_width,
            dpi,
            layout,
        });
        Some((width, height))
    });
    unsafe { ReleaseDC(label, device_context) };
    result
}

fn handle_subclass_message(
    window: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
    _: usize,
    _: usize,
) -> isize {
    match message {
        WM_PAINT => {
            paint_window(window);
            0
        }
        WM_PRINTCLIENT => {
            let device_context = wparam as HDC;
            if device_context != 0 {
                paint_client(window, device_context);
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_SETTEXT => {
            // STATIC's own handler synchronously redraws the label on every text update.
            // Store native text through the default window procedure, then queue one paint
            // after the caller has updated the structured layout and popup geometry.
            let result = unsafe { DefWindowProcW(window, message, wparam, lparam) };
            if result != 0 {
                unsafe { InvalidateRect(window, std::ptr::null(), 0) };
            }
            result
        }
        WM_SETFONT | WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            RENDERERS.with_borrow_mut(|renderers| {
                if let Some(state) = renderers.get_mut(&window) {
                    state.layout_cache = None;
                }
            });
            unsafe { DefSubclassProc(window, message, wparam, lparam) }
        }
        WM_NCDESTROY => {
            let state = RENDERERS.with_borrow_mut(|renderers| renderers.remove(&window));
            let fallback_font = unsafe { GetStockObject(DEFAULT_GUI_FONT) };
            unsafe { SendMessageW(window, WM_SETFONT, fallback_font as _, 0) };
            let result = unsafe { DefSubclassProc(window, message, wparam, lparam) };
            unsafe { RemoveWindowSubclass(window, Some(candidate_subclass_proc), SUBCLASS_ID) };
            if let Some(state) = state {
                destroy_renderer_state(state);
            }
            super::invalidate_render_caches(window);
            result
        }
        _ => unsafe { DefSubclassProc(window, message, wparam, lparam) },
    }
}

fn paint_window(window: HWND) {
    let mut paint: PAINTSTRUCT = unsafe { zeroed() };
    let device_context = unsafe { BeginPaint(window, &mut paint) };
    if device_context == 0 {
        return;
    }
    paint_client(window, device_context);
    unsafe { EndPaint(window, &paint) };
}

fn paint_client(window: HWND, device_context: HDC) {
    let mut client: RECT = unsafe { zeroed() };
    if unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect(window, &mut client) }
        == 0
    {
        return;
    }
    let width = client.right.saturating_sub(client.left).max(1);
    let active_font = unsafe { SendMessageW(window, WM_GETFONT, 0, 0) as HFONT };
    let dpi = device_dpi(device_context);
    RENDERERS.with_borrow_mut(|renderers| {
        let Some(state) = renderers.get_mut(&window) else {
            return;
        };
        let body_font = if active_font == 0 {
            state.base_font
        } else {
            active_font
        };
        let cache_matches = state.layout_cache.as_ref().is_some_and(|cached| {
            cached.body_font == body_font && cached.width == width && cached.dpi == dpi
        });
        if !cache_matches {
            if let Some(measured) =
                measure_document_parts(device_context, &state.document, state, body_font)
            {
                if let Some(layout) = prepare_document(device_context, &measured, width) {
                    state.layout_cache = Some(LayoutCache {
                        body_font,
                        width,
                        maximum_width: 0,
                        dpi,
                        layout,
                    });
                }
            }
        }
        if let Some(cached) = &state.layout_cache {
            draw_buffered(device_context, &client, &cached.layout, state);
        }
    });
}

fn destroy_renderer_state(state: RendererState) {
    unsafe {
        if state.owns_heading_font && state.heading_font != 0 {
            DeleteObject(state.heading_font as HGDIOBJ);
        }
        if state.owns_base_font && state.base_font != 0 {
            DeleteObject(state.base_font as HGDIOBJ);
        }
        if state.accent_brush != 0 {
            DeleteObject(state.accent_brush as HGDIOBJ);
        }
    }
}

fn device_dpi(device_context: HDC) -> (i32, i32) {
    unsafe {
        (
            GetDeviceCaps(device_context, LOGPIXELSX),
            GetDeviceCaps(device_context, LOGPIXELSY),
        )
    }
}

fn measure_document_parts(
    device_context: HDC,
    document: &CandidateDocument,
    state: &RendererState,
    body_font: HFONT,
) -> Option<MeasuredDocument> {
    let heading = MeasuredText {
        text: document.heading.clone(),
        size: measure_text(
            device_context,
            &document.heading,
            state.heading_font,
            0,
            false,
        )?,
        font: state.heading_font,
    };
    let page = if let Some(text) = &document.page {
        Some(MeasuredText {
            text: text.clone(),
            size: measure_text(device_context, text, state.heading_font, 0, false)?,
            font: state.heading_font,
        })
    } else {
        None
    };
    let hint = if let Some(text) = &document.hint {
        Some(MeasuredText {
            text: text.clone(),
            size: measure_text(device_context, text, state.heading_font, 0, false)?,
            font: state.heading_font,
        })
    } else {
        None
    };
    let index_width = measure_text(device_context, "5", body_font, 0, false)?.width;
    let mut rows = Vec::with_capacity(document.candidates.len());
    let mut natural_width = heading.size.width;
    if let Some(page) = &page {
        natural_width = natural_width.max(page.size.width).max(
            heading
                .size
                .width
                .saturating_add(HEADER_GAP)
                .saturating_add(page.size.width),
        );
    }
    for (position, entry) in document.candidates.iter().enumerate() {
        let index_text = entry.index.to_string();
        let index_size = measure_text(device_context, &index_text, body_font, 0, false)?;
        let candidate = MeasuredText {
            text: entry.text.clone(),
            size: measure_text(device_context, &entry.text, body_font, 0, false)?,
            font: body_font,
        };
        let mut metadata = Vec::with_capacity(2);
        if let Some(short_code) = &entry.short_code {
            let text = format!("簡:{short_code}");
            metadata.push(MeasuredText {
                size: measure_text(device_context, &text, state.heading_font, 0, false)?,
                text,
                font: state.heading_font,
            });
        }
        if let Some(pronunciation) = &entry.pronunciation {
            let text = format!("注:{pronunciation}");
            metadata.push(MeasuredText {
                size: measure_text(device_context, &text, state.heading_font, 0, false)?,
                text,
                font: state.heading_font,
            });
        }
        let metadata_width = metadata
            .iter()
            .map(|field| field.size.width)
            .fold(0i32, i32::saturating_add)
            .saturating_add(METADATA_GAP.saturating_mul(metadata.len().saturating_sub(1) as i32));
        let candidate_x = CONTENT_PADDING
            .saturating_add(index_width)
            .saturating_add(TEXT_GAP);
        let row_right = if metadata.is_empty() {
            candidate_x.saturating_add(candidate.size.width)
        } else {
            candidate_x
                .saturating_add(candidate.size.width)
                .saturating_add(TEXT_GAP)
                .saturating_add(metadata_width)
        };
        natural_width = natural_width.max(row_right.saturating_sub(CONTENT_PADDING));
        rows.push(MeasuredRow {
            index_text,
            index_size,
            candidate,
            metadata,
            metadata_width,
            first: position == 0,
        });
    }
    if let Some(hint) = &hint {
        natural_width = natural_width.max(hint.size.width);
    }
    Some(MeasuredDocument {
        heading,
        page,
        rows,
        hint,
        index_width,
        natural_width: natural_width.saturating_add(CONTENT_PADDING.saturating_mul(2)),
    })
}

fn prepare_document(
    device_context: HDC,
    measured: &MeasuredDocument,
    total_width: i32,
) -> Option<PreparedDocument> {
    let content_width = total_width
        .saturating_sub(CONTENT_PADDING.saturating_mul(2))
        .max(1);
    let left = CONTENT_PADDING;
    let mut y = CONTENT_PADDING;
    let heading_wrap = measured.heading.size.width > content_width;
    let heading_size = if heading_wrap {
        measure_text(
            device_context,
            &measured.heading.text,
            measured.heading.font,
            content_width,
            true,
        )?
    } else {
        measured.heading.size
    };
    let page_inline = measured.page.as_ref().is_some_and(|page| {
        measured
            .heading
            .size
            .width
            .saturating_add(HEADER_GAP)
            .saturating_add(page.size.width)
            <= content_width
    });
    let mut heading_specs = vec![DrawTextSpec {
        text: measured.heading.text.clone(),
        x: left,
        y,
        width: if page_inline {
            measured.heading.size.width.max(1)
        } else {
            content_width
        },
        height: heading_size.height,
        wrap: heading_wrap,
        right_aligned: false,
        color: system_text_color(),
        font: measured.heading.font,
    }];
    let mut header_height = heading_size.height;
    if let Some(page) = &measured.page {
        if page_inline {
            heading_specs.push(DrawTextSpec {
                text: page.text.clone(),
                x: left + content_width - page.size.width,
                y,
                width: page.size.width.max(1),
                height: page.size.height,
                wrap: false,
                right_aligned: true,
                color: secondary_text_color(
                    unsafe { GetSysColor(COLOR_WINDOW) },
                    system_text_color(),
                ),
                font: page.font,
            });
            header_height = header_height.max(page.size.height);
        } else {
            y = y.saturating_add(header_height).saturating_add(HEADER_GAP);
            let page_wrap = page.size.width > content_width;
            let page_size = if page_wrap {
                measure_text(device_context, &page.text, page.font, content_width, true)?
            } else {
                page.size
            };
            heading_specs.push(DrawTextSpec {
                text: page.text.clone(),
                x: left,
                y,
                width: content_width,
                height: page_size.height,
                wrap: page_wrap,
                right_aligned: false,
                color: secondary_text_color(
                    unsafe { GetSysColor(COLOR_WINDOW) },
                    system_text_color(),
                ),
                font: page.font,
            });
            header_height = header_height
                .saturating_add(HEADER_GAP)
                .saturating_add(page_size.height);
        }
    }
    y = CONTENT_PADDING.saturating_add(header_height);
    if !measured.rows.is_empty() || measured.hint.is_some() {
        y = y.saturating_add(HEADER_GAP);
    }

    let mut rows = Vec::with_capacity(measured.rows.len());
    let mut accent_rect = None;
    for row in &measured.rows {
        let layout =
            layout_candidate_row(device_context, row, content_width, measured.index_width, y)?;
        if row.first {
            accent_rect = Some(RECT {
                left: 0,
                top: y.saturating_sub(1),
                right: total_width,
                bottom: y.saturating_add(layout.height).saturating_add(1),
            });
        }
        y = y.saturating_add(layout.height).saturating_add(ROW_GAP);
        rows.push(layout);
    }

    let hint = if let Some(hint) = &measured.hint {
        if !measured.rows.is_empty() {
            y = y.saturating_add(HEADER_GAP);
        }
        let wrap = hint.size.width > content_width;
        let size = if wrap {
            measure_text(device_context, &hint.text, hint.font, content_width, true)?
        } else {
            hint.size
        };
        let spec = DrawTextSpec {
            text: hint.text.clone(),
            x: left,
            y,
            width: content_width,
            height: size.height,
            wrap,
            right_aligned: false,
            color: secondary_text_color(unsafe { GetSysColor(COLOR_WINDOW) }, system_text_color()),
            font: hint.font,
        };
        y = y.saturating_add(size.height);
        Some(spec)
    } else {
        None
    };

    Some(PreparedDocument {
        height: y.saturating_add(CONTENT_PADDING),
        heading: heading_specs,
        rows,
        accent_rect,
        hint,
    })
}

fn layout_candidate_row(
    device_context: HDC,
    row: &MeasuredRow,
    available_width: i32,
    index_width: i32,
    y: i32,
) -> Option<CandidateRowLayout> {
    let candidate_x = CONTENT_PADDING + index_width + TEXT_GAP;
    let candidate_available = available_width
        .saturating_sub(index_width)
        .saturating_sub(TEXT_GAP)
        .max(1);
    let metadata_inline = !row.metadata.is_empty()
        && metadata_is_inline(
            row.candidate.size.width,
            row.metadata_width,
            candidate_available,
        );
    let candidate_wrap = row.candidate.size.width > candidate_available;
    let candidate_size = if candidate_wrap {
        measure_text(
            device_context,
            &row.candidate.text,
            row.candidate.font,
            candidate_available,
            true,
        )?
    } else {
        row.candidate.size
    };
    let background = if row.first {
        ACCENT_BACKGROUND
    } else {
        unsafe { GetSysColor(COLOR_WINDOW) }
    };
    let fallback_secondary_color = if row.first {
        ACCENT_TEXT
    } else {
        system_text_color()
    };
    let secondary_color = secondary_text_color(background, fallback_secondary_color);
    let index = DrawTextSpec {
        text: row.index_text.clone(),
        x: CONTENT_PADDING
            .saturating_add(index_width)
            .saturating_sub(row.index_size.width),
        y,
        width: row.index_size.width.max(1),
        height: row.index_size.height,
        wrap: false,
        right_aligned: false,
        color: secondary_color,
        font: row.candidate.font,
    };
    let candidate = DrawTextSpec {
        text: row.candidate.text.clone(),
        x: candidate_x,
        y,
        width: if candidate_wrap {
            candidate_available
        } else {
            row.candidate.size.width.max(1)
        },
        height: candidate_size.height,
        wrap: candidate_wrap,
        right_aligned: false,
        color: system_text_color(),
        font: row.candidate.font,
    };
    let mut metadata_specs = Vec::with_capacity(row.metadata.len());
    let mut height = candidate_size.height.max(row.index_size.height);
    if metadata_inline {
        let mut x = candidate_x
            .saturating_add(row.candidate.size.width)
            .saturating_add(TEXT_GAP);
        for field in &row.metadata {
            metadata_specs.push(DrawTextSpec {
                text: field.text.clone(),
                x,
                y,
                width: field.size.width.max(1),
                height: field.size.height,
                wrap: false,
                right_aligned: false,
                color: secondary_color,
                font: field.font,
            });
            x = x
                .saturating_add(field.size.width)
                .saturating_add(METADATA_GAP);
            height = height.max(field.size.height);
        }
    } else if !row.metadata.is_empty() {
        let metadata_y = y
            .saturating_add(candidate_size.height)
            .saturating_add(ROW_GAP);
        let fields_fit = row.metadata_width <= candidate_available;
        if fields_fit {
            let mut x = candidate_x;
            let mut metadata_height = 0;
            for field in &row.metadata {
                metadata_specs.push(DrawTextSpec {
                    text: field.text.clone(),
                    x,
                    y: metadata_y,
                    width: field.size.width.max(1),
                    height: field.size.height,
                    wrap: false,
                    right_aligned: false,
                    color: secondary_color,
                    font: field.font,
                });
                x = x
                    .saturating_add(field.size.width)
                    .saturating_add(METADATA_GAP);
                metadata_height = metadata_height.max(field.size.height);
            }
            height = candidate_size
                .height
                .saturating_add(ROW_GAP)
                .saturating_add(metadata_height);
        } else {
            let mut next_y = metadata_y;
            for field in &row.metadata {
                let wrap = field.size.width > candidate_available;
                let field_size = if wrap {
                    measure_text(
                        device_context,
                        &field.text,
                        field.font,
                        candidate_available,
                        true,
                    )?
                } else {
                    field.size
                };
                metadata_specs.push(DrawTextSpec {
                    text: field.text.clone(),
                    x: candidate_x,
                    y: next_y,
                    width: if wrap {
                        candidate_available
                    } else {
                        field.size.width.max(1)
                    },
                    height: field_size.height,
                    wrap,
                    right_aligned: false,
                    color: secondary_color,
                    font: field.font,
                });
                next_y = next_y
                    .saturating_add(field_size.height)
                    .saturating_add(ROW_GAP);
            }
            height = next_y.saturating_sub(y).saturating_sub(ROW_GAP);
        }
    }
    Some(CandidateRowLayout {
        height,
        index,
        candidate,
        metadata: metadata_specs,
    })
}

fn draw_prepared(device_context: HDC, layout: &PreparedDocument, state: &RendererState) {
    if let Some(rect) = &layout.accent_rect {
        if state.accent_brush != 0 {
            unsafe { FillRect(device_context, rect, state.accent_brush) };
        }
    }
    for heading in &layout.heading {
        draw_text_spec(device_context, heading, heading.color);
    }
    for (index, row) in layout.rows.iter().enumerate() {
        draw_row(device_context, row, index == 0);
    }
    if let Some(hint) = &layout.hint {
        draw_text_spec(device_context, hint, hint.color);
    }
}

fn draw_buffered(
    device_context: HDC,
    client: &RECT,
    layout: &PreparedDocument,
    state: &RendererState,
) {
    let width = client.right.saturating_sub(client.left).max(1);
    let height = client.bottom.saturating_sub(client.top).max(1);
    let memory_dc = unsafe { CreateCompatibleDC(device_context) };
    if memory_dc == 0 {
        draw_direct(device_context, client, layout, state);
        return;
    }
    let bitmap = unsafe { CreateCompatibleBitmap(device_context, width, height) };
    if bitmap == 0 {
        unsafe { DeleteDC(memory_dc) };
        draw_direct(device_context, client, layout, state);
        return;
    }
    let previous_bitmap = unsafe { SelectObject(memory_dc, bitmap as HGDIOBJ) };
    if previous_bitmap == 0 || previous_bitmap as isize == -1 {
        unsafe {
            DeleteObject(bitmap as HGDIOBJ);
            DeleteDC(memory_dc);
        }
        draw_direct(device_context, client, layout, state);
        return;
    }

    draw_direct(memory_dc, client, layout, state);
    let copied = unsafe {
        BitBlt(
            device_context,
            client.left,
            client.top,
            width,
            height,
            memory_dc,
            0,
            0,
            SRCCOPY,
        )
    };
    unsafe {
        SelectObject(memory_dc, previous_bitmap);
        DeleteObject(bitmap as HGDIOBJ);
        DeleteDC(memory_dc);
    }
    if copied == 0 {
        draw_direct(device_context, client, layout, state);
    }
}

fn draw_direct(
    device_context: HDC,
    client: &RECT,
    layout: &PreparedDocument,
    state: &RendererState,
) {
    unsafe {
        FillRect(device_context, client, GetSysColorBrush(COLOR_WINDOW));
        SetBkMode(device_context, TRANSPARENT as i32);
    }
    draw_prepared(device_context, layout, state);
}

fn system_text_color() -> u32 {
    unsafe { GetSysColor(COLOR_WINDOWTEXT) }
}

pub(super) fn secondary_text_color(background: u32, fallback: u32) -> u32 {
    let gray = unsafe { GetSysColor(COLOR_GRAYTEXT) };
    if contrast_ratio(gray, background) >= 4.5 {
        gray
    } else {
        fallback
    }
}

pub(super) fn contrast_ratio(first: u32, second: u32) -> f64 {
    let luminance = |color: u32| {
        let component = |shift: u32| {
            let value = f64::from((color >> shift) & 0xffu32) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * component(0) + 0.7152 * component(8) + 0.0722 * component(16)
    };
    let first_luminance = luminance(first);
    let second_luminance = luminance(second);
    (first_luminance.max(second_luminance) + 0.05) / (first_luminance.min(second_luminance) + 0.05)
}

fn draw_row(device_context: HDC, row: &CandidateRowLayout, is_first: bool) {
    // The fixed number column keeps each candidate's text aligned, including wrapped rows.
    draw_text_spec(
        device_context,
        &row.index,
        if is_first {
            ACCENT_TEXT
        } else {
            row.index.color
        },
    );
    draw_text_spec(
        device_context,
        &row.candidate,
        if is_first {
            ACCENT_TEXT
        } else {
            row.candidate.color
        },
    );
    for metadata in &row.metadata {
        draw_text_spec(device_context, metadata, metadata.color);
    }
}

fn draw_text_spec(device_context: HDC, spec: &DrawTextSpec, color: u32) {
    draw_text(
        device_context,
        &spec.text,
        spec.font,
        spec.x,
        spec.y,
        spec.width,
        spec.height,
        spec.wrap,
        spec.right_aligned,
        color,
    );
}

fn draw_text(
    device_context: HDC,
    text: &str,
    font: HFONT,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    wrap: bool,
    right_aligned: bool,
    color: u32,
) {
    let wide_text = wide(text);
    let length = text_length(&wide_text);
    if length <= 0 || width <= 0 || height <= 0 {
        return;
    }
    let mut rect = RECT {
        left: x,
        top: y,
        right: x.saturating_add(width),
        bottom: y.saturating_add(height),
    };
    let flags = if wrap {
        windows_sys::Win32::Graphics::Gdi::DT_WORDBREAK
            | windows_sys::Win32::Graphics::Gdi::DT_NOPREFIX
    } else {
        windows_sys::Win32::Graphics::Gdi::DT_SINGLELINE
            | windows_sys::Win32::Graphics::Gdi::DT_NOPREFIX
            | if right_aligned {
                windows_sys::Win32::Graphics::Gdi::DT_RIGHT
            } else {
                0
            }
    };
    let previous_font = select_font(device_context, font);
    unsafe { SetTextColor(device_context, color) };
    if wrap {
        unsafe {
            DrawTextW(device_context, wide_text.as_ptr(), length, &mut rect, flags);
        }
    } else {
        unsafe { TextOutW(device_context, x, y, wide_text.as_ptr(), length) };
    }
    restore_font(device_context, previous_font);
}

fn measure_text(
    device_context: HDC,
    text: &str,
    font: HFONT,
    maximum_width: i32,
    wrap: bool,
) -> Option<TextSize> {
    let wide_text = wide(text);
    let length = text_length(&wide_text);
    if length <= 0 {
        return Some(TextSize {
            width: 0,
            height: 0,
        });
    }
    let previous_font = select_font(device_context, font);
    if !wrap {
        let mut size: SIZE = unsafe { zeroed() };
        let measured =
            unsafe { GetTextExtentPoint32W(device_context, wide_text.as_ptr(), length, &mut size) };
        restore_font(device_context, previous_font);
        return (measured != 0 && size.cy > 0).then_some(TextSize {
            width: size.cx.max(1),
            height: size.cy.max(1),
        });
    }
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: maximum_width.max(1),
        bottom: 0,
    };
    let flags = windows_sys::Win32::Graphics::Gdi::DT_CALCRECT
        | windows_sys::Win32::Graphics::Gdi::DT_NOPREFIX
        | windows_sys::Win32::Graphics::Gdi::DT_WORDBREAK;
    let height = unsafe { DrawTextW(device_context, wide_text.as_ptr(), length, &mut rect, flags) };
    restore_font(device_context, previous_font);
    (height > 0 && rect.bottom > 0).then_some(TextSize {
        width: rect.right.max(1),
        height: rect.bottom.max(1),
    })
}

fn select_font(device_context: HDC, font: HFONT) -> HGDIOBJ {
    if font == 0 {
        return 0;
    }
    unsafe { SelectObject(device_context, font as HGDIOBJ) }
}

fn restore_font(device_context: HDC, previous_font: HGDIOBJ) {
    if previous_font != 0 && previous_font as isize != -1 {
        unsafe { SelectObject(device_context, previous_font) };
    }
}

fn text_length(text: &[u16]) -> i32 {
    i32::try_from(
        text.len()
            .saturating_sub(usize::from(text.last() == Some(&0))),
    )
    .unwrap_or(i32::MAX)
}

pub(super) fn metadata_is_inline(
    candidate_width: i32,
    metadata_width: i32,
    available_width: i32,
) -> bool {
    candidate_width
        .saturating_add(TEXT_GAP)
        .saturating_add(metadata_width)
        <= available_width
}

unsafe extern "system" fn popup_subclass_proc(
    window: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
    _: usize,
    _: usize,
) -> isize {
    match message {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut paint: PAINTSTRUCT = unsafe { zeroed() };
            let device_context = unsafe { BeginPaint(window, &mut paint) };
            if device_context != 0 {
                let mut client: RECT = unsafe { zeroed() };
                if unsafe { GetClientRect(window, &mut client) } != 0 {
                    unsafe {
                        FillRect(device_context, &client, GetSysColorBrush(COLOR_WINDOW));
                    }
                }
                unsafe { EndPaint(window, &paint) };
            }
            0
        }
        WM_NCDESTROY => {
            let result = unsafe { DefSubclassProc(window, message, wparam, lparam) };
            unsafe { RemoveWindowSubclass(window, Some(popup_subclass_proc), POPUP_SUBCLASS_ID) };
            result
        }
        _ => unsafe { DefSubclassProc(window, message, wparam, lparam) },
    }
}

unsafe extern "system" fn candidate_subclass_proc(
    window: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
    _: usize,
    _: usize,
) -> isize {
    handle_subclass_message(window, message, wparam, lparam, 0, 0)
}

const fn rgb(red: u8, green: u8, blue: u8) -> u32 {
    red as u32 | ((green as u32) << 8) | ((blue as u32) << 16)
}
