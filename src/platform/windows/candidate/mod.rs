use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
};

use windows_sys::Win32::{
    Foundation::{HINSTANCE, HWND, POINT, RECT},
    Graphics::Gdi::{
        ClientToScreen, CreateFontIndirectW, DeleteObject, GetDC, GetDeviceCaps, GetMonitorInfoW,
        GetObjectW, GetStockObject, HFONT, HGDIOBJ, LOGFONTW, LOGPIXELSX, LOGPIXELSY,
        MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, ReleaseDC, SYSTEM_FONT,
    },
    UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GWL_EXSTYLE, GetWindowLongPtrW, GetWindowRect,
        HWND_TOPMOST, IsWindowVisible, SW_HIDE, SW_SHOWNOACTIVATE, SWP_DEFERERASE, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SendMessageW,
        SetWindowPos, SetWindowTextW, ShowWindow, WM_GETFONT, WM_SETFONT, WS_BORDER, WS_CHILD,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
    },
};

use liuflow::core::engine::{Command, Engine, QueryKind};

use super::runtime::{Runtime, wide};

mod opacity;
mod render;
mod timing;
pub(in crate::platform::windows) use opacity::set_opacity;

pub(super) const DEFAULT_POPUP_WIDTH: i32 = 380;
pub(super) const SHORT_POPUP_WIDTH: i32 = 320;
pub(super) const LONG_POPUP_WIDTH: i32 = 500;
const POPUP_HEIGHT: i32 = 250;
const POPUP_INSET: i32 = 10;
pub(super) const DEFAULT_ZOOM_STEPS: i32 = 10;
pub(super) const MIN_ZOOM_STEPS: i32 = 3;
pub(super) const MAX_ZOOM_STEPS: i32 = 30;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct DisplayOptions {
    pub(super) show_short_code: bool,
    pub(super) show_pronunciation: bool,
}

impl Default for DisplayOptions {
    fn default() -> Self {
        Self {
            show_short_code: true,
            show_pronunciation: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PopupGeometry {
    popup_width: i32,
    popup_height: i32,
    inset: i32,
    cursor_offset_x: i32,
    cursor_offset_y: i32,
    label_width: i32,
    label_height: i32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct WorkArea {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct GeometryCacheKey {
    label: HWND,
    text: Vec<u16>,
    maximum: PopupGeometry,
    work_area: Option<WorkArea>,
    font: HFONT,
    dpi: (i32, i32),
    document: Option<CandidateDocument>,
}

#[derive(Default)]
struct GeometryCache {
    cached: Option<(GeometryCacheKey, PopupGeometry)>,
}

impl GeometryCache {
    fn get_or_measure(
        &mut self,
        key: GeometryCacheKey,
        measure: impl FnOnce() -> Option<PopupGeometry>,
    ) -> Option<PopupGeometry> {
        if let Some((cached_key, geometry)) = &self.cached {
            if cached_key == &key {
                return Some(*geometry);
            }
        }

        let geometry = measure()?;
        self.cached = Some((key, geometry));
        Some(geometry)
    }

    fn clear_label(&mut self, label: HWND) {
        if self
            .cached
            .as_ref()
            .is_some_and(|(key, _)| key.label == label)
        {
            self.cached = None;
        }
    }
}

thread_local! {
    static GEOMETRY_CACHE: RefCell<GeometryCache> = const { RefCell::new(GeometryCache { cached: None }) };
    static LABEL_TEXT_CACHE: RefCell<Option<(HWND, Vec<u16>)>> = const { RefCell::new(None) };
}

impl WorkArea {
    fn from_rect(rect: RECT) -> Option<Self> {
        if rect.right <= rect.left || rect.bottom <= rect.top {
            return None;
        }
        Some(Self {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        })
    }

    fn width(self) -> i64 {
        i64::from(self.right) - i64::from(self.left)
    }

    fn height(self) -> i64 {
        i64::from(self.bottom) - i64::from(self.top)
    }
}

fn popup_geometry(base_width: i32, zoom_steps: i32) -> PopupGeometry {
    let zoom_steps = zoom_steps.clamp(MIN_ZOOM_STEPS, MAX_ZOOM_STEPS);
    let popup_width = scale_dimension(base_width, zoom_steps);
    let popup_height = scale_dimension(POPUP_HEIGHT, zoom_steps);
    let inset = scale_dimension(POPUP_INSET, zoom_steps).max(1);
    PopupGeometry {
        popup_width,
        popup_height,
        inset,
        cursor_offset_x: scale_dimension(12, zoom_steps),
        cursor_offset_y: scale_dimension(18, zoom_steps),
        label_width: popup_width - 2 * inset,
        label_height: popup_height - 2 * inset,
    }
}

fn work_area_for_point(point: POINT) -> Option<WorkArea> {
    let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
    if monitor == 0 {
        return None;
    }

    let mut monitor_info: MONITORINFO = unsafe { zeroed() };
    monitor_info.cbSize = size_of::<MONITORINFO>() as u32;
    if unsafe { GetMonitorInfoW(monitor, &mut monitor_info) } == 0 {
        return None;
    }
    WorkArea::from_rect(monitor_info.rcWork)
}

fn cap_popup_geometry(mut maximum: PopupGeometry, area: WorkArea) -> PopupGeometry {
    maximum.popup_width = i64::from(maximum.popup_width.max(1)).min(area.width()) as i32;
    maximum.popup_height = i64::from(maximum.popup_height.max(1)).min(area.height()) as i32;

    let max_inset = ((maximum.popup_width - 1) / 2).min((maximum.popup_height - 1) / 2);
    maximum.inset = maximum.inset.clamp(0, max_inset);
    maximum.label_width = maximum.popup_width - maximum.inset * 2;
    maximum.label_height = maximum.popup_height - maximum.inset * 2;
    maximum
}

fn popup_position(point: POINT, geometry: PopupGeometry, work_area: Option<WorkArea>) -> POINT {
    let Some(area) = work_area else {
        return POINT {
            x: point.x.saturating_add(geometry.cursor_offset_x),
            y: point.y.saturating_add(geometry.cursor_offset_y),
        };
    };

    POINT {
        x: place_popup_axis(
            point.x,
            geometry.cursor_offset_x,
            geometry.popup_width,
            area.left,
            area.right,
        ),
        y: place_popup_axis(
            point.y,
            geometry.cursor_offset_y,
            geometry.popup_height,
            area.top,
            area.bottom,
        ),
    }
}

fn place_popup_axis(cursor: i32, offset: i32, popup_size: i32, minimum: i32, maximum: i32) -> i32 {
    let minimum = i64::from(minimum);
    let maximum = i64::from(maximum) - i64::from(popup_size);
    let preferred = i64::from(cursor) + i64::from(offset);
    if preferred >= minimum && preferred <= maximum {
        return preferred as i32;
    }

    let flipped = i64::from(cursor) - i64::from(offset) - i64::from(popup_size);
    if flipped >= minimum && flipped <= maximum {
        return flipped as i32;
    }
    preferred.clamp(minimum, maximum) as i32
}

fn scale_dimension(value: i32, zoom_steps: i32) -> i32 {
    let scaled = i64::from(value) * i64::from(zoom_steps);
    let rounded = if scaled >= 0 {
        (scaled + 5) / 10
    } else {
        (scaled - 5) / 10
    };
    rounded.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

fn scaled_font_dimensions(height: i32, width: i32, zoom_steps: i32) -> (i32, i32) {
    (
        scale_dimension(height, zoom_steps),
        scale_dimension(width, zoom_steps),
    )
}

pub(super) fn zoom_steps_after_command(current: i32, command: Command) -> Option<i32> {
    match command {
        Command::IncreaseZoom => Some(
            current
                .saturating_add(1)
                .clamp(MIN_ZOOM_STEPS, MAX_ZOOM_STEPS),
        ),
        Command::DecreaseZoom => Some(
            current
                .saturating_sub(1)
                .clamp(MIN_ZOOM_STEPS, MAX_ZOOM_STEPS),
        ),
        _ => None,
    }
}

pub(super) fn candidate_width_for_command(command: Command) -> Option<i32> {
    match command {
        Command::About
        | Command::ToggleDiagnostics
        | Command::IncreaseZoom
        | Command::DecreaseZoom
        | Command::OpenCustomDictionary
        | Command::SimplifiedOutput
        | Command::TraditionalOutput
        | Command::SelectedCodesToText
        | Command::SelectedTextToCodes
        | Command::ToggleCompatibilityInput => None,
        Command::ShortWindow => Some(SHORT_POPUP_WIDTH),
        Command::LongWindow => Some(LONG_POPUP_WIDTH),
    }
}

pub(super) fn initial_font(label: HWND) -> HFONT {
    unsafe { SendMessageW(label, WM_GETFONT, 0, 0) as HFONT }
}

pub(super) fn set_zoom(runtime: &mut Runtime, zoom_steps: i32) -> Result<(), ()> {
    let zoom_steps = zoom_steps.clamp(MIN_ZOOM_STEPS, MAX_ZOOM_STEPS);
    if zoom_steps == runtime.candidate_zoom_steps {
        return Ok(());
    }

    let font = if zoom_steps == DEFAULT_ZOOM_STEPS {
        runtime.candidate_default_font
    } else {
        create_zoom_font(runtime.candidate_default_font, zoom_steps)?
    };
    let geometry = popup_geometry(runtime.candidate_width, zoom_steps);
    resize(runtime, geometry);

    unsafe {
        SendMessageW(runtime.candidate_label, WM_SETFONT, font as _, 1);
    }
    render::update_heading_font(
        runtime.candidate_label,
        runtime.candidate_default_font,
        zoom_steps,
    );
    let previous_font = runtime.candidate_zoom_font;
    runtime.candidate_zoom_steps = zoom_steps;
    runtime.candidate_zoom_font = if zoom_steps == DEFAULT_ZOOM_STEPS {
        0
    } else {
        font
    };
    if previous_font != 0 {
        unsafe { DeleteObject(previous_font as HGDIOBJ) };
    }
    Ok(())
}

fn create_zoom_font(default_font: HFONT, zoom_steps: i32) -> Result<HFONT, ()> {
    let source_font = if default_font == 0 {
        unsafe { GetStockObject(SYSTEM_FONT) as HFONT }
    } else {
        default_font
    };
    if source_font == 0 {
        return Err(());
    }

    let mut log_font: LOGFONTW = unsafe { zeroed() };
    let copied = unsafe {
        GetObjectW(
            source_font as HGDIOBJ,
            size_of::<LOGFONTW>() as i32,
            (&mut log_font as *mut LOGFONTW).cast(),
        )
    };
    if copied != size_of::<LOGFONTW>() as i32 {
        return Err(());
    }
    (log_font.lfHeight, log_font.lfWidth) =
        scaled_font_dimensions(log_font.lfHeight, log_font.lfWidth, zoom_steps);

    // A raster system font can keep its original height even when lfHeight changes.
    log_font.lfOutPrecision = windows_sys::Win32::Graphics::Gdi::OUT_TT_ONLY_PRECIS;
    let font = unsafe { CreateFontIndirectW(&log_font) };
    if font == 0 { Err(()) } else { Ok(font) }
}

fn resize(runtime: &Runtime, geometry: PopupGeometry) {
    resize_label_for_geometry(
        runtime.candidate_window,
        runtime.candidate_label,
        geometry,
        None,
    );
    unsafe {
        SetWindowPos(
            runtime.candidate_window,
            HWND_TOPMOST,
            0,
            0,
            geometry.popup_width,
            geometry.popup_height,
            SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}

fn label_rect_matches(window: HWND, label: HWND, geometry: PopupGeometry) -> bool {
    let mut rect: RECT = unsafe { zeroed() };
    let mut client_origin = POINT { x: 0, y: 0 };
    if unsafe { GetWindowRect(label, &mut rect) } == 0
        || unsafe { ClientToScreen(window, &mut client_origin) } == 0
    {
        return false;
    }

    rect.left - client_origin.x == geometry.inset
        && rect.top - client_origin.y == geometry.inset
        && rect.right - rect.left == geometry.label_width
        && rect.bottom - rect.top == geometry.label_height
}

fn resize_label_for_geometry(
    window: HWND,
    label: HWND,
    geometry: PopupGeometry,
    diagnostic_timing: Option<&mut timing::RefreshTiming>,
) -> bool {
    if label_rect_matches(window, label, geometry) {
        return false;
    }

    timing::measure(
        diagnostic_timing,
        timing::RefreshPhase::ChildSetWindowPos,
        |_| unsafe {
            SetWindowPos(
                label,
                0,
                geometry.inset,
                geometry.inset,
                geometry.label_width,
                geometry.label_height,
                SWP_DEFERERASE | SWP_NOACTIVATE | SWP_NOZORDER,
            ) != 0
        },
    )
}

fn present_popup_if_needed(
    window: HWND,
    position: Option<POINT>,
    geometry: PopupGeometry,
    diagnostic_timing: Option<&mut timing::RefreshTiming>,
) -> bool {
    let mut current_rect: RECT = unsafe { zeroed() };
    let has_rect = unsafe { GetWindowRect(window, &mut current_rect) != 0 };
    let visible = unsafe { IsWindowVisible(window) != 0 };
    let is_topmost = position.is_some()
        && unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } & WS_EX_TOPMOST as isize != 0;
    let size_matches = has_rect
        && current_rect.right - current_rect.left == geometry.popup_width
        && current_rect.bottom - current_rect.top == geometry.popup_height;
    let position_matches = position.is_none_or(|position| {
        has_rect && current_rect.left == position.x && current_rect.top == position.y
    });
    let topmost_matches = position.is_none() || is_topmost;
    let matches = size_matches && position_matches && topmost_matches;
    if visible && matches {
        return false;
    }

    let mut flags = SWP_DEFERERASE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    if !visible {
        flags |= SWP_SHOWWINDOW;
    }
    if size_matches {
        flags |= SWP_NOSIZE;
    }
    let (insert_after, x, y) = if let Some(position) = position {
        if position_matches {
            flags |= SWP_NOMOVE;
        }
        if is_topmost {
            flags |= SWP_NOZORDER;
            (0, position.x, position.y)
        } else {
            (HWND_TOPMOST, position.x, position.y)
        }
    } else {
        // Without a cursor target, retain both the current position and Z order.
        flags |= SWP_NOMOVE | SWP_NOZORDER;
        (0, 0, 0)
    };

    let placed = timing::measure(
        diagnostic_timing,
        timing::RefreshPhase::PopupSetWindowPos,
        |_| unsafe {
            SetWindowPos(
                window,
                insert_after,
                x,
                y,
                geometry.popup_width,
                geometry.popup_height,
                flags,
            ) != 0
        },
    );
    if !placed {
        set_popup_visibility_if_needed(window, true);
    }
    placed
}

fn set_popup_visibility_if_needed(window: HWND, visible: bool) -> bool {
    if (unsafe { IsWindowVisible(window) != 0 }) == visible {
        return false;
    }
    unsafe {
        ShowWindow(window, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
    }
    true
}

pub(super) fn destroy_zoom_font(label: HWND, default_font: HFONT, font: HFONT) {
    invalidate_render_caches(label);
    if font != 0 {
        unsafe {
            if label != 0 {
                SendMessageW(label, WM_SETFONT, default_font as _, 0);
            }
            DeleteObject(font as HGDIOBJ);
        }
    }
}

fn format_candidate_row(index: usize, candidate: &str, short_code: Option<&str>) -> String {
    match short_code {
        Some(short_code) => format!("{index}. {candidate}  簡:{short_code}"),
        None => format!("{index}. {candidate}"),
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct CandidateDocument {
    pub(super) heading: String,
    pub(super) page: Option<String>,
    pub(super) candidates: Vec<CandidateEntry>,
    pub(super) hint: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct CandidateEntry {
    pub(super) index: usize,
    pub(super) text: String,
    pub(super) short_code: Option<String>,
    pub(super) pronunciation: Option<String>,
}

impl CandidateDocument {
    fn accessibility_lines(&self) -> Vec<String> {
        let mut lines = vec![self.heading.clone()];
        if let Some(page) = &self.page {
            lines.push(page.clone());
        }
        lines.extend(self.candidates.iter().map(|candidate| {
            let mut line = format_candidate_row(
                candidate.index,
                &candidate.text,
                candidate.short_code.as_deref(),
            );
            if let Some(pronunciation) = &candidate.pronunciation {
                line.push_str("  注:");
                line.push_str(pronunciation);
            }
            line
        }));
        if let Some(hint) = &self.hint {
            lines.push(hint.clone());
        }
        lines
    }

    fn accessibility_text(&self) -> String {
        self.accessibility_lines().join("\r\n")
    }
}

pub(super) fn candidate_document(engine: &Engine, options: DisplayOptions) -> CandidateDocument {
    let query_kind = engine.query_kind();
    let display = engine.composition_display();
    let heading = match query_kind {
        QueryKind::Liu => format!("字碼：{display}"),
        QueryKind::SameSound => format!("同音：{display}"),
        QueryKind::Zhuyin => format!("注音：{display}"),
    };
    let mut document = CandidateDocument {
        heading,
        ..CandidateDocument::default()
    };

    let (page, page_count) = engine.candidate_page_info();
    if page_count > 1 {
        let page_hint = if query_kind == QueryKind::SameSound {
            "空白查詢／翻頁"
        } else {
            "Shift+Space 翻頁"
        };
        document.page = Some(format!(
            "第 {} / {} 頁（{page_hint}）",
            page + 1,
            page_count
        ));
    }

    match query_kind {
        QueryKind::SameSound if !engine.pinyin_available() => {
            document.hint = Some("未載入 pinyi.txt；Esc 取消。".to_owned());
        }
        QueryKind::SameSound => {
            append_candidate_rows(&mut document.candidates, engine, options);
            document.hint = Some("空白查詢／翻頁；數字選字；Esc 取消。".to_owned());
        }
        QueryKind::Zhuyin if !engine.pinyin_available() => {
            document.hint = Some("未載入 pinyi.txt；Esc 取消。".to_owned());
        }
        QueryKind::Zhuyin => {
            if engine
                .visible_candidates()
                .is_some_and(|candidates| !candidates.is_empty())
            {
                append_candidate_rows(&mut document.candidates, engine, options);
                document.hint = Some("數字選字；空白選字；Esc 取消。".to_owned());
            } else {
                document.hint = Some("輸入聲調或按空白查詢；Esc 取消。".to_owned());
            }
        }
        QueryKind::Liu if engine.code().is_some_and(|code| code.starts_with(",,,")) => {
            if engine
                .visible_candidates()
                .is_some_and(|candidates| !candidates.is_empty())
            {
                append_candidate_rows(&mut document.candidates, engine, options);
                document.hint = Some("數字選字；空白選字；Esc 取消。".to_owned());
            } else {
                document.hint = Some("保留命令；Esc 取消。".to_owned());
            }
        }
        QueryKind::Liu => {
            if let Some(candidates) = engine.visible_candidates() {
                for (index, candidate) in candidates.iter().take(6).enumerate() {
                    document
                        .candidates
                        .push(candidate_entry(engine, index, candidate, options));
                }
                if candidates.is_empty() {
                    document.hint = Some("無候選；Enter 提交原碼，Esc 取消。".to_owned());
                }
            } else {
                document.hint = Some("無候選；Enter 提交原碼，Esc 取消。".to_owned());
            }
        }
    }

    document
}

#[cfg(test)]
pub(super) fn composition_lines(engine: &Engine, options: DisplayOptions) -> Vec<String> {
    candidate_document(engine, options).accessibility_lines()
}

fn append_candidate_rows(rows: &mut Vec<CandidateEntry>, engine: &Engine, options: DisplayOptions) {
    if let Some(candidates) = engine.visible_candidates() {
        for (index, candidate) in candidates.iter().take(6).enumerate() {
            rows.push(candidate_entry(engine, index, candidate, options));
        }
    }
}

fn candidate_entry(
    engine: &Engine,
    index: usize,
    candidate: &str,
    options: DisplayOptions,
) -> CandidateEntry {
    let short_code = options
        .show_short_code
        .then(|| engine.shortest_code_for(candidate))
        .flatten()
        .map(str::to_owned);
    let pronunciation = options
        .show_pronunciation
        .then(|| engine.pronunciations_for(candidate))
        .flatten()
        .filter(|readings| !readings.is_empty())
        .map(|readings| readings.join("／"));
    CandidateEntry {
        index,
        text: candidate.to_owned(),
        short_code,
        pronunciation,
    }
}

pub(super) unsafe fn create(instance: HINSTANCE, owner: HWND) -> (HWND, HWND) {
    let class = wide("STATIC");
    let title = wide("");
    let window = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP | WS_BORDER,
            0,
            0,
            DEFAULT_POPUP_WIDTH,
            POPUP_HEIGHT,
            owner,
            0,
            instance,
            std::ptr::null(),
        )
    };
    if window == 0 {
        return (0, 0);
    }

    let label_class = wide("STATIC");
    let label_text = wide("");
    let label = unsafe {
        CreateWindowExW(
            0,
            label_class.as_ptr(),
            label_text.as_ptr(),
            WS_CHILD | WS_VISIBLE,
            10,
            10,
            DEFAULT_POPUP_WIDTH - 20,
            POPUP_HEIGHT - 20,
            window,
            0,
            instance,
            std::ptr::null(),
        )
    };
    if label == 0 || !render::install(window, label) {
        unsafe { DestroyWindow(window) };
        return (0, 0);
    }
    (window, label)
}

pub(super) fn refresh(runtime: &Runtime) {
    if runtime.candidate_window == 0 || runtime.candidate_label == 0 {
        return;
    }
    let mut diagnostic_timing = runtime
        .active_diagnostics()
        .map(|session| timing::RefreshTiming::start(session.session_id()));
    let Some(_) = runtime.engine.code() else {
        timing::measure(
            diagnostic_timing.as_mut(),
            timing::RefreshPhase::PopupPresent,
            |_| {
                set_popup_visibility_if_needed(runtime.candidate_window, false);
            },
        );
        observe_refresh_return(runtime, diagnostic_timing);
        return;
    };

    let previous_visibility = runtime
        .active_diagnostics()
        .map(|_| unsafe { IsWindowVisible(runtime.candidate_window) != 0 });

    let document = timing::measure(
        diagnostic_timing.as_mut(),
        timing::RefreshPhase::TextComposition,
        |_| candidate_document(&runtime.engine, runtime.display_options),
    );
    let accessibility_text = document.accessibility_text();
    let wide_text = wide(&accessibility_text);
    let document_changed = render::update_document(runtime.candidate_label, &document);
    let text_changed = timing::measure(
        diagnostic_timing.as_mut(),
        timing::RefreshPhase::LabelText,
        |_| set_label_text_if_changed(runtime.candidate_label, &wide_text),
    );
    if document_changed && !text_changed {
        render::invalidate(runtime.candidate_label);
    }

    let (point, has_cursor, work_area, geometry) = timing::measure(
        diagnostic_timing.as_mut(),
        timing::RefreshPhase::CursorWorkAreaMeasure,
        |_| {
            let mut maximum = popup_geometry(runtime.candidate_width, runtime.candidate_zoom_steps);
            let mut point: POINT = unsafe { zeroed() };
            let has_cursor = unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut point) != 0
            };
            let work_area = if has_cursor {
                work_area_for_point(point)
            } else {
                None
            };
            if let Some(area) = work_area {
                maximum = cap_popup_geometry(maximum, area);
            }
            let geometry = fit_document_geometry_for_refresh(
                runtime.candidate_label,
                &wide_text,
                &document,
                maximum,
                work_area,
            );
            (point, has_cursor, work_area, geometry)
        },
    );
    timing::measure(
        diagnostic_timing.as_mut(),
        timing::RefreshPhase::ChildLayout,
        |native_timing| {
            resize_label_for_geometry(
                runtime.candidate_window,
                runtime.candidate_label,
                geometry,
                native_timing,
            )
        },
    );
    timing::measure(
        diagnostic_timing.as_mut(),
        timing::RefreshPhase::PopupPresent,
        |native_timing| {
            let position = has_cursor.then(|| popup_position(point, geometry, work_area));
            present_popup_if_needed(runtime.candidate_window, position, geometry, native_timing);
        },
    );

    if let (Some(was_visible), Some(session)) = (previous_visibility, runtime.active_diagnostics())
    {
        let is_visible = unsafe { IsWindowVisible(runtime.candidate_window) != 0 };
        if super::diagnostics::instrumentation::candidate_shown_transition(was_visible, is_visible)
        {
            let process_ids = runtime.target.map(|target| {
                timing::measure(
                    diagnostic_timing.as_mut(),
                    timing::RefreshPhase::ShownDiagnosticPids,
                    |_| target.diagnostic_process_ids(),
                )
            });
            let (foreground_pid, focus_pid) = process_ids.unwrap_or((None, None));
            session.observe(
                super::diagnostics::Event::CandidateShown,
                foreground_pid,
                focus_pid,
                std::time::Duration::ZERO,
            );
        }
    }
    observe_refresh_return(runtime, diagnostic_timing);
}

fn observe_refresh_return(runtime: &Runtime, diagnostic_timing: Option<timing::RefreshTiming>) {
    let Some(diagnostic_timing) = diagnostic_timing else {
        return;
    };
    let Some(session) = runtime
        .active_diagnostics()
        .filter(|session| session.session_id() == diagnostic_timing.session_id())
    else {
        return;
    };
    let total = diagnostic_timing.elapsed();
    session.observe(
        super::diagnostics::Event::CandidateRefreshReturn,
        None,
        None,
        total,
    );
    diagnostic_timing.observe_phases(session, total);
}

fn fit_popup_geometry(
    mut maximum: PopupGeometry,
    text_width: i32,
    text_height: i32,
) -> PopupGeometry {
    let padding = maximum.inset.saturating_mul(2);
    let label_width = text_width.max(1).min(maximum.label_width.max(1));
    maximum.label_width = label_width;
    maximum.label_height = text_height.max(1).min(maximum.label_height.max(1));
    maximum.popup_width = label_width.saturating_add(padding).min(maximum.popup_width);
    maximum.popup_height = maximum
        .label_height
        .saturating_add(padding)
        .min(maximum.popup_height);
    maximum
}

fn fit_document_geometry_for_refresh(
    label: HWND,
    text: &[u16],
    document: &CandidateDocument,
    maximum: PopupGeometry,
    work_area: Option<WorkArea>,
) -> PopupGeometry {
    let font = unsafe { SendMessageW(label, WM_GETFONT, 0, 0) as HFONT };
    if let Some(dpi) = label_dpi(label) {
        let key = GeometryCacheKey {
            label,
            text: text.to_vec(),
            maximum,
            work_area,
            font,
            dpi,
            document: Some(document.clone()),
        };
        return GEOMETRY_CACHE
            .with_borrow_mut(|cache| {
                cache.get_or_measure(key, || {
                    render::measure_document(label, document, maximum.label_width)
                        .map(|(width, height)| fit_popup_geometry(maximum, width, height))
                })
            })
            .unwrap_or(maximum);
    }
    invalidate_geometry_cache(label);
    render::measure_document(label, document, maximum.label_width)
        .map(|(width, height)| fit_popup_geometry(maximum, width, height))
        .unwrap_or(maximum)
}

fn label_dpi(label: HWND) -> Option<(i32, i32)> {
    let device_context = unsafe { GetDC(label) };
    if device_context == 0 {
        return None;
    }
    let dpi = unsafe {
        (
            GetDeviceCaps(device_context, LOGPIXELSX as i32),
            GetDeviceCaps(device_context, LOGPIXELSY as i32),
        )
    };
    unsafe { ReleaseDC(label, device_context) };
    (dpi.0 > 0 && dpi.1 > 0).then_some(dpi)
}

fn invalidate_geometry_cache(label: HWND) {
    GEOMETRY_CACHE.with_borrow_mut(|cache| cache.clear_label(label));
}

fn set_label_text_if_changed(label: HWND, text: &[u16]) -> bool {
    let unchanged = LABEL_TEXT_CACHE.with_borrow(|cached| {
        cached.as_ref().is_some_and(|(cached_label, cached_text)| {
            *cached_label == label && cached_text == text
        })
    });
    if unchanged {
        return false;
    }

    if unsafe { SetWindowTextW(label, text.as_ptr()) } == 0 {
        return false;
    }
    LABEL_TEXT_CACHE.with_borrow_mut(|cached| *cached = Some((label, text.to_vec())));
    true
}

fn invalidate_render_caches(label: HWND) {
    invalidate_geometry_cache(label);
    LABEL_TEXT_CACHE.with_borrow_mut(|cached| {
        if cached
            .as_ref()
            .is_some_and(|(cached_label, _)| *cached_label == label)
        {
            *cached = None;
        }
    });
}

#[cfg(test)]
mod tests;
