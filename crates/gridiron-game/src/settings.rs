use std::path::{Path, PathBuf};

use bevy::light::{CascadeShadowConfig, CascadeShadowConfigBuilder};
use bevy::post_process::bloom::{Bloom, BloomCompositeMode};
use bevy::prelude::*;
use bevy::window::{
    MonitorSelection, PresentMode, PrimaryWindow, VideoModeSelection, WindowMode, WindowResolution,
};
use serde::{Deserialize, Serialize};

use crate::audio::AudioEngine;
use crate::camera::{CameraMode, CameraRig, MainGameCamera};
use crate::field::{MatchState, StadiumSunLight};
use crate::player::PlayPhase;
use crate::replay::GamePauseState;

pub struct SettingsPlugin;

impl Plugin for SettingsPlugin {
    fn build(&self, app: &mut App) {
        if !app.world().contains_resource::<GameSettings>() {
            app.insert_resource(GameSettings::load_or_default());
        }
        app.init_resource::<SettingsMenuState>()
            .init_resource::<AppliedSettingsCache>()
            .add_systems(First, clear_settings_escape_latch)
            .add_systems(
                Update,
                (
                    handle_global_settings_hotkeys,
                    apply_game_settings_to_world,
                    tick_settings_status_toast,
                )
                    .chain(),
            );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    Audio,
    Display,
    Graphics,
    Controls,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 4] = [
        SettingsTab::Audio,
        SettingsTab::Display,
        SettingsTab::Graphics,
        SettingsTab::Controls,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SettingsTab::Audio => "AUDIO",
            SettingsTab::Display => "DISPLAY",
            SettingsTab::Graphics => "GRAPHICS",
            SettingsTab::Controls => "CONTROLS & HUD",
        }
    }

    pub fn next(self) -> Self {
        match self {
            SettingsTab::Audio => SettingsTab::Display,
            SettingsTab::Display => SettingsTab::Graphics,
            SettingsTab::Graphics => SettingsTab::Controls,
            SettingsTab::Controls => SettingsTab::Audio,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            SettingsTab::Audio => SettingsTab::Controls,
            SettingsTab::Display => SettingsTab::Audio,
            SettingsTab::Graphics => SettingsTab::Display,
            SettingsTab::Controls => SettingsTab::Graphics,
        }
    }
}

#[derive(Resource, Default)]
pub struct SettingsMenuState {
    pub open: bool,
    pub active_tab: SettingsTab,
    pub status_text: String,
    pub status_timer: f32,
    /// Latch set when Settings consumes ESC/Cancel so underlying screens (Pause/SeasonHub)
    /// never also react to the same keypress on the same frame.
    pub consumed_escape_this_frame: bool,
}

impl SettingsMenuState {
    pub fn show_status(&mut self, msg: impl Into<String>) {
        self.status_text = msg.into();
        self.status_timer = 2.6;
    }

    pub fn blocks_underlying_input(&self) -> bool {
        self.open || self.consumed_escape_this_frame
    }

    pub fn close(&mut self) {
        if self.open {
            self.open = false;
            self.consumed_escape_this_frame = true;
        }
    }
}

fn clear_settings_escape_latch(mut menu: ResMut<SettingsMenuState>) {
    menu.consumed_escape_this_frame = false;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DisplayMode {
    #[default]
    Windowed,
    BorderlessFullscreen,
    Fullscreen,
}

impl DisplayMode {
    pub fn label(self) -> &'static str {
        match self {
            DisplayMode::Windowed => "WINDOWED",
            DisplayMode::BorderlessFullscreen => "BORDERLESS",
            DisplayMode::Fullscreen => "FULLSCREEN",
        }
    }

    pub fn next(self) -> Self {
        match self {
            DisplayMode::Windowed => DisplayMode::BorderlessFullscreen,
            DisplayMode::BorderlessFullscreen => DisplayMode::Fullscreen,
            DisplayMode::Fullscreen => DisplayMode::Windowed,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            DisplayMode::Windowed => DisplayMode::Fullscreen,
            DisplayMode::BorderlessFullscreen => DisplayMode::Windowed,
            DisplayMode::Fullscreen => DisplayMode::BorderlessFullscreen,
        }
    }

    pub fn is_fullscreen(self) -> bool {
        !matches!(self, DisplayMode::Windowed)
    }

    pub fn to_bevy_window_mode(self) -> WindowMode {
        match self {
            DisplayMode::Windowed => WindowMode::Windowed,
            DisplayMode::BorderlessFullscreen => {
                WindowMode::BorderlessFullscreen(MonitorSelection::Current)
            }
            DisplayMode::Fullscreen => {
                WindowMode::Fullscreen(MonitorSelection::Current, VideoModeSelection::Current)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ResolutionPreset {
    #[default]
    Hd720,
    Hd900,
    Fhd1080,
    Qhd1440,
    Ultrawide1080,
}

impl ResolutionPreset {
    pub const ALL: [ResolutionPreset; 5] = [
        ResolutionPreset::Hd720,
        ResolutionPreset::Hd900,
        ResolutionPreset::Fhd1080,
        ResolutionPreset::Qhd1440,
        ResolutionPreset::Ultrawide1080,
    ];

    pub fn dimensions(self) -> (u32, u32) {
        match self {
            ResolutionPreset::Hd720 => (1280, 720),
            ResolutionPreset::Hd900 => (1600, 900),
            ResolutionPreset::Fhd1080 => (1920, 1080),
            ResolutionPreset::Qhd1440 => (2560, 1440),
            ResolutionPreset::Ultrawide1080 => (2560, 1080),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ResolutionPreset::Hd720 => "1280 x 720",
            ResolutionPreset::Hd900 => "1600 x 900",
            ResolutionPreset::Fhd1080 => "1920 x 1080",
            ResolutionPreset::Qhd1440 => "2560 x 1440",
            ResolutionPreset::Ultrawide1080 => "2560 x 1080 (21:9)",
        }
    }

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|&r| r == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        let idx = Self::ALL.iter().position(|&r| r == self).unwrap_or(0);
        Self::ALL[(idx + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum VsyncMode {
    #[default]
    On,
    Off,
}

impl VsyncMode {
    pub fn label(self) -> &'static str {
        match self {
            VsyncMode::On => "ON",
            VsyncMode::Off => "OFF",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            VsyncMode::On => VsyncMode::Off,
            VsyncMode::Off => VsyncMode::On,
        }
    }

    pub fn to_present_mode(self) -> PresentMode {
        match self {
            VsyncMode::On => PresentMode::AutoVsync,
            VsyncMode::Off => PresentMode::AutoNoVsync,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GraphicsPreset {
    Low,
    Medium,
    #[default]
    High,
    Custom,
}

impl GraphicsPreset {
    pub fn label(self) -> &'static str {
        match self {
            GraphicsPreset::Low => "LOW",
            GraphicsPreset::Medium => "MEDIUM",
            GraphicsPreset::High => "HIGH",
            GraphicsPreset::Custom => "CUSTOM",
        }
    }

    pub fn next_selectable(self) -> Self {
        match self {
            GraphicsPreset::Low => GraphicsPreset::Medium,
            GraphicsPreset::Medium => GraphicsPreset::High,
            GraphicsPreset::High | GraphicsPreset::Custom => GraphicsPreset::Low,
        }
    }

    pub fn prev_selectable(self) -> Self {
        match self {
            GraphicsPreset::Low | GraphicsPreset::Custom => GraphicsPreset::High,
            GraphicsPreset::Medium => GraphicsPreset::Low,
            GraphicsPreset::High => GraphicsPreset::Medium,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum MsaaSetting {
    Off,
    Sample2,
    #[default]
    Sample4,
}

impl MsaaSetting {
    pub fn label(self) -> &'static str {
        match self {
            MsaaSetting::Off => "OFF",
            MsaaSetting::Sample2 => "2x MSAA",
            MsaaSetting::Sample4 => "4x MSAA",
        }
    }

    pub fn next(self) -> Self {
        match self {
            MsaaSetting::Off => MsaaSetting::Sample2,
            MsaaSetting::Sample2 => MsaaSetting::Sample4,
            MsaaSetting::Sample4 => MsaaSetting::Off,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            MsaaSetting::Off => MsaaSetting::Sample4,
            MsaaSetting::Sample2 => MsaaSetting::Off,
            MsaaSetting::Sample4 => MsaaSetting::Sample2,
        }
    }

    pub fn to_bevy_msaa(self) -> Msaa {
        match self {
            MsaaSetting::Off => Msaa::Off,
            MsaaSetting::Sample2 => Msaa::Sample2,
            MsaaSetting::Sample4 => Msaa::Sample4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ShadowQuality {
    Off,
    Medium,
    #[default]
    High,
}

impl ShadowQuality {
    pub fn label(self) -> &'static str {
        match self {
            ShadowQuality::Off => "OFF",
            ShadowQuality::Medium => "MEDIUM",
            ShadowQuality::High => "HIGH",
        }
    }

    pub fn next(self) -> Self {
        match self {
            ShadowQuality::Off => ShadowQuality::Medium,
            ShadowQuality::Medium => ShadowQuality::High,
            ShadowQuality::High => ShadowQuality::Off,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            ShadowQuality::Off => ShadowQuality::High,
            ShadowQuality::Medium => ShadowQuality::Off,
            ShadowQuality::High => ShadowQuality::Medium,
        }
    }

    pub fn cascade_config(self) -> CascadeShadowConfig {
        match self {
            ShadowQuality::Off | ShadowQuality::Medium => CascadeShadowConfigBuilder {
                num_cascades: 2,
                minimum_distance: 0.5,
                maximum_distance: 95.0,
                first_cascade_far_bound: 18.0,
                overlap_proportion: 0.2,
            }
            .build(),
            ShadowQuality::High => CascadeShadowConfigBuilder {
                num_cascades: 4,
                minimum_distance: 0.5,
                maximum_distance: 155.0,
                first_cascade_far_bound: 14.0,
                overlap_proportion: 0.25,
            }
            .build(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GrassQuality {
    Off,
    Low,
    Medium,
    #[default]
    High,
}

impl GrassQuality {
    pub fn label(self) -> &'static str {
        match self {
            GrassQuality::Off => "OFF (TURF ONLY)",
            GrassQuality::Low => "LOW",
            GrassQuality::Medium => "MEDIUM",
            GrassQuality::High => "HIGH (12-LAYER)",
        }
    }

    pub fn next(self) -> Self {
        match self {
            GrassQuality::Off => GrassQuality::Low,
            GrassQuality::Low => GrassQuality::Medium,
            GrassQuality::Medium => GrassQuality::High,
            GrassQuality::High => GrassQuality::Off,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            GrassQuality::Off => GrassQuality::High,
            GrassQuality::Low => GrassQuality::Off,
            GrassQuality::Medium => GrassQuality::Low,
            GrassQuality::High => GrassQuality::Medium,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum WeatherEffectsQuality {
    Low,
    Medium,
    #[default]
    High,
}

impl WeatherEffectsQuality {
    pub fn label(self) -> &'static str {
        match self {
            WeatherEffectsQuality::Low => "LOW",
            WeatherEffectsQuality::Medium => "MEDIUM",
            WeatherEffectsQuality::High => "HIGH",
        }
    }

    pub fn next(self) -> Self {
        match self {
            WeatherEffectsQuality::Low => WeatherEffectsQuality::Medium,
            WeatherEffectsQuality::Medium => WeatherEffectsQuality::High,
            WeatherEffectsQuality::High => WeatherEffectsQuality::Low,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            WeatherEffectsQuality::Low => WeatherEffectsQuality::High,
            WeatherEffectsQuality::Medium => WeatherEffectsQuality::Low,
            WeatherEffectsQuality::High => WeatherEffectsQuality::Medium,
        }
    }

    pub fn particle_scale(self) -> f32 {
        match self {
            WeatherEffectsQuality::Low => 0.25,
            WeatherEffectsQuality::Medium => 0.60,
            WeatherEffectsQuality::High => 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CameraPreference {
    #[default]
    ThirdPerson,
    FirstPerson,
    CoachCam,
}

impl CameraPreference {
    pub fn to_camera_mode(self) -> CameraMode {
        match self {
            CameraPreference::ThirdPerson => CameraMode::ThirdPerson,
            CameraPreference::FirstPerson => CameraMode::FirstPerson,
            CameraPreference::CoachCam => CameraMode::CoachCam,
        }
    }

    pub fn from_camera_mode(mode: CameraMode) -> Self {
        match mode {
            CameraMode::ThirdPerson => CameraPreference::ThirdPerson,
            CameraMode::FirstPerson => CameraPreference::FirstPerson,
            CameraMode::CoachCam => CameraPreference::CoachCam,
        }
    }

    pub fn label(self) -> &'static str {
        self.to_camera_mode().label()
    }

    pub fn next(self) -> Self {
        Self::from_camera_mode(self.to_camera_mode().next())
    }

    pub fn prev(self) -> Self {
        match self {
            CameraPreference::ThirdPerson => CameraPreference::CoachCam,
            CameraPreference::FirstPerson => CameraPreference::ThirdPerson,
            CameraPreference::CoachCam => CameraPreference::FirstPerson,
        }
    }
}

/// Persistent user settings for Audio, Display, Graphics, and Controls/HUD.
#[derive(Resource, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameSettings {
    // --- Audio ---
    pub muted: bool,
    pub master_volume: f32,
    pub crowd_volume: f32,
    pub sfx_volume: f32,
    pub weather_volume: f32,

    // --- Display ---
    pub display_mode: DisplayMode,
    pub resolution: ResolutionPreset,
    pub vsync: VsyncMode,
    pub fov_deg: f32,
    pub show_fps: bool,

    // --- Graphics ---
    pub graphics_preset: GraphicsPreset,
    pub msaa: MsaaSetting,
    pub shadows: ShadowQuality,
    pub grass: GrassQuality,
    pub bloom: bool,
    pub weather_effects: WeatherEffectsQuality,

    // --- Controls & HUD ---
    pub mouse_sensitivity: f32,
    pub invert_mouse_y: bool,
    pub gamepad_sensitivity: f32,
    pub default_camera: CameraPreference,
    pub show_helmet_visor: bool,
    pub show_play_art: bool,
}

impl Default for GameSettings {
    fn default() -> Self {
        Self {
            muted: false,
            master_volume: 0.72,
            crowd_volume: 1.0,
            sfx_volume: 1.0,
            weather_volume: 1.0,
            display_mode: DisplayMode::Windowed,
            resolution: ResolutionPreset::Hd720,
            vsync: VsyncMode::On,
            fov_deg: 65.0,
            show_fps: false,
            graphics_preset: GraphicsPreset::High,
            msaa: MsaaSetting::Sample4,
            shadows: ShadowQuality::High,
            grass: GrassQuality::High,
            bloom: true,
            weather_effects: WeatherEffectsQuality::High,
            mouse_sensitivity: 1.0,
            invert_mouse_y: false,
            gamepad_sensitivity: 1.0,
            default_camera: CameraPreference::ThirdPerson,
            show_helmet_visor: true,
            show_play_art: true,
        }
    }
}

impl GameSettings {
    pub fn sanitized(mut self) -> Self {
        self.master_volume = self.master_volume.clamp(0.0, 1.0);
        self.crowd_volume = self.crowd_volume.clamp(0.0, 1.0);
        self.sfx_volume = self.sfx_volume.clamp(0.0, 1.0);
        self.weather_volume = self.weather_volume.clamp(0.0, 1.0);
        self.fov_deg = self.fov_deg.clamp(55.0, 90.0);
        self.mouse_sensitivity = self.mouse_sensitivity.clamp(0.4, 2.0);
        self.gamepad_sensitivity = self.gamepad_sensitivity.clamp(0.4, 2.0);
        self.sync_graphics_preset();
        self
    }

    pub fn apply_graphics_preset(&mut self, preset: GraphicsPreset) {
        match preset {
            GraphicsPreset::Low => {
                self.msaa = MsaaSetting::Off;
                self.shadows = ShadowQuality::Off;
                self.grass = GrassQuality::Off;
                self.bloom = false;
                self.weather_effects = WeatherEffectsQuality::Low;
                self.graphics_preset = GraphicsPreset::Low;
            }
            GraphicsPreset::Medium => {
                self.msaa = MsaaSetting::Sample2;
                self.shadows = ShadowQuality::Medium;
                self.grass = GrassQuality::Medium;
                self.bloom = true;
                self.weather_effects = WeatherEffectsQuality::Medium;
                self.graphics_preset = GraphicsPreset::Medium;
            }
            GraphicsPreset::High => {
                self.msaa = MsaaSetting::Sample4;
                self.shadows = ShadowQuality::High;
                self.grass = GrassQuality::High;
                self.bloom = true;
                self.weather_effects = WeatherEffectsQuality::High;
                self.graphics_preset = GraphicsPreset::High;
            }
            GraphicsPreset::Custom => {
                self.graphics_preset = GraphicsPreset::Custom;
            }
        }
    }

    pub fn sync_graphics_preset(&mut self) {
        self.graphics_preset = if self.msaa == MsaaSetting::Off
            && self.shadows == ShadowQuality::Off
            && self.grass == GrassQuality::Off
            && !self.bloom
            && self.weather_effects == WeatherEffectsQuality::Low
        {
            GraphicsPreset::Low
        } else if self.msaa == MsaaSetting::Sample2
            && self.shadows == ShadowQuality::Medium
            && self.grass == GrassQuality::Medium
            && self.bloom
            && self.weather_effects == WeatherEffectsQuality::Medium
        {
            GraphicsPreset::Medium
        } else if self.msaa == MsaaSetting::Sample4
            && self.shadows == ShadowQuality::High
            && self.grass == GrassQuality::High
            && self.bloom
            && self.weather_effects == WeatherEffectsQuality::High
        {
            GraphicsPreset::High
        } else {
            GraphicsPreset::Custom
        };
    }

    pub fn toggle_fullscreen(&mut self) {
        self.display_mode = if self.display_mode.is_fullscreen() {
            DisplayMode::Windowed
        } else {
            DisplayMode::BorderlessFullscreen
        };
    }

    pub fn initial_window(&self) -> Window {
        let (w, h) = self.resolution.dimensions();
        Window {
            title: "Grid-Iron — PGFL 11v11".to_string(),
            resolution: WindowResolution::new(w, h),
            mode: self.display_mode.to_bevy_window_mode(),
            present_mode: self.vsync.to_present_mode(),
            ..default()
        }
    }

    pub fn load_or_default() -> Self {
        if cfg!(test) {
            return Self::default();
        }
        let path = default_settings_path();
        match load_settings_ron(&path) {
            Ok(loaded) => {
                info!("Loaded Grid-Iron settings from {}", path.display());
                loaded.sanitized()
            }
            Err(_) => Self::default(),
        }
    }

    pub fn save_to_disk(&self) -> Result<(), String> {
        if cfg!(test) {
            return Ok(());
        }
        let path = default_settings_path();
        save_settings_ron(&path, self)
    }
}

pub fn default_bloom_component() -> Bloom {
    Bloom {
        intensity: 0.14,
        low_frequency_boost: 0.55,
        low_frequency_boost_curvature: 0.85,
        high_pass_frequency: 0.9,
        composite_mode: BloomCompositeMode::EnergyConserving,
        ..default()
    }
}

/// Default settings file path (`$XDG_CONFIG_HOME/grid-iron/settings.ron`, `~/.config/grid-iron/settings.ron`,
/// `%APPDATA%/grid-iron/settings.ron`, or local `saves/settings.ron`).
pub fn default_settings_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("grid-iron").join("settings.ron");
        }
    }
    #[cfg(target_os = "windows")]
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.trim().is_empty() {
            return PathBuf::from(appdata).join("grid-iron").join("settings.ron");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.trim().is_empty() {
            return PathBuf::from(home)
                .join(".config")
                .join("grid-iron")
                .join("settings.ron");
        }
    }
    PathBuf::from("saves").join("settings.ron")
}

pub fn save_settings_ron(path: &Path, settings: &GameSettings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create settings dir: {e}"))?;
    }
    let pretty = ron::ser::PrettyConfig::default();
    let encoded = ron::ser::to_string_pretty(settings, pretty)
        .map_err(|e| format!("serialize settings: {e}"))?;
    std::fs::write(path, encoded).map_err(|e| format!("write settings file: {e}"))
}

pub fn load_settings_ron(path: &Path) -> Result<GameSettings, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("read settings file: {e}"))?;
    ron::from_str(&raw).map_err(|e| format!("parse settings file: {e}"))
}

#[derive(Resource, Default)]
struct AppliedSettingsCache {
    last: Option<GameSettings>,
    applied_camera: bool,
    applied_sun: bool,
}

pub fn handle_global_settings_hotkeys(
    keys: Res<ButtonInput<KeyCode>>,
    phase: Res<State<PlayPhase>>,
    pause_state: Res<State<GamePauseState>>,
    mut next_pause: ResMut<NextState<GamePauseState>>,
    mut settings: ResMut<GameSettings>,
    mut menu: ResMut<SettingsMenuState>,
) {
    // Alt+Enter or F11: Instant Fullscreen / Windowed toggle from anywhere
    let alt_held = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    if keys.just_pressed(KeyCode::F11) || (alt_held && keys.just_pressed(KeyCode::Enter)) {
        settings.toggle_fullscreen();
        menu.show_status(format!("DISPLAY: {}", settings.display_mode.label()));
        return;
    }

    // F10: Open or close the Settings Menu from anywhere
    if keys.just_pressed(KeyCode::F10) {
        if menu.open {
            menu.close();
            let _ = settings.save_to_disk();
        } else {
            let in_match = matches!(
                *phase.get(),
                PlayPhase::PlayCall | PlayPhase::PreSnap | PlayPhase::LivePlay | PlayPhase::PlayDead
            );
            if in_match && *pause_state.get() == GamePauseState::Running {
                next_pause.set(GamePauseState::Paused);
            }
            if *pause_state.get() != GamePauseState::InstantReplay {
                menu.open = true;
            }
        }
    }
}

fn tick_settings_status_toast(real_time: Res<Time<Real>>, mut menu: ResMut<SettingsMenuState>) {
    if menu.status_timer > 0.0 {
        menu.status_timer = (menu.status_timer - real_time.delta_secs()).max(0.0);
        if menu.status_timer <= 0.0 {
            menu.status_text.clear();
        }
    }
}

fn apply_game_settings_to_world(
    mut commands: Commands,
    settings: Res<GameSettings>,
    mut cache: ResMut<AppliedSettingsCache>,
    mut audio: Option<ResMut<AudioEngine>>,
    mut match_state: Option<ResMut<MatchState>>,
    mut rig: Option<ResMut<CameraRig>>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
    mut cam_q: Query<(Entity, &mut Msaa, Option<&Bloom>), With<MainGameCamera>>,
    mut sun_q: Query<(Entity, &mut DirectionalLight), With<StadiumSunLight>>,
) {
    let first_apply = cache.last.is_none();
    let changed = cache.last.as_ref() != Some(settings.as_ref());

    if !first_apply && !changed && cache.applied_camera && cache.applied_sun {
        return;
    }

    let prev = cache.last.clone();

    // 1. Audio channel gains & mute state
    if let Some(ref mut aud) = audio {
        let audio_changed = prev.as_ref().is_none_or(|p| {
            p.muted != settings.muted
                || (p.master_volume - settings.master_volume).abs() > 1e-4
                || (p.crowd_volume - settings.crowd_volume).abs() > 1e-4
                || (p.sfx_volume - settings.sfx_volume).abs() > 1e-4
                || (p.weather_volume - settings.weather_volume).abs() > 1e-4
        });
        if audio_changed {
            aud.set_muted(settings.muted);
            aud.set_master_volume(settings.master_volume);
            aud.set_channel_volumes(
                settings.crowd_volume,
                settings.sfx_volume,
                settings.weather_volume,
            );
        }
    }

    // 2. Window display mode, resolution & VSync (only mutate when actually changed!)
    if let Ok(mut win) = windows.single_mut() {
        let mode_changed = prev
            .as_ref()
            .is_some_and(|p| p.display_mode != settings.display_mode);
        let res_changed = prev
            .as_ref()
            .is_some_and(|p| p.resolution != settings.resolution);
        let vsync_changed = prev.as_ref().is_some_and(|p| p.vsync != settings.vsync);

        if mode_changed {
            win.mode = settings.display_mode.to_bevy_window_mode();
        }
        if (res_changed || mode_changed) && !settings.display_mode.is_fullscreen() {
            let (w, h) = settings.resolution.dimensions();
            win.resolution.set(w as f32, h as f32);
        }
        if vsync_changed {
            win.present_mode = settings.vsync.to_present_mode();
        }
    }

    // 3. Camera MSAA & Bloom
    if let Ok((cam_e, mut msaa, existing_bloom)) = cam_q.single_mut() {
        let desired_msaa = settings.msaa.to_bevy_msaa();
        if *msaa != desired_msaa {
            *msaa = desired_msaa;
        }
        if settings.bloom && existing_bloom.is_none() {
            commands.entity(cam_e).insert(default_bloom_component());
        } else if !settings.bloom && existing_bloom.is_some() {
            commands.entity(cam_e).remove::<Bloom>();
        }
        cache.applied_camera = true;
    }

    // 4. Directional Sun Shadow Cascades & toggle
    if let Ok((sun_e, mut sun)) = sun_q.single_mut() {
        let shadows_changed =
            !cache.applied_sun || prev.as_ref().is_some_and(|p| p.shadows != settings.shadows);
        if shadows_changed {
            let enabled = settings.shadows != ShadowQuality::Off;
            sun.shadow_maps_enabled = enabled;
            if enabled {
                commands
                    .entity(sun_e)
                    .insert(settings.shadows.cascade_config());
            }
        }
        cache.applied_sun = true;
    }

    // 5. Play art & Default camera sync when changed in Settings
    if let Some(ref mut ms) = match_state {
        if prev
            .as_ref()
            .is_none_or(|p| p.show_play_art != settings.show_play_art)
        {
            ms.show_play_art = settings.show_play_art;
        }
    }
    if let Some(ref mut cam_rig) = rig {
        if prev
            .as_ref()
            .is_some_and(|p| p.default_camera != settings.default_camera)
        {
            cam_rig.mode = settings.default_camera.to_camera_mode();
            cam_rig.initialized = false;
        }
    }

    // Persist whenever the user modifies a setting after initial load
    if !first_apply && changed {
        let _ = settings.save_to_disk();
    }

    cache.last = Some(settings.clone());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_ron_roundtrip_and_sanitization() {
        let mut s = GameSettings::default();
        s.muted = true;
        s.master_volume = 0.45;
        s.crowd_volume = 0.80;
        s.sfx_volume = 0.90;
        s.weather_volume = 0.35;
        s.display_mode = DisplayMode::BorderlessFullscreen;
        s.resolution = ResolutionPreset::Fhd1080;
        s.vsync = VsyncMode::Off;
        s.fov_deg = 75.0;
        s.show_fps = true;
        s.apply_graphics_preset(GraphicsPreset::Medium);
        s.mouse_sensitivity = 1.4;
        s.invert_mouse_y = true;
        s.gamepad_sensitivity = 0.8;
        s.default_camera = CameraPreference::FirstPerson;
        s.show_helmet_visor = false;
        s.show_play_art = false;

        let tmp = std::env::temp_dir().join("grid_iron_settings_test.ron");
        save_settings_ron(&tmp, &s).expect("save settings");
        let loaded = load_settings_ron(&tmp).expect("load settings").sanitized();
        let _ = std::fs::remove_file(&tmp);

        assert_eq!(loaded, s);
    }

    #[test]
    fn graphics_presets_apply_and_detect_custom_overrides() {
        let mut s = GameSettings::default();
        s.apply_graphics_preset(GraphicsPreset::Low);
        assert_eq!(s.msaa, MsaaSetting::Off);
        assert_eq!(s.shadows, ShadowQuality::Off);
        assert_eq!(s.grass, GrassQuality::Off);
        assert!(!s.bloom);
        assert_eq!(s.weather_effects, WeatherEffectsQuality::Low);
        assert_eq!(s.graphics_preset, GraphicsPreset::Low);

        // Tweaking one knob flips preset to Custom
        s.bloom = true;
        s.sync_graphics_preset();
        assert_eq!(s.graphics_preset, GraphicsPreset::Custom);

        // Reverting back to Low auto-detects Low again
        s.bloom = false;
        s.sync_graphics_preset();
        assert_eq!(s.graphics_preset, GraphicsPreset::Low);

        // High preset restores defaults
        s.apply_graphics_preset(GraphicsPreset::High);
        assert_eq!(s.msaa, MsaaSetting::Sample4);
        assert_eq!(s.shadows, ShadowQuality::High);
        assert_eq!(s.grass, GrassQuality::High);
        assert!(s.bloom);
        assert_eq!(s.weather_effects, WeatherEffectsQuality::High);
    }

    #[test]
    fn fullscreen_toggle_switches_between_windowed_and_borderless() {
        let mut s = GameSettings::default();
        assert!(!s.display_mode.is_fullscreen());
        s.toggle_fullscreen();
        assert_eq!(s.display_mode, DisplayMode::BorderlessFullscreen);
        assert!(s.display_mode.is_fullscreen());
        s.toggle_fullscreen();
        assert_eq!(s.display_mode, DisplayMode::Windowed);
    }
}
