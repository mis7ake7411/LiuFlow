use std::time::Duration;

use liuflow::core::engine::Mode;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MessageBoxW,
};

use super::{RUNTIME, Runtime, refresh_window, wide};
use crate::platform::windows::{
    diagnostics::{Event, FinishReport, ModeState, Session},
    input::compatibility,
};

struct Notice {
    message: String,
    warning: bool,
}

pub(super) fn recording_state(runtime: &Runtime) -> super::tray::RecordingState {
    use super::tray::RecordingState;
    match &runtime.diagnostics {
        None => RecordingState::Off,
        Some(session) if session.is_accepting() => RecordingState::Recording,
        Some(_) => RecordingState::Interrupted,
    }
}

pub(super) fn toggle() {
    let notice = RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let runtime = state.as_mut()?;
        toggle_session(runtime).map(|notice| (runtime.main_window, notice))
    });
    refresh_window();
    if let Some((owner, notice)) = notice {
        let icon = if notice.warning {
            MB_ICONERROR
        } else {
            MB_ICONINFORMATION
        };
        unsafe {
            MessageBoxW(
                owner,
                wide(&notice.message).as_ptr(),
                wide("LiuFlow 診斷記錄").as_ptr(),
                MB_OK | icon,
            )
        };
    }
}

fn toggle_session(runtime: &mut Runtime) -> Option<Notice> {
    runtime.last_diagnostic_modes = None;
    if let Some(session) = runtime.diagnostics.take() {
        let notice = saved_notice(session.finish());
        runtime.status = notice.message.clone();
        return Some(notice);
    }
    let directory = runtime.executable_path.with_file_name("diagnostics");
    match Session::start(&directory) {
        Ok(session) => {
            runtime.status = format!("診斷記錄中。檔案位於 {}", session.path().display());
            runtime.diagnostics = Some(session);
            observe_modes(runtime);
            None
        }
        Err(error) => {
            let message = format!("無法建立診斷記錄。\n{}\n{error}", directory.display());
            runtime.status = message.clone();
            Some(Notice {
                message,
                warning: true,
            })
        }
    }
}

fn saved_notice(report: FinishReport) -> Notice {
    let mut warnings = Vec::new();
    if report.truncated {
        warnings.push(format!(
            "已達檔案容量上限，略過 {} 筆事件",
            report.size_discarded_events
        ));
    }
    if report.dropped_events != 0 {
        warnings.push(format!("忙碌時略過 {} 筆事件", report.dropped_events));
    }
    if !report.write_errors.is_empty() {
        warnings.push(format!(
            "檔案寫入錯誤（{:?}），有 {} 筆事件未寫入",
            report.write_errors, report.write_failed_events
        ));
    }
    if report.drain_timed_out {
        warnings.push("停止時寫入作業尚未完成".to_owned());
    }
    if report.worker_failed {
        warnings.push("記錄執行緒提早結束，事件可能不完整".to_owned());
    }
    let warning = !warnings.is_empty();
    let mut message = format!("診斷已停止。記錄檔位於\n{}", report.path.display());
    if warning {
        message.push('\n');
        message.push_str(&warnings.join("。"));
    }
    Notice { message, warning }
}

pub(super) fn observe_modes(runtime: &mut Runtime) {
    let Some(session) = runtime.diagnostics.as_ref() else {
        return;
    };
    let modes = [
        if runtime.engine.enabled() {
            ModeState::Enabled
        } else {
            ModeState::Disabled
        },
        match runtime.engine.mode() {
            Mode::Chinese => ModeState::Chinese,
            Mode::English => ModeState::English,
        },
        if runtime.game_mode {
            ModeState::Locked
        } else {
            ModeState::Unlocked
        },
        if !runtime.compatibility_input {
            ModeState::CompatibilityOff
        } else if compatibility::is_enabled() {
            ModeState::CompatibilityOn
        } else {
            ModeState::CompatibilityUnavailable
        },
    ];
    let previous = runtime.last_diagnostic_modes.replace(modes);
    for (index, mode) in modes.into_iter().enumerate() {
        if previous.is_none_or(|last| last[index] != mode) {
            session.observe(Event::Mode(mode), None, None, Duration::ZERO);
        }
    }
}

#[cfg(test)]
mod tests;
