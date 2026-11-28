use super::*;
use windows_sys::Win32::Foundation::{BOOL, HMODULE};
use windows_sys::Win32::Media::Audio::{
    SND_ASYNC, SND_FILENAME, SND_MEMORY, SND_NODEFAULT, SND_SYNC, SND_SYSTEM,
};
use windows_sys::core::PCWSTR;

fn pcm_samples(wave: &[u8]) -> Vec<i16> {
    wave[44..]
        .chunks_exact(2)
        .map(|bytes| i16::from_le_bytes([bytes[0], bytes[1]]))
        .collect()
}

fn max_abs(samples: &[i16]) -> i32 {
    samples
        .iter()
        .map(|sample| i32::from(*sample).abs())
        .max()
        .unwrap_or_default()
}

#[test]
fn queue_suppresses_repeats_until_key_up_then_accepts_again() {
    let mut queue = KeySoundQueue::default();

    assert!(queue.observe_key(65, true, true, 30));
    assert!(queue.take_requested());
    assert!(!queue.observe_key(65, true, true, 30));
    assert!(!queue.observe_key(65, false, true, 30));
    assert!(queue.observe_key(65, true, true, 30));
}

#[test]
fn queue_merges_mixed_keys_into_one_pending_notification() {
    let mut queue = KeySoundQueue::default();

    assert!(queue.observe_key(65, true, true, 30));
    assert!(!queue.observe_key(66, true, true, 30));
    assert!(queue.take_requested());
    assert!(!queue.take_requested());
}

#[test]
fn cancel_keeps_pending_notification_and_held_key_state() {
    let mut queue = KeySoundQueue::default();

    assert!(queue.observe_key(65, true, true, 30));
    queue.cancel_requested();

    assert!(!queue.observe_key(65, true, true, 30));
    assert!(!queue.take_requested());
    assert!(!queue.observe_key(65, true, true, 30));
    assert!(!queue.observe_key(65, false, true, 30));
    assert!(queue.observe_key(65, true, true, 30));
}

#[test]
fn pending_notification_after_cancel_can_serve_a_new_key() {
    let mut queue = KeySoundQueue::default();

    assert!(queue.observe_key(65, true, true, 30));
    queue.cancel_requested();

    assert!(!queue.observe_key(66, true, true, 30));
    assert!(queue.take_requested());
    assert!(!queue.take_requested());
}

#[test]
fn notification_failure_clears_request_and_allows_retry() {
    let mut queue = KeySoundQueue::default();

    assert!(queue.observe_key(65, true, true, 30));
    queue.notification_failed();

    assert!(queue.observe_key(66, true, true, 30));
    assert!(queue.take_requested());
    assert!(!queue.observe_key(65, true, true, 30));
}

#[test]
fn disabled_silent_and_out_of_range_keys_do_not_request_sound() {
    let mut queue = KeySoundQueue::default();

    assert!(!queue.observe_key(65, true, false, 30));
    assert!(!queue.observe_key(65, true, true, 30));
    assert!(!queue.observe_key(65, false, true, 30));
    assert!(!queue.observe_key(65, true, true, 0));
    assert!(!queue.observe_key(65, true, true, 30));
    assert!(!queue.observe_key(65, false, false, 0));
    assert!(!queue.observe_key(256, true, true, 30));
    assert!(!queue.observe_key(usize::MAX, false, true, 30));
    assert!(!queue.take_requested());
}

#[test]
fn reset_keys_clears_down_and_request_but_old_notification_does_not_play() {
    let mut queue = KeySoundQueue::default();

    assert!(queue.observe_key(65, true, true, 30));
    queue.reset_keys();

    assert!(!queue.take_requested());
    assert!(queue.observe_key(65, true, true, 30));
}

#[test]
fn reset_keeps_pending_notification_to_serve_a_new_key() {
    let mut queue = KeySoundQueue::default();

    assert!(queue.observe_key(65, true, true, 30));
    queue.reset_keys();

    assert!(!queue.observe_key(65, true, true, 30));
    assert!(queue.take_requested());
}

#[test]
fn waveform_has_a_valid_short_mono_pcm16_wave_header() {
    let wave = build_wave(100);
    let data_len = u32::from_le_bytes(wave[40..44].try_into().unwrap());

    assert_eq!(&wave[0..4], b"RIFF");
    assert_eq!(
        u32::from_le_bytes(wave[4..8].try_into().unwrap()),
        wave.len() as u32 - 8
    );
    assert_eq!(&wave[8..12], b"WAVE");
    assert_eq!(&wave[12..16], b"fmt ");
    assert_eq!(u32::from_le_bytes(wave[16..20].try_into().unwrap()), 16);
    assert_eq!(u16::from_le_bytes(wave[20..22].try_into().unwrap()), 1);
    assert_eq!(u16::from_le_bytes(wave[22..24].try_into().unwrap()), 1);
    assert_eq!(u32::from_le_bytes(wave[24..28].try_into().unwrap()), 22_050);
    assert_eq!(u32::from_le_bytes(wave[28..32].try_into().unwrap()), 44_100);
    assert_eq!(u16::from_le_bytes(wave[32..34].try_into().unwrap()), 2);
    assert_eq!(u16::from_le_bytes(wave[34..36].try_into().unwrap()), 16);
    assert_eq!(&wave[36..40], b"data");
    assert_eq!(data_len as usize, wave.len() - 44);
    assert!(data_len > 0);
    assert!(data_len as usize <= 22_050 * 2 / 10);
}

#[test]
fn waveforms_are_faded_and_every_nonzero_volume_has_a_signal() {
    let full_volume = build_wave(100);
    let full_samples = pcm_samples(&full_volume);
    assert_eq!(full_samples.first(), Some(&0));
    assert_eq!(full_samples.last(), Some(&0));

    let peak = max_abs(&full_samples);
    assert!(peak > 0);
    assert!(max_abs(&full_samples[..10]) < peak);
    assert!(max_abs(&full_samples[full_samples.len() - 10..]) < peak);

    for volume in 1..=100 {
        assert!(
            pcm_samples(&build_wave(volume))
                .iter()
                .any(|sample| *sample != 0),
            "volume {volume} must produce a signal"
        );
    }
    assert!(
        pcm_samples(&build_wave(0))
            .iter()
            .all(|sample| *sample == 0)
    );
}

#[test]
fn waveform_samples_scale_with_the_selected_volume() {
    let full = pcm_samples(&build_wave(100));
    let half = pcm_samples(&build_wave(50));
    let thirty = pcm_samples(&build_wave(30));

    assert_eq!(half.len(), full.len());
    for ((full_sample, half_sample), thirty_sample) in full.iter().zip(&half).zip(&thirty) {
        assert_eq!(*half_sample, (*full_sample as i32 * 50 / 100) as i16);
        assert_eq!(*thirty_sample, (*full_sample as i32 * 30 / 100) as i16);
    }
}

#[test]
fn cached_wave_buffers_keep_stable_pointers_across_volume_access() {
    let volume_30 = waveform_for_volume(30).unwrap();
    let pointer = volume_30.as_ptr();
    let original_bytes = volume_30.to_vec();

    let _volume_70 = waveform_for_volume(70).unwrap();
    let volume_30_again = waveform_for_volume(30).unwrap();

    assert_eq!(volume_30_again.as_ptr(), pointer);
    assert_eq!(volume_30_again, original_bytes);
}

#[test]
fn play_uses_only_memory_async_nodefault_flags_and_static_buffer() {
    let wave = waveform_for_volume(30).unwrap();
    let expected_pointer: PCWSTR = wave.as_ptr().cast();
    let mut calls = 0;

    assert!(
        play_with(30, |sound, module, flags| {
            calls += 1;
            assert_eq!(sound, expected_pointer);
            assert_eq!(module, 0 as HMODULE);
            assert_eq!(flags, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
            assert_eq!(flags & SND_FILENAME, 0);
            assert_eq!(flags & SND_SYSTEM, 0);
            assert_eq!(flags & SND_SYNC, 0);
            1 as BOOL
        })
        .is_ok()
    );

    assert_eq!(calls, 1);
    assert_eq!(wave.as_ptr().cast::<u16>(), expected_pointer);
    assert_eq!(&wave[..4], b"RIFF");
}

#[test]
fn play_zero_stops_without_passing_a_wave_buffer() {
    let mut calls = 0;

    assert!(
        play_with(0, |sound, module, flags| {
            calls += 1;
            assert!(sound.is_null());
            assert_eq!(module, 0 as HMODULE);
            assert_eq!(flags, 0);
            1 as BOOL
        })
        .is_ok()
    );

    assert_eq!(calls, 1);
}

#[test]
fn stop_uses_a_null_waveform_and_reports_native_failure() {
    assert!(
        stop_with(|sound, module, flags| {
            assert!(sound.is_null());
            assert_eq!(module, 0 as HMODULE);
            assert_eq!(flags, 0);
            1 as BOOL
        })
        .is_ok()
    );

    let error = stop_with(|_, _, _| 0 as BOOL).unwrap_err();
    assert!(error.contains("停止打字音失敗"));
    assert!(!error.contains("錯誤碼"));
}

#[test]
fn out_of_range_volume_is_rejected_without_calling_native_api() {
    for volume in [-1, 101] {
        let mut called = false;
        let error = play_with(volume, |_, _, _| {
            called = true;
            1 as BOOL
        })
        .unwrap_err();

        assert!(error.contains("音量"), "{error}");
        assert!(error.contains("0 到 100"), "{error}");
        assert!(!called);
    }
}

#[test]
fn native_play_failure_returns_chinese_reason_without_an_error_code() {
    let error = play_with(30, |_, _, _| 0 as BOOL).unwrap_err();

    assert!(error.contains("播放打字音失敗"));
    assert!(!error.contains("錯誤碼"));
}
