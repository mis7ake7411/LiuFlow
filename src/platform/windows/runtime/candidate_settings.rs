use windows_sys::Win32::Foundation::HWND;

use super::{Command, Runtime, Settings, candidate};

pub(super) fn apply_startup_preferences(runtime: &mut Runtime, settings: &Settings) -> i32 {
    runtime.candidate_width = settings.candidate_width;
    runtime.candidate_zoom_preference_steps = settings.candidate_zoom_steps;
    runtime.candidate_opacity_percent = settings.candidate_opacity_percent;
    settings.candidate_zoom_steps
}

pub(super) fn apply_startup_visual_settings(requested_zoom_steps: i32) {
    super::RUNTIME.with(|state| {
        if let Some(runtime) = state.borrow_mut().as_mut() {
            let percent = runtime.candidate_opacity_percent;
            apply_opacity(runtime, percent, candidate::set_opacity);
        }
    });

    let zoom_applied = super::RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        state
            .as_mut()
            .is_some_and(|runtime| candidate::set_zoom(runtime, requested_zoom_steps).is_ok())
    });
    if !zoom_applied {
        super::RUNTIME.with(|state| {
            if let Some(runtime) = state.borrow_mut().as_mut() {
                runtime.status =
                    "無法套用設定的候選視窗縮放；本次使用預設縮放，設定值仍保留。".to_owned();
                super::append_current_initialization_warning(runtime);
            }
        });
    }
}

pub(super) fn apply_opacity(
    runtime: &mut Runtime,
    percent: i32,
    apply: impl FnOnce(HWND, i32) -> Result<(), String>,
) -> bool {
    if runtime.candidate_applied_opacity_percent == Some(percent) {
        return true;
    }

    match apply(runtime.candidate_window, percent) {
        Ok(()) => {
            runtime.candidate_opacity_percent = percent;
            runtime.candidate_applied_opacity_percent = Some(percent);
            runtime.candidate_opacity_warning = None;
            true
        }
        Err(error) => {
            runtime.candidate_applied_opacity_percent = None;
            runtime.candidate_opacity_warning = Some(format!(
                "候選視窗不透明度套用失敗：{error}；目前候選窗透明度可能無法確認。"
            ));
            false
        }
    }
}

pub(super) fn select_opacity(
    runtime: &mut Runtime,
    percent: i32,
    apply: impl FnOnce(HWND, i32) -> Result<(), String>,
) -> bool {
    if !apply_opacity(runtime, percent, apply) {
        return false;
    }
    runtime.status = format!("候選視窗不透明度已設為 {percent}%。");
    super::persist_preferences(runtime);
    true
}

pub(super) fn set_width_and_persist(runtime: &mut Runtime, width: i32) -> bool {
    let changed = width != runtime.candidate_width;
    runtime.candidate_width = width;
    runtime.status = format!("候選窗最大寬度已設為 {width} px（以 100% 縮放計）。");
    if changed {
        super::persist_preferences(runtime);
    }
    changed
}

pub(super) fn adjust_zoom_and_persist(
    runtime: &mut Runtime,
    command: Command,
    set_zoom: impl FnOnce(&mut Runtime, i32) -> Result<(), ()>,
) -> bool {
    let current = runtime.candidate_zoom_steps;
    let Some(next) = candidate::zoom_steps_after_command(current, command) else {
        return false;
    };
    if next == current {
        let bound = if command == Command::IncreaseZoom {
            candidate::MAX_ZOOM_STEPS * 10
        } else {
            candidate::MIN_ZOOM_STEPS * 10
        };
        runtime.status = format!("候選視窗縮放已達 {bound}% 邊界。");
        false
    } else if set_zoom(runtime, next).is_ok() {
        runtime.candidate_zoom_preference_steps = runtime.candidate_zoom_steps;
        runtime.status = format!(
            "候選視窗縮放已設為 {}%。",
            runtime.candidate_zoom_steps * 10
        );
        super::persist_preferences(runtime);
        true
    } else {
        runtime.status = "候選視窗字型建立失敗，縮放維持原設定。".to_owned();
        false
    }
}
