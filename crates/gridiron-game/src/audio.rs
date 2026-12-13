//! Zero-`-devel`-header stadium & weather audio engine (inspired by `/home/matt/src/mmorpg/native/crates/mmorpg-audio`).
//!
//! - **Linux:** Dynamically `dlopen`s `libpulse-simple.so.0` (PipeWire/PulseAudio) via `libloading`
//!   with runtime fallback to `libasound.so.2`, and silent fallback in headless/CI tests.
//! - **Windows:** Uses `winmm` double-buffered playback with zero extra crates.
//! - **Synthesis & Mixing:** 48 kHz stereo software mixer with soft `tanh` limiter, live stadium crowd
//!   roar, rain/wind/snow weather beds, lightning-synced thunder, referee whistle, kicks, and pad hits!

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};

use bevy::prelude::*;
use gridiron_core::*;

use crate::ball::{PlayDeadMessage, ThrowBallMessage};
use crate::kicking::KickBallMessage;
use crate::officiating::PenaltyFlagThrownMessage;
use crate::player::PlayPhase;
use crate::player::ragdoll::ActivateRagdollMessage;
use crate::settings::GameSettings;
use crate::weather::{LightningFlashMessage, WorldWeatherState};

const SAMPLE_RATE: u32 = 48_000;
const CHANNELS: u16 = 2;
#[cfg(any(target_os = "linux", target_os = "windows"))]
const CHUNK_FRAMES: usize = 480;

pub struct GridironAudioPlugin;

impl Plugin for GridironAudioPlugin {
    fn build(&self, app: &mut App) {
        let engine = AudioEngine::new();
        app.insert_resource(engine).add_systems(
            Update,
            (
                handle_audio_hotkeys,
                update_audio_ambience_and_events,
            ),
        );
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioBackendKind {
    PulseAudio,
    Alsa,
    WinMm,
    Silent,
}

#[derive(Clone, Copy)]
enum SfxKind {
    Whistle,
    KickThump,
    ThrowWhoosh,
    PadHit { intensity: f32 },
    Thunder { intensity: f32 },
    CrowdCheer { intensity: f32 },
}

struct ActiveVoice {
    kind: SfxKind,
    age: f32,
    duration: f32,
    delay: f32,
    pan: f32, // -1..+1
    seed: u32,
    lp_state: f32,
    lp_state2: f32,
}

struct MixerState {
    muted: bool,
    master_vol: f32,
    crowd_vol: f32,
    sfx_vol: f32,
    weather_vol: f32,
    // Target & smoothed ambience gains (800 ms ramps like mmorpg AmbienceController)
    crowd_target: f32,
    crowd_gain: f32,
    crowd_excitement_target: f32,
    crowd_excitement: f32,
    rain_target: f32,
    rain_gain: f32,
    wind_target: f32,
    wind_gain: f32,
    snow_target: f32,
    snow_gain: f32,
    // Continuous noise generator states (stereo uncorrelated xorshift + 1-pole filters)
    rng_l: u32,
    rng_r: u32,
    crowd_lp_l: f32,
    crowd_lp_r: f32,
    crowd_hp_l: f32,
    crowd_hp_r: f32,
    rain_lp_l: f32,
    rain_lp_r: f32,
    wind_lp_l: f32,
    wind_lp_r: f32,
    wind_lfo_phase: f32,
    voices: Vec<ActiveVoice>,
    voice_seq: u32,
}

impl Default for MixerState {
    fn default() -> Self {
        Self {
            muted: false,
            master_vol: 0.72,
            crowd_vol: 1.0,
            sfx_vol: 1.0,
            weather_vol: 1.0,
            crowd_target: 0.22,
            crowd_gain: 0.0,
            crowd_excitement_target: 0.15,
            crowd_excitement: 0.15,
            rain_target: 0.0,
            rain_gain: 0.0,
            wind_target: 0.05,
            wind_gain: 0.0,
            snow_target: 0.0,
            snow_gain: 0.0,
            rng_l: 0x1234_5678,
            rng_r: 0x9E37_79B9,
            crowd_lp_l: 0.0,
            crowd_lp_r: 0.0,
            crowd_hp_l: 0.0,
            crowd_hp_r: 0.0,
            rain_lp_l: 0.0,
            rain_lp_r: 0.0,
            wind_lp_l: 0.0,
            wind_lp_r: 0.0,
            wind_lfo_phase: 0.0,
            voices: Vec::with_capacity(48),
            voice_seq: 1,
        }
    }
}

#[inline]
fn next_noise(state: &mut u32) -> f32 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    (x as i32 as f32) / (i32::MAX as f32)
}

impl MixerState {
    fn push_voice(&mut self, kind: SfxKind, duration: f32, delay: f32, pan: f32) {
        if self.voices.len() >= 48 {
            self.voices.remove(0);
        }
        self.voice_seq = self.voice_seq.wrapping_add(1);
        let seed = self.voice_seq.wrapping_mul(747796405).wrapping_add(2891336453) | 1;
        self.voices.push(ActiveVoice {
            kind,
            age: 0.0,
            duration,
            delay,
            pan: pan.clamp(-0.9, 0.9),
            seed,
            lp_state: 0.0,
            lp_state2: 0.0,
        });
    }

    fn mix_stereo(&mut self, out: &mut [f32]) {
        if self.muted {
            out.fill(0.0);
            return;
        }
        let dt = 1.0 / SAMPLE_RATE as f32;
        let ramp = (dt / 0.80).min(1.0); // Smooth 800 ms ambience crossfades!

        for frame in out.as_chunks_mut::<2>().0 {
            self.crowd_gain += (self.crowd_target - self.crowd_gain) * ramp;
            self.crowd_excitement += (self.crowd_excitement_target - self.crowd_excitement) * (dt / 0.45);
            self.crowd_excitement_target = (self.crowd_excitement_target - dt * 0.16).max(0.12);
            self.rain_gain += (self.rain_target - self.rain_gain) * ramp;
            self.wind_gain += (self.wind_target - self.wind_gain) * ramp;
            self.snow_gain += (self.snow_target - self.snow_gain) * ramp;

            let nl = next_noise(&mut self.rng_l);
            let nr = next_noise(&mut self.rng_r);

            let mut l = 0.0_f32;
            let mut r = 0.0_f32;

            // 1. Stadium Crowd Bed (warm band-passed murmur that swells on excitement!)
            if self.crowd_gain > 0.001 && self.crowd_vol > 0.001 {
                let cutoff = 0.045 + self.crowd_excitement * 0.085;
                self.crowd_lp_l += (nl - self.crowd_lp_l) * cutoff;
                self.crowd_lp_r += (nr - self.crowd_lp_r) * cutoff;
                self.crowd_hp_l += (self.crowd_lp_l - self.crowd_hp_l) * 0.008;
                self.crowd_hp_r += (self.crowd_lp_r - self.crowd_hp_r) * 0.008;
                let cl = self.crowd_lp_l - self.crowd_hp_l;
                let cr = self.crowd_lp_r - self.crowd_hp_r;
                let g = self.crowd_gain * self.crowd_vol * (0.45 + self.crowd_excitement * 1.15);
                l += cl * g;
                r += cr * g;
            }

            // 2. Rain Bed (crisp high-mid stereo patter + hiss)
            if self.rain_gain > 0.001 && self.weather_vol > 0.001 {
                self.rain_lp_l += (nl - self.rain_lp_l) * 0.24;
                self.rain_lp_r += (nr - self.rain_lp_r) * 0.24;
                let rl = nl * 0.35 + self.rain_lp_l * 0.65;
                let rr = nr * 0.35 + self.rain_lp_r * 0.65;
                l += rl * self.rain_gain * self.weather_vol * 0.22;
                r += rr * self.rain_gain * self.weather_vol * 0.22;
            }

            // 3. Wind / Storm / Snow Howl Bed
            let eff_wind = self.wind_gain + self.snow_gain * 0.45;
            if eff_wind > 0.001 && self.weather_vol > 0.001 {
                self.wind_lfo_phase = (self.wind_lfo_phase + dt * 0.35) % std::f32::consts::TAU;
                let lfo = 0.5 + 0.5 * self.wind_lfo_phase.sin();
                let wc = 0.012 + lfo * 0.028;
                self.wind_lp_l += (nl - self.wind_lp_l) * wc;
                self.wind_lp_r += (nr - self.wind_lp_r) * wc;
                let g = eff_wind * self.weather_vol * (0.28 + lfo * 0.16);
                l += self.wind_lp_l * g;
                r += self.wind_lp_r * g;
            }

            // 4. Active One-Shot Voices
            let mut idx = 0;
            while idx < self.voices.len() {
                let v = &mut self.voices[idx];
                if v.delay > 0.0 {
                    v.delay -= dt;
                    idx += 1;
                    continue;
                }
                let t = v.age;
                v.age += dt;
                if t >= v.duration {
                    self.voices.swap_remove(idx);
                    continue;
                }

                let vn = next_noise(&mut v.seed);
                let sample = match v.kind {
                    SfxKind::Whistle => {
                        // Authentic pea-whistle: dual ~2.9 kHz tones amplitude-warbled at 34 Hz!
                        let env = (t / 0.015).min(1.0) * ((v.duration - t) / 0.06).min(1.0);
                        let pea = 0.72 + 0.28 * (t * 34.0 * std::f32::consts::TAU).sin();
                        let s1 = (t * 2840.0 * std::f32::consts::TAU).sin();
                        let s2 = (t * 3090.0 * std::f32::consts::TAU).sin();
                        (s1 * 0.55 + s2 * 0.35 + vn * 0.08) * pea * env * 0.24
                    }
                    SfxKind::KickThump => {
                        // Punchy leather football boom (135 Hz -> 52 Hz pitch drop + snap)
                        let env = (-t * 14.0).exp();
                        let freq = 52.0 + 88.0 * (-t * 22.0).exp();
                        let boom = (t * freq * std::f32::consts::TAU).sin() * env;
                        let snap = vn * (-t * 65.0).exp() * 0.55;
                        (boom * 0.85 + snap) * 0.65
                    }
                    SfxKind::ThrowWhoosh => {
                        let env = (t / 0.04).min(1.0) * ((v.duration - t) / 0.08).min(1.0);
                        v.lp_state += (vn - v.lp_state) * 0.16;
                        v.lp_state * env * 0.26
                    }
                    SfxKind::PadHit { intensity } => {
                        // Heavy chest thud + crisp polycarbonate shoulder-pad clack!
                        let thud_env = (-t * 18.0).exp();
                        let thud = (t * (68.0 + 55.0 * (-t * 28.0).exp()) * std::f32::consts::TAU)
                            .sin()
                            * thud_env;
                        v.lp_state += (vn - v.lp_state) * 0.32;
                        let clack = v.lp_state * (-t * 42.0).exp();
                        (thud * 0.65 + clack * 0.75) * intensity.clamp(0.3, 1.0) * 0.62
                    }
                    SfxKind::Thunder { intensity } => {
                        // Sharp lightning crack + deep 2.8 s rolling low-pass stereo thunder!
                        let crack = vn * (-t * 9.5).exp() * 0.55;
                        v.lp_state += (vn - v.lp_state) * 0.018;
                        v.lp_state2 += (v.lp_state - v.lp_state2) * 0.014;
                        let roll_env = (t / 0.12).min(1.0) * (-t * 0.85).exp();
                        let rumble_mod = 0.72 + 0.28 * (t * 4.3).sin();
                        (crack + v.lp_state2 * 3.8 * roll_env * rumble_mod) * intensity * 0.68
                    }
                    SfxKind::CrowdCheer { intensity } => {
                        let env = (t / 0.28).min(1.0) * ((v.duration - t) / 1.1).min(1.0);
                        v.lp_state += (vn - v.lp_state) * 0.12;
                        v.lp_state2 += (v.lp_state - v.lp_state2) * 0.015;
                        (v.lp_state - v.lp_state2) * env * intensity * 0.45
                    }
                };

                // Equal-power stereo panning with per-bus gain
                let bus_gain = match v.kind {
                    SfxKind::Whistle
                    | SfxKind::KickThump
                    | SfxKind::ThrowWhoosh
                    | SfxKind::PadHit { .. } => self.sfx_vol,
                    SfxKind::Thunder { .. } => self.weather_vol,
                    SfxKind::CrowdCheer { .. } => self.crowd_vol,
                };
                let sample = sample * bus_gain;
                let angle = (v.pan + 1.0) * std::f32::consts::FRAC_PI_4;
                l += sample * angle.cos();
                r += sample * angle.sin();
                idx += 1;
            }

            // Master volume + soft tanh limiter so simultaneous hits/thunder never clip!
            frame[0] = (l * self.master_vol).tanh();
            frame[1] = (r * self.master_vol).tanh();
        }
    }
}

#[derive(Resource)]
pub struct AudioEngine {
    mixer: Arc<Mutex<MixerState>>,
    running: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    #[allow(dead_code)]
    pub backend: AudioBackendKind,
    pub muted: bool,
    paused: bool,
    hit_cooldown: f32,
}

impl AudioEngine {
    pub fn new() -> Self {
        let mixer = Arc::new(Mutex::new(MixerState::default()));
        let running = Arc::new(AtomicBool::new(true));

        // Keep headless cargo unit tests completely silent & hardware-free
        if cfg!(test) {
            return Self {
                mixer,
                running,
                thread: None,
                backend: AudioBackendKind::Silent,
                muted: false,
                paused: false,
                hit_cooldown: 0.0,
            };
        }

        let state_bg = Arc::clone(&mixer);
        let run_bg = Arc::clone(&running);
        let (tx, rx) = mpsc::sync_channel::<Option<AudioBackendKind>>(1);

        let handle = thread::Builder::new()
            .name("gridiron-audio-out".to_string())
            .spawn(move || {
                run_platform_output(state_bg, run_bg, tx);
            })
            .ok();

        let (backend, thread) = match (handle, rx.recv().ok().flatten()) {
            (Some(h), Some(bk)) => {
                info!("Grid-Iron audio started ({bk:?} @ {SAMPLE_RATE} Hz)");
                (bk, Some(h))
            }
            (Some(h), None) => {
                running.store(false, Ordering::SeqCst);
                let _ = h.join();
                info!("Grid-Iron audio running in Silent mode (no OS audio sink)");
                (AudioBackendKind::Silent, None)
            }
            (None, _) => (AudioBackendKind::Silent, None),
        };

        Self {
            mixer,
            running,
            thread,
            backend,
            muted: false,
            paused: false,
            hit_cooldown: 0.0,
        }
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        if let Ok(mut m) = self.mixer.lock() {
            m.muted = self.muted || self.paused;
        }
    }

    pub fn toggle_mute(&mut self) {
        self.set_muted(!self.muted);
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if let Ok(mut m) = self.mixer.lock() {
            m.muted = self.muted || self.paused;
        }
    }

    pub fn master_volume(&self) -> f32 {
        self.mixer.lock().map(|m| m.master_vol).unwrap_or(0.75)
    }

    pub fn set_master_volume(&mut self, vol: f32) {
        if let Ok(mut m) = self.mixer.lock() {
            m.master_vol = vol.clamp(0.0, 1.0);
        }
    }

    pub fn set_channel_volumes(&mut self, crowd: f32, sfx: f32, weather: f32) {
        if let Ok(mut m) = self.mixer.lock() {
            m.crowd_vol = crowd.clamp(0.0, 1.0);
            m.sfx_vol = sfx.clamp(0.0, 1.0);
            m.weather_vol = weather.clamp(0.0, 1.0);
        }
    }

    #[cfg(test)]
    pub fn channel_volumes(&self) -> (f32, f32, f32) {
        self.mixer
            .lock()
            .map(|m| (m.crowd_vol, m.sfx_vol, m.weather_vol))
            .unwrap_or((1.0, 1.0, 1.0))
    }

    pub fn play_test_whistle(&mut self) {
        if let Ok(mut m) = self.mixer.lock() {
            m.push_voice(SfxKind::Whistle, 0.24, 0.0, 0.0);
        }
    }

    pub fn play_skill_whoosh(&mut self) {
        if let Ok(mut m) = self.mixer.lock() {
            m.push_voice(SfxKind::ThrowWhoosh, 0.24, 0.0, 0.0);
        }
    }

    pub fn play_heavy_hit(&mut self, intensity: f32) {
        if let Ok(mut m) = self.mixer.lock() {
            m.push_voice(
                SfxKind::PadHit {
                    intensity: intensity.clamp(0.6, 1.5),
                },
                0.32,
                0.0,
                0.0,
            );
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

fn handle_audio_hotkeys(
    keys: Res<ButtonInput<KeyCode>>,
    mut audio: ResMut<AudioEngine>,
    mut settings: Option<ResMut<GameSettings>>,
) {
    if keys.just_pressed(KeyCode::F8) {
        audio.toggle_mute();
        if let Some(ref mut s) = settings {
            s.muted = audio.muted;
        }
    }
}

fn update_audio_ambience_and_events(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    weather: Res<WorldWeatherState>,
    mut audio: ResMut<AudioEngine>,
    mut kick_reader: MessageReader<KickBallMessage>,
    mut throw_reader: MessageReader<ThrowBallMessage>,
    mut dead_reader: MessageReader<PlayDeadMessage>,
    mut ragdoll_reader: MessageReader<ActivateRagdollMessage>,
    mut flag_reader: MessageReader<PenaltyFlagThrownMessage>,
    mut lightning_reader: MessageReader<LightningFlashMessage>,
) {
    let dt = time.delta_secs();
    let audio_inner = audio.as_mut();
    audio_inner.hit_cooldown = (audio_inner.hit_cooldown - dt).max(0.0);

    let Ok(mut m) = audio_inner.mixer.lock() else {
        return;
    };

    // Update continuous stadium crowd & weather ambience targets
    let cur = weather.current;
    let in_setup = matches!(*phase.get(), PlayPhase::MatchSetup | PlayPhase::SeasonHub);
    m.crowd_target = if in_setup {
        0.10
    } else if *phase.get() == PlayPhase::LivePlay {
        0.26
    } else {
        0.19
    };
    m.rain_target = cur.rain_rate * 0.95;
    m.wind_target = ((cur.wind_speed - 0.85) * 0.35 + cur.storminess * 0.55).clamp(0.0, 1.0);
    m.snow_target = cur.snow_rate * 0.85;

    for _ in kick_reader.read() {
        m.push_voice(SfxKind::KickThump, 0.32, 0.0, 0.0);
        m.crowd_excitement_target = m.crowd_excitement_target.max(0.45);
    }

    for _ in throw_reader.read() {
        m.push_voice(SfxKind::ThrowWhoosh, 0.16, 0.0, 0.0);
    }

    for msg in ragdoll_reader.read() {
        if msg.touched_by_opponent && audio_inner.hit_cooldown <= 0.0 {
            let imp_mag = msg
                .impact
                .map_or(300.0, |(imp, _)| imp.length())
                .clamp(220.0, 960.0);
            let intensity = ((imp_mag - 180.0) / 700.0).clamp(0.35, 1.0);
            m.push_voice(SfxKind::PadHit { intensity }, 0.24, 0.0, 0.0);
            audio_inner.hit_cooldown = 0.09;
        }
    }

    for msg in dead_reader.read() {
        m.push_voice(SfxKind::Whistle, 0.42, 0.0, 0.0);
        match msg.outcome {
            PlayOutcome::Touchdown
            | PlayOutcome::FieldGoalGood
            | PlayOutcome::ExtraPointGood
            | PlayOutcome::TwoPointGood
            | PlayOutcome::Safety
            | PlayOutcome::ReturnSafety => {
                m.crowd_excitement_target = 1.0;
                m.push_voice(SfxKind::CrowdCheer { intensity: 1.0 }, 3.6, 0.08, -0.2);
                m.push_voice(SfxKind::CrowdCheer { intensity: 0.9 }, 3.4, 0.14, 0.25);
            }
            PlayOutcome::InterceptionAt { .. }
            | PlayOutcome::SackedAt { .. }
            | PlayOutcome::FumbleRecoveredAt { .. }
            | PlayOutcome::FumbleOutOfBounds { .. } => {
                m.crowd_excitement_target = 0.85;
                m.push_voice(SfxKind::CrowdCheer { intensity: 0.75 }, 2.4, 0.05, 0.0);
            }
            _ => {}
        }
    }

    for _ in flag_reader.read() {
        // Short sharp referee flag-alert chirp + crowd reaction!
        m.push_voice(SfxKind::Whistle, 0.16, 0.0, 0.0);
        m.crowd_excitement_target = m.crowd_excitement_target.max(0.65);
    }

    for msg in lightning_reader.read() {
        let delay = (msg.distance_m / 340.0).clamp(0.22, 0.85);
        m.push_voice(
            SfxKind::Thunder {
                intensity: msg.intensity,
            },
            3.2,
            delay,
            0.0,
        );
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn mix_next_chunk(state: &Arc<Mutex<MixerState>>, buf: &mut [f32]) {
    if let Ok(mut guard) = state.lock() {
        guard.mix_stereo(buf);
    } else {
        buf.fill(0.0);
    }
}

// ============================================================================
// LINUX: Zero-header runtime dlopen (libpulse-simple.so.0 -> libasound.so.2)
// ============================================================================
#[cfg(target_os = "linux")]
fn run_platform_output(
    state: Arc<Mutex<MixerState>>,
    running: Arc<AtomicBool>,
    ready_tx: mpsc::SyncSender<Option<AudioBackendKind>>,
) {
    if let Some(mut pulse) = linux::PulseSink::open() {
        let _ = ready_tx.send(Some(AudioBackendKind::PulseAudio));
        let mut buf = vec![0.0f32; CHUNK_FRAMES * CHANNELS as usize];
        while running.load(Ordering::Relaxed) {
            mix_next_chunk(&state, &mut buf);
            if !pulse.write_samples(&buf) {
                break;
            }
        }
        return;
    }

    if let Some(mut alsa) = linux::AlsaSink::open() {
        let _ = ready_tx.send(Some(AudioBackendKind::Alsa));
        let mut buf = vec![0.0f32; CHUNK_FRAMES * CHANNELS as usize];
        while running.load(Ordering::Relaxed) {
            mix_next_chunk(&state, &mut buf);
            if !alsa.write_samples(&buf) {
                break;
            }
        }
        return;
    }

    let _ = ready_tx.send(None);
}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void};
    use std::ptr;

    use libloading::Library;

    use super::{CHANNELS, CHUNK_FRAMES, SAMPLE_RATE};

    const PA_STREAM_PLAYBACK: c_int = 1;
    const PA_SAMPLE_FLOAT32LE: c_int = 5;

    #[repr(C)]
    struct PaSampleSpec {
        format: c_int,
        rate: u32,
        channels: u8,
    }

    #[repr(C)]
    struct PaBufferAttr {
        maxlength: u32,
        tlength: u32,
        prebuf: u32,
        minreq: u32,
        fragsize: u32,
    }

    type PaSimpleNewFn = unsafe extern "C" fn(
        server: *const c_char,
        name: *const c_char,
        dir: c_int,
        dev: *const c_char,
        stream_name: *const c_char,
        ss: *const PaSampleSpec,
        map: *const c_void,
        attr: *const PaBufferAttr,
        error: *mut c_int,
    ) -> *mut c_void;

    type PaSimpleWriteFn = unsafe extern "C" fn(
        s: *mut c_void,
        data: *const c_void,
        bytes: usize,
        error: *mut c_int,
    ) -> c_int;

    type PaSimpleDrainFn = unsafe extern "C" fn(s: *mut c_void, error: *mut c_int) -> c_int;
    type PaSimpleFreeFn = unsafe extern "C" fn(s: *mut c_void);

    pub struct PulseSink {
        handle: *mut c_void,
        write_fn: PaSimpleWriteFn,
        drain_fn: PaSimpleDrainFn,
        free_fn: PaSimpleFreeFn,
        _lib: Library,
    }

    impl PulseSink {
        pub fn open() -> Option<Self> {
            let lib = unsafe { Library::new("libpulse-simple.so.0") }.ok()?;
            let new_fn: PaSimpleNewFn = unsafe { *lib.get(b"pa_simple_new\0").ok()? };
            let write_fn: PaSimpleWriteFn = unsafe { *lib.get(b"pa_simple_write\0").ok()? };
            let drain_fn: PaSimpleDrainFn = unsafe { *lib.get(b"pa_simple_drain\0").ok()? };
            let free_fn: PaSimpleFreeFn = unsafe { *lib.get(b"pa_simple_free\0").ok()? };

            let spec = PaSampleSpec {
                format: PA_SAMPLE_FLOAT32LE,
                rate: SAMPLE_RATE,
                channels: CHANNELS as u8,
            };
            let bytes_per_frame = CHANNELS as u32 * std::mem::size_of::<f32>() as u32;
            let attr = PaBufferAttr {
                maxlength: u32::MAX,
                tlength: (CHUNK_FRAMES as u32 * 2) * bytes_per_frame,
                prebuf: u32::MAX,
                minreq: u32::MAX,
                fragsize: u32::MAX,
            };
            let mut err: c_int = 0;
            let handle = unsafe {
                new_fn(
                    ptr::null(),
                    c"grid-iron".as_ptr(),
                    PA_STREAM_PLAYBACK,
                    ptr::null(),
                    c"Grid-Iron Stadium Audio".as_ptr(),
                    &spec,
                    ptr::null(),
                    &attr,
                    &mut err,
                )
            };
            if handle.is_null() {
                return None;
            }
            Some(Self {
                handle,
                write_fn,
                drain_fn,
                free_fn,
                _lib: lib,
            })
        }

        pub fn write_samples(&mut self, samples: &[f32]) -> bool {
            let mut err: c_int = 0;
            let rc = unsafe {
                (self.write_fn)(
                    self.handle,
                    samples.as_ptr().cast(),
                    std::mem::size_of_val(samples),
                    &mut err,
                )
            };
            rc >= 0
        }
    }

    impl Drop for PulseSink {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                let mut err: c_int = 0;
                unsafe {
                    let _ = (self.drain_fn)(self.handle, &mut err);
                    (self.free_fn)(self.handle);
                }
                self.handle = ptr::null_mut();
            }
        }
    }

    const SND_PCM_STREAM_PLAYBACK: c_int = 0;
    const SND_PCM_ACCESS_RW_INTERLEAVED: c_int = 3;
    const SND_PCM_FORMAT_FLOAT_LE: c_int = 14;

    type SndPcmOpenFn = unsafe extern "C" fn(
        pcmp: *mut *mut c_void,
        name: *const c_char,
        stream: c_int,
        mode: c_int,
    ) -> c_int;
    type SndPcmSetParamsFn = unsafe extern "C" fn(
        pcm: *mut c_void,
        format: c_int,
        access: c_int,
        channels: c_uint,
        rate: c_uint,
        soft_resample: c_int,
        latency: c_uint,
    ) -> c_int;
    type SndPcmWriteiFn =
        unsafe extern "C" fn(pcm: *mut c_void, buffer: *const c_void, size: c_ulong) -> c_long;
    type SndPcmRecoverFn =
        unsafe extern "C" fn(pcm: *mut c_void, err: c_int, silent: c_int) -> c_int;
    type SndPcmCloseFn = unsafe extern "C" fn(pcm: *mut c_void) -> c_int;

    pub struct AlsaSink {
        pcm: *mut c_void,
        writei_fn: SndPcmWriteiFn,
        recover_fn: SndPcmRecoverFn,
        close_fn: SndPcmCloseFn,
        _lib: Library,
    }

    impl AlsaSink {
        pub fn open() -> Option<Self> {
            let lib = unsafe { Library::new("libasound.so.2") }.ok()?;
            let open_fn: SndPcmOpenFn = unsafe { *lib.get(b"snd_pcm_open\0").ok()? };
            let set_params_fn: SndPcmSetParamsFn =
                unsafe { *lib.get(b"snd_pcm_set_params\0").ok()? };
            let writei_fn: SndPcmWriteiFn = unsafe { *lib.get(b"snd_pcm_writei\0").ok()? };
            let recover_fn: SndPcmRecoverFn = unsafe { *lib.get(b"snd_pcm_recover\0").ok()? };
            let close_fn: SndPcmCloseFn = unsafe { *lib.get(b"snd_pcm_close\0").ok()? };

            let mut pcm: *mut c_void = ptr::null_mut();
            let rc = unsafe { open_fn(&mut pcm, c"default".as_ptr(), SND_PCM_STREAM_PLAYBACK, 0) };
            if rc < 0 || pcm.is_null() {
                return None;
            }
            let rc = unsafe {
                set_params_fn(
                    pcm,
                    SND_PCM_FORMAT_FLOAT_LE,
                    SND_PCM_ACCESS_RW_INTERLEAVED,
                    CHANNELS as c_uint,
                    SAMPLE_RATE,
                    1,
                    25_000,
                )
            };
            if rc < 0 {
                unsafe {
                    let _ = close_fn(pcm);
                }
                return None;
            }
            Some(Self {
                pcm,
                writei_fn,
                recover_fn,
                close_fn,
                _lib: lib,
            })
        }

        pub fn write_samples(&mut self, samples: &[f32]) -> bool {
            let mut offset = 0usize;
            let total_frames = samples.len() / CHANNELS as usize;
            while offset < total_frames {
                let ptr = unsafe { samples.as_ptr().add(offset * CHANNELS as usize) };
                let frames = unsafe {
                    (self.writei_fn)(self.pcm, ptr.cast(), (total_frames - offset) as c_ulong)
                };
                if frames < 0 {
                    let rec = unsafe { (self.recover_fn)(self.pcm, frames as c_int, 1) };
                    if rec < 0 {
                        return false;
                    }
                } else {
                    offset += frames as usize;
                }
            }
            true
        }
    }

    impl Drop for AlsaSink {
        fn drop(&mut self) {
            if !self.pcm.is_null() {
                unsafe {
                    let _ = (self.close_fn)(self.pcm);
                }
                self.pcm = ptr::null_mut();
            }
        }
    }
}

// ============================================================================
// WINDOWS: Zero-crate WinMM streaming audio
// ============================================================================
#[cfg(target_os = "windows")]
fn run_platform_output(
    state: Arc<Mutex<MixerState>>,
    running: Arc<AtomicBool>,
    ready_tx: mpsc::SyncSender<Option<AudioBackendKind>>,
) {
    if let Some(mut sink) = windows::WinMmSink::open() {
        let _ = ready_tx.send(Some(AudioBackendKind::WinMm));
        let mut buf = vec![0.0f32; CHUNK_FRAMES * CHANNELS as usize];
        while running.load(Ordering::Relaxed) {
            mix_next_chunk(&state, &mut buf);
            if !sink.write_samples(&buf) {
                break;
            }
        }
        return;
    }
    let _ = ready_tx.send(None);
}

#[cfg(target_os = "windows")]
mod windows {
    use std::ffi::c_void;
    use std::ptr;
    use std::time::Duration;

    use super::{CHANNELS, CHUNK_FRAMES, SAMPLE_RATE};

    const WAVE_FORMAT_PCM: u16 = 1;
    const WAVE_MAPPER: u32 = u32::MAX;
    const WHDR_DONE: u32 = 0x0000_0001;

    #[repr(C)]
    struct WaveFormatEx {
        w_format_tag: u16,
        n_channels: u16,
        n_samples_per_sec: u32,
        n_avg_bytes_per_sec: u32,
        n_block_align: u16,
        w_bits_per_sample: u16,
        cb_size: u16,
    }

    #[repr(C)]
    struct WaveHdr {
        lp_data: *mut i16,
        dw_buffer_length: u32,
        dw_bytes_recorded: u32,
        dw_user: usize,
        dw_flags: u32,
        dw_loops: u32,
        lp_next: *mut WaveHdr,
        reserved: usize,
    }

    #[link(name = "winmm")]
    unsafe extern "system" {
        fn waveOutOpen(
            phwo: *mut *mut c_void,
            u_device_id: u32,
            pwfx: *const WaveFormatEx,
            dw_callback: usize,
            dw_instance: usize,
            fdw_open: u32,
        ) -> u32;
        fn waveOutPrepareHeader(hwo: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
        fn waveOutUnprepareHeader(hwo: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
        fn waveOutWrite(hwo: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
        fn waveOutReset(hwo: *mut c_void) -> u32;
        fn waveOutClose(hwo: *mut c_void) -> u32;
    }

    pub struct WinMmSink {
        handle: *mut c_void,
        bufs: [Vec<i16>; 2],
        hdrs: [Box<WaveHdr>; 2],
        next: usize,
    }

    impl WinMmSink {
        pub fn open() -> Option<Self> {
            let block_align = CHANNELS * 2;
            let fmt = WaveFormatEx {
                w_format_tag: WAVE_FORMAT_PCM,
                n_channels: CHANNELS,
                n_samples_per_sec: SAMPLE_RATE,
                n_avg_bytes_per_sec: SAMPLE_RATE * block_align as u32,
                n_block_align: block_align,
                w_bits_per_sample: 16,
                cb_size: 0,
            };
            let mut handle: *mut c_void = ptr::null_mut();
            let rc = unsafe { waveOutOpen(&mut handle, WAVE_MAPPER, &fmt, 0, 0, 0) };
            if rc != 0 || handle.is_null() {
                return None;
            }
            let len = CHUNK_FRAMES * CHANNELS as usize;
            let mut b0 = vec![0i16; len];
            let mut b1 = vec![0i16; len];
            let mut h0 = Box::new(WaveHdr {
                lp_data: b0.as_mut_ptr(),
                dw_buffer_length: (len * 2) as u32,
                dw_bytes_recorded: 0,
                dw_user: 0,
                dw_flags: WHDR_DONE,
                dw_loops: 0,
                lp_next: ptr::null_mut(),
                reserved: 0,
            });
            let mut h1 = Box::new(WaveHdr {
                lp_data: b1.as_mut_ptr(),
                dw_buffer_length: (len * 2) as u32,
                dw_bytes_recorded: 0,
                dw_user: 0,
                dw_flags: WHDR_DONE,
                dw_loops: 0,
                lp_next: ptr::null_mut(),
                reserved: 0,
            });
            unsafe {
                waveOutPrepareHeader(handle, &mut *h0, std::mem::size_of::<WaveHdr>() as u32);
                waveOutPrepareHeader(handle, &mut *h1, std::mem::size_of::<WaveHdr>() as u32);
            }
            Some(Self {
                handle,
                bufs: [b0, b1],
                hdrs: [h0, h1],
                next: 0,
            })
        }

        pub fn write_samples(&mut self, samples: &[f32]) -> bool {
            let idx = self.next;
            self.next ^= 1;
            while (self.hdrs[idx].dw_flags & WHDR_DONE) == 0 {
                std::thread::sleep(Duration::from_millis(2));
            }
            for (dst, &src) in self.bufs[idx].iter_mut().zip(samples.iter()) {
                *dst = (src.clamp(-1.0, 1.0) * 32767.0) as i16;
            }
            let rc = unsafe {
                waveOutWrite(
                    self.handle,
                    &mut *self.hdrs[idx],
                    std::mem::size_of::<WaveHdr>() as u32,
                )
            };
            rc == 0
        }
    }

    impl Drop for WinMmSink {
        fn drop(&mut self) {
            unsafe {
                let _ = waveOutReset(self.handle);
                for h in &mut self.hdrs {
                    let _ = waveOutUnprepareHeader(
                        self.handle,
                        &mut **h,
                        std::mem::size_of::<WaveHdr>() as u32,
                    );
                }
                let _ = waveOutClose(self.handle);
            }
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn run_platform_output(
    _state: Arc<Mutex<MixerState>>,
    _running: Arc<AtomicBool>,
    ready_tx: mpsc::SyncSender<Option<AudioBackendKind>>,
) {
    let _ = ready_tx.send(None);
}
