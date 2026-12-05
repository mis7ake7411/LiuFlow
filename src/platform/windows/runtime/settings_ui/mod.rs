use std::{mem::size_of, ptr::null};

use liuflow::core::{
    engine::{Command, Mode, OutputScript},
    width::CharacterWidth,
};
use windows_sys::Win32::{
    Foundation::{HINSTANCE, HWND, LPARAM, RECT},
    Graphics::Gdi::{CreateFontIndirectW, DEFAULT_GUI_FONT, DeleteObject, GetStockObject, HFONT},
    UI::{
        Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus},
        WindowsAndMessaging::{
            BM_SETCHECK, BS_AUTOCHECKBOX, BS_GROUPBOX, BS_PUSHBUTTON, CB_ADDSTRING, CB_ERR,
            CB_SETCURSEL, CBS_DROPDOWNLIST, CreateWindowExW, GetClientRect, NONCLIENTMETRICSW,
            SPI_GETNONCLIENTMETRICS, SendMessageW, SetWindowTextW, SystemParametersInfoW,
            WM_SETFONT, WS_CHILD, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
        },
    },
};

use super::{ModeSwitchShortcut, Runtime, UiCommand, compatibility};

#[cfg(test)]
mod tests;

pub(super) const ID_TOGGLE: usize = 1001;
pub(super) const ID_EXIT: usize = 1002;
pub(super) const ID_INPUT_MODE: usize = 1003;
pub(super) const ID_MIXED_INPUT: usize = 1004;
pub(super) const ID_MODE_SHORTCUT: usize = 1005;
pub(super) const ID_COMPATIBILITY: usize = 1006;
pub(super) const ID_GAME_MODE: usize = 1007;
pub(super) const ID_STARTUP_MODE: usize = 1008;
pub(super) const ID_OUTPUT_SCRIPT: usize = 1009;
pub(super) const ID_CHARACTER_WIDTH: usize = 1010;
pub(super) const ID_WIDTH_SHORTCUT: usize = 1011;
pub(super) const ID_SHORT_CODE: usize = 1012;
pub(super) const ID_PRONUNCIATION: usize = 1013;
pub(super) const ID_CANDIDATE_OPACITY: usize = 1014;
pub(super) const ID_SOUND_ENABLED: usize = 1015;
pub(super) const ID_SOUND_VOLUME: usize = 1016;
pub(super) const ID_OPEN_DICTIONARY: usize = 1017;
pub(super) const ID_DIAGNOSTICS: usize = 1018;
pub(super) const ID_ABOUT: usize = 1019;
pub(super) const ID_FINISH: usize = 1020;
pub(super) const ID_CANDIDATE_ZOOM_DECREASE: usize = 1021;
pub(super) const ID_CANDIDATE_ZOOM_PERCENT: usize = 1022;
pub(super) const ID_CANDIDATE_ZOOM_INCREASE: usize = 1023;
pub(super) const ID_CANDIDATE_MAX_WIDTH: usize = 1024;

const STATIC_STYLE_CENTER: u32 = 0x0001;
const STATIC_STYLE_CENTER_IMAGE: u32 = 0x0200;

pub(super) const BN_CLICKED: usize = 0;
pub(super) const CBN_SELCHANGE: usize = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CloseAction {
    Hide,
    Exit,
}

pub(super) fn close_action(tray_available: bool, explicit_exit: bool) -> CloseAction {
    if explicit_exit || !tray_available {
        CloseAction::Exit
    } else {
        CloseAction::Hide
    }
}

pub(super) struct WorkArea {
    pub(super) left: i32,
    pub(super) top: i32,
    pub(super) right: i32,
    pub(super) bottom: i32,
}

pub(super) struct WindowPlacement {
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) width: i32,
    pub(super) height: i32,
}

const BASE_WINDOW_WIDTH: i32 = 840;
const BASE_WINDOW_HEIGHT: i32 = 480;
const BASE_CLIENT_WIDTH: i32 = 824;
const BASE_CLIENT_HEIGHT: i32 = 440;
const WORK_AREA_MARGIN: i32 = 24;

struct ControlFont {
    handle: HFONT,
    owned: bool,
}

impl ControlFont {
    fn system_message_font(bold: bool) -> Self {
        let mut metrics = unsafe { std::mem::zeroed::<NONCLIENTMETRICSW>() };
        metrics.cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
        let loaded = unsafe {
            SystemParametersInfoW(
                SPI_GETNONCLIENTMETRICS,
                metrics.cbSize,
                (&mut metrics as *mut NONCLIENTMETRICSW).cast(),
                0,
            ) != 0
        };
        if loaded {
            if bold {
                metrics.lfMessageFont.lfWeight = 600;
            }
            let handle = unsafe { CreateFontIndirectW(&metrics.lfMessageFont) };
            if handle != 0 {
                return Self {
                    handle,
                    owned: true,
                };
            }
        }
        Self::stock()
    }

    fn stock() -> Self {
        Self {
            handle: unsafe { GetStockObject(DEFAULT_GUI_FONT) as HFONT },
            owned: false,
        }
    }
}

impl Drop for ControlFont {
    fn drop(&mut self) {
        if self.owned && self.handle != 0 {
            unsafe { DeleteObject(self.handle) };
        }
    }
}

pub(super) fn placement(area: WorkArea) -> WindowPlacement {
    let work_width = (area.right - area.left).max(1);
    let work_height = (area.bottom - area.top).max(1);
    let width = BASE_WINDOW_WIDTH.min((work_width - WORK_AREA_MARGIN).max(1));
    let height = BASE_WINDOW_HEIGHT.min((work_height - WORK_AREA_MARGIN).max(1));
    WindowPlacement {
        x: area.left + (work_width - width) / 2,
        y: area.top + (work_height - height) / 2,
        width,
        height,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct View {
    enabled: bool,
    mode: Mode,
    mixed_input: bool,
    compatibility_input: bool,
    compatibility_active: bool,
    game_mode: bool,
    startup_mode: Mode,
    output_script: OutputScript,
    character_width: CharacterWidth,
    mode_switch: ModeSwitchShortcut,
    allow_width_switch: bool,
    show_short_code: bool,
    show_pronunciation: bool,
    candidate_width: i32,
    candidate_zoom_steps: i32,
    candidate_opacity_percent: i32,
    typing_sound_enabled: bool,
    typing_sound_volume_percent: i32,
    diagnostics: super::tray::RecordingState,
}

impl View {
    fn from_runtime(runtime: &Runtime) -> Self {
        Self {
            enabled: runtime.engine.enabled(),
            mode: runtime.engine.mode(),
            mixed_input: runtime.engine.mixed_input(),
            compatibility_input: runtime.compatibility_input,
            compatibility_active: super::super::input::compatibility::is_enabled(),
            game_mode: runtime.game_mode,
            startup_mode: runtime.startup_mode,
            output_script: runtime.engine.output_script(),
            character_width: runtime.character_width,
            mode_switch: runtime.mode_switch,
            allow_width_switch: runtime.allow_width_switch,
            show_short_code: runtime.display_options.show_short_code,
            show_pronunciation: runtime.display_options.show_pronunciation,
            candidate_width: runtime.candidate_width,
            candidate_zoom_steps: runtime.candidate_zoom_steps,
            candidate_opacity_percent: runtime.candidate_opacity_percent,
            typing_sound_enabled: runtime.typing_sound_enabled,
            typing_sound_volume_percent: runtime.typing_sound_volume_percent,
            diagnostics: super::diagnostic_controls::recording_state(runtime),
        }
    }

    fn compatibility_status(self) -> String {
        compatibility::status_label(
            self.compatibility_input,
            self.enabled,
            self.compatibility_active,
        )
    }
}

#[derive(Default)]
pub(super) struct Refresh {
    checks: Vec<(HWND, bool)>,
    combos: Vec<(HWND, i32)>,
    enabled_controls: Vec<(HWND, bool)>,
    focus_fallbacks: Vec<(HWND, HWND)>,
    candidate_zoom_label: Option<(HWND, String)>,
    compatibility_status: Option<(HWND, String)>,
    diagnostics_label: Option<(HWND, String)>,
}

impl Refresh {
    pub(super) fn apply(self) {
        for (control, checked) in self.checks {
            unsafe {
                SendMessageW(control, BM_SETCHECK, if checked { 1 } else { 0 }, 0);
            }
        }
        for (control, selection) in self.combos {
            unsafe { SendMessageW(control, CB_SETCURSEL, selection as usize, 0) };
        }
        for (control, enabled) in self.enabled_controls {
            if !enabled && unsafe { GetFocus() } == control {
                if let Some((_, fallback)) = self
                    .focus_fallbacks
                    .iter()
                    .find(|(disabled, _)| *disabled == control)
                {
                    unsafe { SetFocus(*fallback) };
                }
            }
            unsafe { EnableWindow(control, i32::from(enabled)) };
        }
        if let Some((control, label)) = self.candidate_zoom_label {
            unsafe { SetWindowTextW(control, wide(&label).as_ptr()) };
        }
        if let Some((control, status)) = self.compatibility_status {
            unsafe { SetWindowTextW(control, wide(&status).as_ptr()) };
        }
        if let Some((control, label)) = self.diagnostics_label {
            unsafe { SetWindowTextW(control, wide(&label).as_ptr()) };
        }
    }
}

pub(super) struct Window {
    pub(super) status_label: HWND,
    pub(super) compatibility_label: HWND,
    #[cfg(test)]
    tools_label: HWND,
    pub(super) enabled: HWND,
    pub(super) mode: HWND,
    pub(super) mixed_input: HWND,
    pub(super) mode_switch: HWND,
    pub(super) compatibility: HWND,
    game_mode: HWND,
    startup_mode: HWND,
    output_script: HWND,
    character_width: HWND,
    width_shortcut: HWND,
    short_code: HWND,
    pronunciation: HWND,
    candidate_zoom_decrease: HWND,
    candidate_zoom_percent: HWND,
    candidate_zoom_increase: HWND,
    candidate_max_width: HWND,
    candidate_opacity: HWND,
    sound_enabled: HWND,
    sound_volume: HWND,
    diagnostics: HWND,
    #[cfg(test)]
    _sections: [HWND; 3],
    _font: ControlFont,
    _heading_font: ControlFont,
    last_view: Option<View>,
}

impl Window {
    #[cfg(test)]
    pub(super) fn for_test() -> Self {
        Self {
            status_label: 0,
            compatibility_label: 0,
            #[cfg(test)]
            tools_label: 0,
            enabled: 0,
            mode: 0,
            mixed_input: 0,
            mode_switch: 0,
            compatibility: 0,
            game_mode: 0,
            startup_mode: 0,
            output_script: 0,
            character_width: 0,
            width_shortcut: 0,
            short_code: 0,
            pronunciation: 0,
            candidate_zoom_decrease: 0,
            candidate_zoom_percent: 0,
            candidate_zoom_increase: 0,
            candidate_max_width: 0,
            candidate_opacity: 0,
            sound_enabled: 0,
            sound_volume: 0,
            diagnostics: 0,
            #[cfg(test)]
            _sections: [0; 3],
            _font: ControlFont::stock(),
            _heading_font: ControlFont::stock(),
            last_view: None,
        }
    }

    pub(super) fn create(instance: HINSTANCE, parent: HWND) -> Option<Self> {
        let scale = client_scale(parent);
        let font = ControlFont::system_message_font(false);
        let heading_font = ControlFont::system_message_font(true);

        let mut sections = [0; 3];
        for (index, (text, x, y, width, height)) in [
            ("輸入設定", 16, 12, 388, 252),
            ("候選窗與打字音", 420, 12, 388, 252),
            ("目前狀態", 16, 304, 792, 90),
        ]
        .into_iter()
        .enumerate()
        {
            sections[index] = create_control(
                instance,
                parent,
                "BUTTON",
                text,
                WS_CHILD | WS_VISIBLE | BS_GROUPBOX as u32,
                x,
                y,
                width,
                height,
                0,
                scale,
                heading_font.handle,
            );
        }

        let _tools_label = create_control(
            instance,
            parent,
            "STATIC",
            "工具",
            WS_CHILD | WS_VISIBLE,
            28,
            270,
            68,
            24,
            0,
            scale,
            heading_font.handle,
        );

        let status_label = create_control(
            instance,
            parent,
            "STATIC",
            "",
            WS_CHILD | WS_VISIBLE,
            28,
            320,
            768,
            72,
            0,
            scale,
            font.handle,
        );

        let enabled = create_checkbox(
            instance,
            parent,
            "啟用 LiuFlow",
            ID_TOGGLE,
            28,
            34,
            140,
            scale,
            font.handle,
        );
        let game_mode = create_checkbox(
            instance,
            parent,
            "遊戲模式",
            ID_GAME_MODE,
            184,
            34,
            150,
            scale,
            font.handle,
        );
        create_label(
            instance,
            parent,
            "輸入模式",
            28,
            63,
            96,
            22,
            scale,
            font.handle,
        );
        let mode = create_combo(
            instance,
            parent,
            ID_INPUT_MODE,
            132,
            60,
            122,
            92,
            scale,
            font.handle,
        );
        let mixed_input = create_checkbox(
            instance,
            parent,
            "混合輸入",
            ID_MIXED_INPUT,
            258,
            62,
            140,
            scale,
            font.handle,
        );
        create_label(
            instance,
            parent,
            "下次啟動",
            28,
            96,
            96,
            22,
            scale,
            font.handle,
        );
        let startup_mode = create_combo(
            instance,
            parent,
            ID_STARTUP_MODE,
            132,
            92,
            120,
            92,
            scale,
            font.handle,
        );
        create_label(
            instance,
            parent,
            "輸出",
            254,
            96,
            58,
            22,
            scale,
            font.handle,
        );
        let output_script = create_combo(
            instance,
            parent,
            ID_OUTPUT_SCRIPT,
            316,
            92,
            80,
            92,
            scale,
            font.handle,
        );
        create_label(
            instance,
            parent,
            "輸入寬度",
            28,
            128,
            96,
            22,
            scale,
            font.handle,
        );
        let character_width = create_combo(
            instance,
            parent,
            ID_CHARACTER_WIDTH,
            132,
            124,
            74,
            92,
            scale,
            font.handle,
        );
        let width_shortcut = create_checkbox(
            instance,
            parent,
            "Shift+Space 切換",
            ID_WIDTH_SHORTCUT,
            216,
            126,
            176,
            scale,
            font.handle,
        );
        create_label(
            instance,
            parent,
            "模式快捷鍵",
            28,
            160,
            96,
            22,
            scale,
            font.handle,
        );
        let mode_switch = create_combo(
            instance,
            parent,
            ID_MODE_SHORTCUT,
            132,
            156,
            150,
            92,
            scale,
            font.handle,
        );

        let compatibility = create_checkbox(
            instance,
            parent,
            "相容輸入",
            ID_COMPATIBILITY,
            28,
            188,
            128,
            scale,
            font.handle,
        );
        let compatibility_label =
            create_label(instance, parent, "", 164, 186, 232, 70, scale, font.handle);

        let short_code = create_checkbox(
            instance,
            parent,
            "顯示短根",
            ID_SHORT_CODE,
            434,
            34,
            140,
            scale,
            font.handle,
        );
        let pronunciation = create_checkbox(
            instance,
            parent,
            "顯示注音提示",
            ID_PRONUNCIATION,
            602,
            34,
            180,
            scale,
            font.handle,
        );
        create_label(
            instance,
            parent,
            "候選窗縮放",
            434,
            63,
            154,
            22,
            scale,
            font.handle,
        );
        let candidate_zoom_decrease = create_button(
            instance,
            parent,
            "−縮小",
            ID_CANDIDATE_ZOOM_DECREASE,
            602,
            60,
            54,
            scale,
            font.handle,
        );
        let candidate_zoom_percent = create_centered_label(
            instance,
            parent,
            "100%",
            ID_CANDIDATE_ZOOM_PERCENT,
            660,
            60,
            46,
            32,
            scale,
            font.handle,
        );
        let candidate_zoom_increase = create_button(
            instance,
            parent,
            "＋放大",
            ID_CANDIDATE_ZOOM_INCREASE,
            710,
            60,
            58,
            scale,
            font.handle,
        );
        create_label(
            instance,
            parent,
            "最大寬度",
            434,
            98,
            154,
            22,
            scale,
            font.handle,
        );
        let candidate_max_width = create_combo(
            instance,
            parent,
            ID_CANDIDATE_MAX_WIDTH,
            602,
            96,
            168,
            92,
            scale,
            font.handle,
        );
        create_label(
            instance,
            parent,
            "候選窗不透明度",
            434,
            130,
            154,
            22,
            scale,
            font.handle,
        );
        let candidate_opacity = create_combo(
            instance,
            parent,
            ID_CANDIDATE_OPACITY,
            602,
            128,
            168,
            220,
            scale,
            font.handle,
        );
        create_label(
            instance,
            parent,
            "0% 完全透明；100% 完全不透明。",
            434,
            156,
            352,
            28,
            scale,
            font.handle,
        );

        let sound_enabled = create_checkbox(
            instance,
            parent,
            "啟用打字音",
            ID_SOUND_ENABLED,
            434,
            184,
            150,
            scale,
            font.handle,
        );
        create_label(
            instance,
            parent,
            "播放音量",
            434,
            218,
            154,
            22,
            scale,
            font.handle,
        );
        let sound_volume = create_combo(
            instance,
            parent,
            ID_SOUND_VOLUME,
            602,
            216,
            168,
            220,
            scale,
            font.handle,
        );

        let open_dictionary = create_button(
            instance,
            parent,
            "編輯自定詞庫",
            ID_OPEN_DICTIONARY,
            112,
            266,
            160,
            scale,
            font.handle,
        );
        let diagnostics = create_button(
            instance,
            parent,
            "開始診斷記錄",
            ID_DIAGNOSTICS,
            340,
            266,
            160,
            scale,
            font.handle,
        );
        let about = create_button(
            instance,
            parent,
            "關於 LiuFlow",
            ID_ABOUT,
            568,
            266,
            160,
            scale,
            font.handle,
        );

        let finish = create_button(
            instance,
            parent,
            "完成",
            ID_FINISH,
            628,
            400,
            84,
            scale,
            font.handle,
        );
        let exit = create_button(
            instance,
            parent,
            "退出",
            ID_EXIT,
            724,
            400,
            84,
            scale,
            font.handle,
        );

        if sections.contains(&0) {
            return None;
        }

        if [
            status_label,
            _tools_label,
            compatibility_label,
            enabled,
            game_mode,
            mode,
            mixed_input,
            compatibility,
            startup_mode,
            output_script,
            character_width,
            width_shortcut,
            mode_switch,
            short_code,
            pronunciation,
            candidate_zoom_decrease,
            candidate_zoom_percent,
            candidate_zoom_increase,
            candidate_max_width,
            candidate_opacity,
            sound_enabled,
            sound_volume,
            diagnostics,
            open_dictionary,
            about,
            finish,
            exit,
        ]
        .contains(&0)
        {
            return None;
        }

        if !fill_combo(mode, &MODE_ITEMS)
            || !fill_combo(startup_mode, &MODE_ITEMS)
            || !fill_combo(output_script, &SCRIPT_ITEMS)
            || !fill_combo(character_width, &WIDTH_ITEMS)
            || !fill_combo(mode_switch, &MODE_SWITCH_ITEMS)
            || !fill_combo(candidate_max_width, &CANDIDATE_WIDTH_ITEMS)
            || !fill_percent_combo(candidate_opacity)
            || !fill_percent_combo(sound_volume)
        {
            return None;
        }

        Some(Self {
            status_label,
            compatibility_label,
            #[cfg(test)]
            tools_label: _tools_label,
            enabled,
            mode,
            mixed_input,
            mode_switch,
            compatibility,
            game_mode,
            startup_mode,
            output_script,
            character_width,
            width_shortcut,
            short_code,
            pronunciation,
            candidate_zoom_decrease,
            candidate_zoom_percent,
            candidate_zoom_increase,
            candidate_max_width,
            candidate_opacity,
            sound_enabled,
            sound_volume,
            diagnostics,
            #[cfg(test)]
            _sections: sections,
            _font: font,
            _heading_font: heading_font,
            last_view: None,
        })
    }

    fn prepare_refresh(&mut self, view: View) -> Option<Refresh> {
        let previous = self.last_view.replace(view);
        let current = view;
        let changed = |was: Option<View>, get: fn(View) -> bool, now: bool| {
            was.map_or(true, |old| get(old) != now)
        };
        let mut refresh = Refresh::default();

        if changed(previous, |v| v.enabled, current.enabled) {
            refresh.checks.push((self.enabled, current.enabled));
        }
        if changed(previous, |v| v.game_mode, current.game_mode) {
            refresh.checks.push((self.game_mode, current.game_mode));
        }
        if changed(previous, |v| v.mixed_input, current.mixed_input) {
            refresh.checks.push((self.mixed_input, current.mixed_input));
        }
        if changed(
            previous,
            |v| v.compatibility_input,
            current.compatibility_input,
        ) {
            refresh
                .checks
                .push((self.compatibility, current.compatibility_input));
        }
        if changed(
            previous,
            |v| v.allow_width_switch,
            current.allow_width_switch,
        ) {
            refresh
                .checks
                .push((self.width_shortcut, current.allow_width_switch));
        }
        if changed(previous, |v| v.show_short_code, current.show_short_code) {
            refresh
                .checks
                .push((self.short_code, current.show_short_code));
        }
        if changed(
            previous,
            |v| v.show_pronunciation,
            current.show_pronunciation,
        ) {
            refresh
                .checks
                .push((self.pronunciation, current.show_pronunciation));
        }
        if changed(
            previous,
            |v| v.typing_sound_enabled,
            current.typing_sound_enabled,
        ) {
            refresh
                .checks
                .push((self.sound_enabled, current.typing_sound_enabled));
        }
        if previous.map_or(true, |old| old.enabled != current.enabled) {
            refresh
                .enabled_controls
                .push((self.game_mode, current.enabled));
        }
        if previous.map_or(true, |old| old.mode != current.mode) {
            refresh.combos.push((self.mode, mode_index(current.mode)));
        }
        if previous.map_or(true, |old| old.startup_mode != current.startup_mode) {
            refresh
                .combos
                .push((self.startup_mode, mode_index(current.startup_mode)));
        }
        if previous.map_or(true, |old| old.output_script != current.output_script) {
            refresh
                .combos
                .push((self.output_script, script_index(current.output_script)));
        }
        if previous.map_or(true, |old| old.character_width != current.character_width) {
            refresh
                .combos
                .push((self.character_width, width_index(current.character_width)));
        }
        if previous.map_or(true, |old| old.mode_switch != current.mode_switch) {
            refresh
                .combos
                .push((self.mode_switch, mode_switch_index(current.mode_switch)));
        }
        if previous.map_or(true, |old| old.candidate_width != current.candidate_width) {
            refresh.combos.push((
                self.candidate_max_width,
                candidate_width_index(current.candidate_width),
            ));
        }
        if previous.map_or(true, |old| {
            old.candidate_zoom_steps != current.candidate_zoom_steps
        }) {
            refresh.candidate_zoom_label = Some((
                self.candidate_zoom_percent,
                format!("{}%", current.candidate_zoom_steps * 10),
            ));
            refresh.enabled_controls.push((
                self.candidate_zoom_decrease,
                current.candidate_zoom_steps > super::candidate::MIN_ZOOM_STEPS,
            ));
            refresh.enabled_controls.push((
                self.candidate_zoom_increase,
                current.candidate_zoom_steps < super::candidate::MAX_ZOOM_STEPS,
            ));
            refresh
                .focus_fallbacks
                .push((self.candidate_zoom_decrease, self.candidate_zoom_increase));
            refresh
                .focus_fallbacks
                .push((self.candidate_zoom_increase, self.candidate_zoom_decrease));
        }
        if previous.map_or(true, |old| {
            old.candidate_opacity_percent != current.candidate_opacity_percent
        }) {
            refresh.combos.push((
                self.candidate_opacity,
                current.candidate_opacity_percent / 10,
            ));
        }
        if previous.map_or(true, |old| {
            old.typing_sound_volume_percent != current.typing_sound_volume_percent
        }) {
            refresh
                .combos
                .push((self.sound_volume, current.typing_sound_volume_percent / 10));
        }
        if previous.map_or(true, |old| {
            old.compatibility_input != current.compatibility_input
                || old.enabled != current.enabled
                || old.compatibility_active != current.compatibility_active
        }) {
            refresh.compatibility_status =
                Some((self.compatibility_label, current.compatibility_status()));
        }
        if previous.map_or(true, |old| old.diagnostics != current.diagnostics) {
            refresh.diagnostics_label = Some((
                self.diagnostics,
                diagnostics_label(current.diagnostics).to_owned(),
            ));
        }

        (!refresh.checks.is_empty()
            || !refresh.combos.is_empty()
            || !refresh.enabled_controls.is_empty()
            || refresh.candidate_zoom_label.is_some()
            || refresh.compatibility_status.is_some()
            || refresh.diagnostics_label.is_some())
        .then_some(refresh)
    }

    pub(super) fn invalidate_refresh(&mut self) {
        self.last_view = None;
    }
}

pub(super) fn prepare_refresh(runtime: &mut Runtime) -> Option<Refresh> {
    let view = View::from_runtime(runtime);
    runtime.settings_window.prepare_refresh(view)
}

pub(super) fn invalidate_refresh(runtime: &mut Runtime) {
    runtime.settings_window.invalidate_refresh();
}

fn diagnostics_label(state: super::tray::RecordingState) -> &'static str {
    use super::tray::RecordingState;
    match state {
        RecordingState::Off => "開始診斷記錄",
        RecordingState::Recording => "停止診斷記錄",
        RecordingState::Interrupted => "結束中斷的記錄",
    }
}

pub(super) fn action_for(
    id: usize,
    notification: usize,
    selection: Option<i32>,
) -> Option<UiCommand> {
    if notification == BN_CLICKED {
        return match id {
            ID_TOGGLE => Some(UiCommand::ToggleEnabled),
            ID_EXIT => Some(UiCommand::Exit),
            ID_MIXED_INPUT => Some(UiCommand::ToggleMixedInput),
            ID_COMPATIBILITY => Some(UiCommand::ToggleCompatibilityInput),
            ID_GAME_MODE => Some(UiCommand::ToggleGameMode),
            ID_WIDTH_SHORTCUT => Some(UiCommand::ToggleWidthShortcut),
            ID_SHORT_CODE => Some(UiCommand::ToggleShortCode),
            ID_PRONUNCIATION => Some(UiCommand::TogglePronunciation),
            ID_CANDIDATE_ZOOM_DECREASE => {
                Some(UiCommand::ChangeCandidateZoom(Command::DecreaseZoom))
            }
            ID_CANDIDATE_ZOOM_INCREASE => {
                Some(UiCommand::ChangeCandidateZoom(Command::IncreaseZoom))
            }
            ID_SOUND_ENABLED => Some(UiCommand::ToggleTypingSound),
            ID_OPEN_DICTIONARY => Some(UiCommand::OpenCustomDictionary),
            ID_DIAGNOSTICS => Some(UiCommand::ToggleDiagnostics),
            ID_ABOUT => Some(UiCommand::About),
            ID_FINISH => Some(UiCommand::Hide),
            _ => None,
        };
    }

    if notification != CBN_SELCHANGE {
        return None;
    }
    let index = selection?;
    match id {
        ID_INPUT_MODE => match index {
            0 => Some(UiCommand::SetInputMode(Mode::Chinese)),
            1 => Some(UiCommand::SetInputMode(Mode::English)),
            _ => None,
        },
        ID_MODE_SHORTCUT => match index {
            0 => Some(UiCommand::SetModeSwitchShortcut(
                ModeSwitchShortcut::ShiftTap,
            )),
            1 => Some(UiCommand::SetModeSwitchShortcut(
                ModeSwitchShortcut::CtrlSpace,
            )),
            _ => None,
        },
        ID_STARTUP_MODE => match index {
            0 => Some(UiCommand::SetStartupMode(Mode::Chinese)),
            1 => Some(UiCommand::SetStartupMode(Mode::English)),
            _ => None,
        },
        ID_OUTPUT_SCRIPT => match index {
            0 => Some(UiCommand::SetOutputScript(OutputScript::Traditional)),
            1 => Some(UiCommand::SetOutputScript(OutputScript::Simplified)),
            _ => None,
        },
        ID_CHARACTER_WIDTH => match index {
            0 => Some(UiCommand::SetCharacterWidth(CharacterWidth::Half)),
            1 => Some(UiCommand::SetCharacterWidth(CharacterWidth::Full)),
            _ => None,
        },
        ID_CANDIDATE_OPACITY => percent_selection(index).map(UiCommand::SetCandidateOpacity),
        ID_CANDIDATE_MAX_WIDTH => {
            candidate_width_selection(index).map(UiCommand::SetCandidateWidth)
        }
        ID_SOUND_VOLUME => percent_selection(index).map(UiCommand::SetTypingSoundVolume),
        _ => None,
    }
}

fn percent_selection(index: i32) -> Option<i32> {
    (0..=10).contains(&index).then_some(index * 10)
}

const MODE_ITEMS: [&str; 2] = ["中文", "英文"];
const SCRIPT_ITEMS: [&str; 2] = ["繁體", "簡體"];
const WIDTH_ITEMS: [&str; 2] = ["半形", "全形"];
const MODE_SWITCH_ITEMS: [&str; 2] = ["短按 Shift", "Ctrl+Space"];
const CANDIDATE_WIDTH_ITEMS: [&str; 3] = ["窄", "標準", "寬"];

fn candidate_width_selection(index: i32) -> Option<i32> {
    match index {
        0 => Some(super::candidate::SHORT_POPUP_WIDTH),
        1 => Some(super::candidate::DEFAULT_POPUP_WIDTH),
        2 => Some(super::candidate::LONG_POPUP_WIDTH),
        _ => None,
    }
}

fn candidate_width_index(width: i32) -> i32 {
    match width {
        super::candidate::SHORT_POPUP_WIDTH => 0,
        super::candidate::DEFAULT_POPUP_WIDTH => 1,
        super::candidate::LONG_POPUP_WIDTH => 2,
        _ => 1,
    }
}

#[cfg(test)]
pub(super) fn candidate_width_item(index: i32) -> Option<&'static str> {
    CANDIDATE_WIDTH_ITEMS
        .get(usize::try_from(index).ok()?)
        .copied()
}

#[cfg(test)]
pub(super) fn mode_item(index: i32) -> Option<&'static str> {
    MODE_ITEMS.get(usize::try_from(index).ok()?).copied()
}

#[cfg(test)]
pub(super) fn script_item(index: i32) -> Option<&'static str> {
    SCRIPT_ITEMS.get(usize::try_from(index).ok()?).copied()
}

#[cfg(test)]
pub(super) fn width_item(index: i32) -> Option<&'static str> {
    WIDTH_ITEMS.get(usize::try_from(index).ok()?).copied()
}

#[cfg(test)]
pub(super) fn mode_switch_item(index: i32) -> Option<&'static str> {
    MODE_SWITCH_ITEMS.get(usize::try_from(index).ok()?).copied()
}

fn mode_index(mode: Mode) -> i32 {
    match mode {
        Mode::Chinese => 0,
        Mode::English => 1,
    }
}

fn script_index(script: OutputScript) -> i32 {
    match script {
        OutputScript::Traditional => 0,
        OutputScript::Simplified => 1,
    }
}

fn width_index(width: CharacterWidth) -> i32 {
    match width {
        CharacterWidth::Half => 0,
        CharacterWidth::Full => 1,
    }
}

fn mode_switch_index(shortcut: ModeSwitchShortcut) -> i32 {
    match shortcut {
        ModeSwitchShortcut::ShiftTap => 0,
        ModeSwitchShortcut::CtrlSpace => 1,
    }
}

fn client_scale(parent: HWND) -> f32 {
    let mut rect = unsafe { std::mem::zeroed::<RECT>() };
    if unsafe { GetClientRect(parent, &mut rect) } == 0 {
        return 1.0;
    }
    let width_scale = rect.right as f32 / BASE_CLIENT_WIDTH as f32;
    let height_scale = rect.bottom as f32 / BASE_CLIENT_HEIGHT as f32;
    width_scale.min(height_scale).min(1.0).max(0.5)
}

#[allow(clippy::too_many_arguments)]
fn create_control(
    instance: HINSTANCE,
    parent: HWND,
    class: &str,
    text: &str,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    id: usize,
    scale: f32,
    font: isize,
) -> HWND {
    let class = wide(class);
    let text = wide(text);
    let handle = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            text.as_ptr(),
            style,
            scaled(x, scale),
            scaled(y, scale),
            scaled(width, scale),
            scaled(height, scale),
            parent,
            id as _,
            instance,
            null(),
        )
    };
    if handle != 0 {
        unsafe { SendMessageW(handle, WM_SETFONT, font as usize, 1) };
    }
    handle
}

fn create_checkbox(
    instance: HINSTANCE,
    parent: HWND,
    text: &str,
    id: usize,
    x: i32,
    y: i32,
    width: i32,
    scale: f32,
    font: isize,
) -> HWND {
    create_control(
        instance,
        parent,
        "BUTTON",
        text,
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        x,
        y,
        width,
        24,
        id,
        scale,
        font,
    )
}

fn create_combo(
    instance: HINSTANCE,
    parent: HWND,
    id: usize,
    x: i32,
    y: i32,
    width: i32,
    dropdown_height: i32,
    scale: f32,
    font: isize,
) -> HWND {
    create_control(
        instance,
        parent,
        "COMBOBOX",
        "",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32,
        x,
        y,
        width,
        dropdown_height,
        id,
        scale,
        font,
    )
}

fn create_button(
    instance: HINSTANCE,
    parent: HWND,
    text: &str,
    id: usize,
    x: i32,
    y: i32,
    width: i32,
    scale: f32,
    font: isize,
) -> HWND {
    create_control(
        instance,
        parent,
        "BUTTON",
        text,
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        x,
        y,
        width,
        32,
        id,
        scale,
        font,
    )
}

fn create_label(
    instance: HINSTANCE,
    parent: HWND,
    text: &str,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    scale: f32,
    font: isize,
) -> HWND {
    create_control(
        instance,
        parent,
        "STATIC",
        text,
        WS_CHILD | WS_VISIBLE,
        x,
        y,
        width,
        height,
        0,
        scale,
        font,
    )
}

fn create_centered_label(
    instance: HINSTANCE,
    parent: HWND,
    text: &str,
    id: usize,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    scale: f32,
    font: isize,
) -> HWND {
    create_control(
        instance,
        parent,
        "STATIC",
        text,
        WS_CHILD | WS_VISIBLE | STATIC_STYLE_CENTER | STATIC_STYLE_CENTER_IMAGE,
        x,
        y,
        width,
        height,
        id,
        scale,
        font,
    )
}

fn fill_combo(control: HWND, items: &[&str]) -> bool {
    items.iter().all(|item| {
        let text = wide(item);
        unsafe {
            SendMessageW(control, CB_ADDSTRING, 0, text.as_ptr() as LPARAM) != CB_ERR as isize
        }
    })
}

fn fill_percent_combo(control: HWND) -> bool {
    (0..=100)
        .step_by(10)
        .map(|percent| format!("{percent}%"))
        .all(|item| {
            let text = wide(&item);
            unsafe {
                SendMessageW(control, CB_ADDSTRING, 0, text.as_ptr() as LPARAM) != CB_ERR as isize
            }
        })
}

fn scaled(value: i32, scale: f32) -> i32 {
    (value as f32 * scale).round() as i32
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
