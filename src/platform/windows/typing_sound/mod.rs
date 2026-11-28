use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{BOOL, HMODULE};
use windows_sys::Win32::Media::Audio::{
    PlaySoundW, SND_ASYNC, SND_FLAGS, SND_MEMORY, SND_NODEFAULT,
};
use windows_sys::core::PCWSTR;

const SAMPLE_RATE: u32 = 22_050;
const DURATION_MILLISECONDS: usize = 20;
const BASE_AMPLITUDE: f64 = 12_000.0;
const BASE_FREQUENCY_HZ: f64 = 1_800.0;

static WAVEFORMS: OnceLock<Vec<Box<[u8]>>> = OnceLock::new();

pub(super) struct KeySoundQueue {
    keys_down: [bool; 256],
    notification_pending: bool,
    requested: bool,
}

impl Default for KeySoundQueue {
    fn default() -> Self {
        Self {
            keys_down: [false; 256],
            notification_pending: false,
            requested: false,
        }
    }
}

impl KeySoundQueue {
    pub(super) fn observe_key(
        &mut self,
        vk: usize,
        is_down: bool,
        enabled: bool,
        volume: i32,
    ) -> bool {
        let Some(key_down) = self.keys_down.get_mut(vk) else {
            return false;
        };

        if !is_down {
            *key_down = false;
            return false;
        }
        if *key_down {
            return false;
        }

        *key_down = true;
        if !enabled || volume <= 0 {
            return false;
        }

        self.requested = true;
        if self.notification_pending {
            return false;
        }

        self.notification_pending = true;
        true
    }

    pub(super) fn notification_failed(&mut self) {
        self.notification_pending = false;
        self.requested = false;
    }

    pub(super) fn take_requested(&mut self) -> bool {
        self.notification_pending = false;
        std::mem::take(&mut self.requested)
    }

    pub(super) fn cancel_requested(&mut self) {
        self.requested = false;
    }

    pub(super) fn reset_keys(&mut self) {
        self.keys_down = [false; 256];
        self.requested = false;
    }
}

pub(super) fn play(volume: i32) -> Result<(), String> {
    play_with(volume, |sound, module, flags| unsafe {
        PlaySoundW(sound, module, flags)
    })
}

pub(super) fn stop() -> Result<(), String> {
    stop_with(|sound, module, flags| unsafe { PlaySoundW(sound, module, flags) })
}

fn play_with(
    volume: i32,
    mut play_sound: impl FnMut(PCWSTR, HMODULE, SND_FLAGS) -> BOOL,
) -> Result<(), String> {
    validate_volume(volume)?;
    if volume == 0 {
        return stop_with(play_sound);
    }

    let waveform = waveform_for_volume(volume)?;
    let flags = SND_MEMORY | SND_ASYNC | SND_NODEFAULT;
    if play_sound(waveform.as_ptr().cast(), 0, flags) != 0 {
        Ok(())
    } else {
        Err("播放打字音失敗（系統未接受請求）".to_owned())
    }
}

fn stop_with(mut play_sound: impl FnMut(PCWSTR, HMODULE, SND_FLAGS) -> BOOL) -> Result<(), String> {
    if play_sound(std::ptr::null(), 0, 0) != 0 {
        Ok(())
    } else {
        Err("停止打字音失敗（系統未接受請求）".to_owned())
    }
}

fn validate_volume(volume: i32) -> Result<(), String> {
    if !(0..=100).contains(&volume) {
        return Err(format!("打字音音量必須介於 0 到 100，收到 {volume}"));
    }
    Ok(())
}

fn build_wave(volume: i32) -> Vec<u8> {
    let sample_count = SAMPLE_RATE as usize * DURATION_MILLISECONDS / 1_000;
    let attack_samples = (SAMPLE_RATE / 1_000).max(1) as usize;
    let release_samples = (SAMPLE_RATE * 4 / 1_000).max(1) as usize;
    let mut samples = Vec::with_capacity(sample_count);

    for index in 0..sample_count {
        let attack = (index as f64 / attack_samples as f64).min(1.0);
        let release = ((sample_count - 1 - index) as f64 / release_samples as f64).min(1.0);
        let envelope = attack.min(release);
        let phase = std::f64::consts::TAU * BASE_FREQUENCY_HZ * index as f64 / SAMPLE_RATE as f64;
        let tone = phase.sin() * 0.75 + (phase * 2.0).sin() * 0.25;
        let base_sample = (tone * envelope * BASE_AMPLITUDE).round() as i16;
        let sample = (i32::from(base_sample) * volume / 100) as i16;
        samples.push(sample);
    }

    let data_length = (samples.len() * std::mem::size_of::<i16>()) as u32;
    let mut wave = Vec::with_capacity(44 + data_length as usize);
    wave.extend_from_slice(b"RIFF");
    wave.extend_from_slice(&(36 + data_length).to_le_bytes());
    wave.extend_from_slice(b"WAVE");
    wave.extend_from_slice(b"fmt ");
    wave.extend_from_slice(&16_u32.to_le_bytes());
    wave.extend_from_slice(&1_u16.to_le_bytes());
    wave.extend_from_slice(&1_u16.to_le_bytes());
    wave.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wave.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    wave.extend_from_slice(&2_u16.to_le_bytes());
    wave.extend_from_slice(&16_u16.to_le_bytes());
    wave.extend_from_slice(b"data");
    wave.extend_from_slice(&data_length.to_le_bytes());
    for sample in samples {
        wave.extend_from_slice(&sample.to_le_bytes());
    }
    wave
}

fn waveform_for_volume(volume: i32) -> Result<&'static [u8], String> {
    validate_volume(volume)?;
    let waveforms = WAVEFORMS.get_or_init(|| {
        (0..=100)
            .map(|volume| build_wave(volume).into_boxed_slice())
            .collect()
    });
    Ok(waveforms[volume as usize].as_ref())
}

#[cfg(test)]
mod tests;
