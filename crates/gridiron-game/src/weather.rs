use bevy::light::EnvironmentMapLight;
use bevy::prelude::*;
use gridiron_core::*;
use rand::Rng;

use crate::camera::MainGameCamera;
use crate::field::{
    FieldSurfaceMaterials, MatchState, StadiumFillLight, StadiumFloodSpot, StadiumSunLight,
};
use crate::grass::{shell_ao_multiplier, GrassBladeMaterials};
use crate::kicking::WindState;
use crate::player::PlayPhase;
use crate::settings::{GameSettings, ShadowQuality, WeatherEffectsQuality};

pub struct WeatherPlugin;

impl Plugin for WeatherPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WorldWeatherState>()
            .init_resource::<LightningState>()
            .add_message::<LightningFlashMessage>()
            .add_systems(Startup, (spawn_cloud_deck, spawn_snow_pool))
            .add_systems(
                Update,
                (
                    handle_weather_hotkeys,
                    tick_weather_state,
                    update_atmosphere_and_lighting,
                    update_cloud_deck,
                    update_precipitation_and_lightning,
                )
                    .chain(),
            );
    }
}

/// Emitted whenever a thunderstorm lightning bolt strikes so `AudioPlugin` triggers thunder!
#[derive(Message, Debug, Clone, Copy)]
pub struct LightningFlashMessage {
    pub intensity: f32,
    pub distance_m: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct EvaluatedWeatherAtmosphere {
    pub cloud_cover: f32,
    pub sky_darken: f32,
    pub fog_scale: f32,
    pub rain_rate: f32,
    pub storminess: f32,
    pub snow_rate: f32,
    pub foggy: f32,
    pub wind_speed: f32,
    pub gust_strength: f32,
    pub wetness: f32,
}

impl EvaluatedWeatherAtmosphere {
    /// Parameter ranges matching `/home/matt/src/mmorpg/data/weather.json` & `climate.rs`.
    pub fn from_kind(kind: WeatherKind, intensity: f32) -> Self {
        let t = intensity.clamp(0.0, 1.0);
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        match kind {
            WeatherKind::Clear => Self {
                cloud_cover: lerp(0.16, 0.24),
                sky_darken: 0.0,
                fog_scale: 1.0,
                rain_rate: 0.0,
                storminess: 0.0,
                snow_rate: 0.0,
                foggy: 0.0,
                wind_speed: lerp(0.90, 1.10),
                gust_strength: lerp(0.10, 0.22),
                wetness: 0.0,
            },
            WeatherKind::PartlyCloudy => Self {
                cloud_cover: lerp(0.36, 0.62),
                sky_darken: lerp(0.04, 0.18),
                fog_scale: lerp(0.98, 0.88),
                rain_rate: 0.0,
                storminess: 0.0,
                snow_rate: 0.0,
                foggy: 0.0,
                wind_speed: lerp(1.05, 1.45),
                gust_strength: lerp(0.18, 0.34),
                wetness: 0.0,
            },
            WeatherKind::Overcast => Self {
                cloud_cover: lerp(0.82, 0.98),
                sky_darken: lerp(0.32, 0.50),
                fog_scale: lerp(0.80, 0.64),
                rain_rate: 0.0,
                storminess: 0.0,
                snow_rate: 0.0,
                foggy: 0.0,
                wind_speed: lerp(1.30, 1.80),
                gust_strength: lerp(0.25, 0.45),
                wetness: lerp(0.12, 0.25),
            },
            WeatherKind::Rain => Self {
                cloud_cover: lerp(0.94, 1.0),
                sky_darken: lerp(0.54, 0.72),
                fog_scale: lerp(0.60, 0.40),
                rain_rate: t.max(0.18),
                storminess: lerp(0.05, 0.22),
                snow_rate: 0.0,
                foggy: 0.0,
                wind_speed: lerp(1.65, 2.40),
                gust_strength: lerp(0.35, 0.58),
                wetness: lerp(0.55, 0.88),
            },
            WeatherKind::Storm => Self {
                cloud_cover: lerp(0.99, 1.0),
                sky_darken: lerp(0.74, 0.88),
                fog_scale: lerp(0.42, 0.28),
                rain_rate: t.max(0.70),
                storminess: t.max(0.45),
                snow_rate: 0.0,
                foggy: 0.0,
                wind_speed: lerp(2.40, 3.30),
                gust_strength: lerp(0.65, 0.95),
                wetness: lerp(0.85, 1.0),
            },
            WeatherKind::Snow => Self {
                cloud_cover: lerp(0.92, 1.0),
                sky_darken: lerp(0.30, 0.46),
                fog_scale: lerp(0.58, 0.36),
                rain_rate: 0.0,
                storminess: 0.0,
                snow_rate: t.max(0.18),
                foggy: 0.0,
                wind_speed: lerp(1.60, 2.60),
                gust_strength: lerp(0.30, 0.62),
                wetness: lerp(0.18, 0.32),
            },
            WeatherKind::Fog => Self {
                cloud_cover: lerp(0.50, 0.78),
                sky_darken: lerp(0.20, 0.34),
                fog_scale: lerp(0.38, 0.22),
                rain_rate: 0.0,
                storminess: 0.0,
                snow_rate: 0.0,
                foggy: t.max(0.35),
                wind_speed: lerp(0.55, 0.80),
                gust_strength: lerp(0.08, 0.18),
                wetness: lerp(0.25, 0.45),
            },
        }
    }
}

#[derive(Resource)]
pub struct WorldWeatherState {
    pub from_kind: WeatherKind,
    pub to_kind: WeatherKind,
    pub from_intensity: f32,
    pub to_intensity: f32,
    pub from_wind_heading: f32,
    pub to_wind_heading: f32,
    pub transition_elapsed: f32,
    pub transition_duration: f32,
    pub time_of_day: TimeOfDayPreset,
    pub dynamic_fronts: bool,
    pub base_wind_preset: WindPreset,
    pub next_front_timer: f32,
    pub current: EvaluatedWeatherAtmosphere,
    pub wind_heading_rad: f32,
    pub wind_phase: f32,
    pub cloud_scroll: Vec2,
    pub snow_accumulation: f32,
}

impl Default for WorldWeatherState {
    fn default() -> Self {
        let initial = EvaluatedWeatherAtmosphere::from_kind(WeatherKind::PartlyCloudy, 0.65);
        Self {
            from_kind: WeatherKind::PartlyCloudy,
            to_kind: WeatherKind::PartlyCloudy,
            from_intensity: 0.65,
            to_intensity: 0.65,
            from_wind_heading: 0.65,
            to_wind_heading: 0.65,
            transition_elapsed: 1.0,
            transition_duration: 1.0,
            time_of_day: TimeOfDayPreset::Afternoon,
            dynamic_fronts: true,
            base_wind_preset: WindPreset::Breezy,
            next_front_timer: 95.0,
            current: initial,
            wind_heading_rad: 0.65,
            wind_phase: 0.0,
            cloud_scroll: Vec2::ZERO,
            snow_accumulation: 0.0,
        }
    }
}

impl WorldWeatherState {
    pub fn apply_match_config(&mut self, cfg: &MatchConfig) {
        let mut rng = rand::rng();
        let heading = rng.random_range(0.0..std::f32::consts::TAU);
        let intensity = match cfg.weather {
            WeatherKind::Storm => 0.85,
            WeatherKind::Rain | WeatherKind::Snow => 0.72,
            WeatherKind::Fog => 0.70,
            _ => 0.65,
        };
        self.from_kind = cfg.weather;
        self.to_kind = cfg.weather;
        self.from_intensity = intensity;
        self.to_intensity = intensity;
        self.from_wind_heading = heading;
        self.to_wind_heading = heading;
        self.wind_heading_rad = heading;
        self.transition_elapsed = 1.0;
        self.transition_duration = 1.0;
        self.time_of_day = cfg.time_of_day;
        self.dynamic_fronts = cfg.dynamic_weather;
        self.base_wind_preset = cfg.wind;
        self.next_front_timer = rng.random_range(75.0..135.0);
        self.current = EvaluatedWeatherAtmosphere::from_kind(cfg.weather, intensity);
        self.snow_accumulation = if cfg.weather == WeatherKind::Snow {
            0.65
        } else {
            0.0
        };
    }

    pub fn transition_to(&mut self, next_kind: WeatherKind, duration_secs: f32) {
        let mut rng = rand::rng();
        self.from_kind = self.displayed_kind();
        self.from_intensity = self.to_intensity;
        self.from_wind_heading = self.wind_heading_rad;
        self.to_kind = next_kind;
        self.to_intensity = match next_kind {
            WeatherKind::Storm => rng.random_range(0.75..0.95),
            WeatherKind::Rain | WeatherKind::Snow => rng.random_range(0.58..0.88),
            WeatherKind::Fog => rng.random_range(0.60..0.85),
            _ => rng.random_range(0.45..0.80),
        };
        self.to_wind_heading =
            (self.wind_heading_rad + rng.random_range(-0.65..0.65)).rem_euclid(std::f32::consts::TAU);
        self.transition_elapsed = 0.0;
        self.transition_duration = duration_secs.max(0.1);
    }

    pub fn progress(&self) -> f32 {
        (self.transition_elapsed / self.transition_duration.max(0.001)).clamp(0.0, 1.0)
    }

    pub fn displayed_kind(&self) -> WeatherKind {
        if self.progress() >= 0.5 {
            self.to_kind
        } else {
            self.from_kind
        }
    }

    /// Markov weather front progression matching `mmorpg/GameWorld.Environment.cs`
    /// (`Clear <-> PartlyCloudy <-> Overcast <-> Rain <-> Storm`, plus `Snow` and `Fog`).
    fn roll_next_front(cur: WeatherKind) -> WeatherKind {
        let mut rng = rand::rng();
        let r: f32 = rng.random();
        match cur {
            WeatherKind::Clear => {
                if r < 0.72 {
                    WeatherKind::PartlyCloudy
                } else {
                    WeatherKind::Fog
                }
            }
            WeatherKind::PartlyCloudy => {
                if r < 0.35 {
                    WeatherKind::Clear
                } else if r < 0.85 {
                    WeatherKind::Overcast
                } else {
                    WeatherKind::Fog
                }
            }
            WeatherKind::Overcast => {
                if r < 0.30 {
                    WeatherKind::PartlyCloudy
                } else if r < 0.72 {
                    WeatherKind::Rain
                } else if r < 0.88 {
                    WeatherKind::Snow
                } else {
                    WeatherKind::Fog
                }
            }
            WeatherKind::Rain => {
                if r < 0.42 {
                    WeatherKind::Storm
                } else {
                    WeatherKind::Overcast
                }
            }
            WeatherKind::Storm => WeatherKind::Rain,
            WeatherKind::Snow => WeatherKind::Overcast,
            WeatherKind::Fog => {
                if r < 0.55 {
                    WeatherKind::PartlyCloudy
                } else {
                    WeatherKind::Overcast
                }
            }
        }
    }
}

#[derive(Resource)]
pub struct LightningState {
    pub flash: f32,
    pub next_strike_timer: f32,
    pub active_bolt_timer: f32,
    pub bolt_segments: Vec<(Vec3, Vec3, bool)>, // (a, b, is_branch)
}

impl Default for LightningState {
    fn default() -> Self {
        Self {
            flash: 0.0,
            next_strike_timer: 4.5,
            active_bolt_timer: 0.0,
            bolt_segments: Vec::new(),
        }
    }
}

#[derive(Component)]
struct CloudInstance {
    base_pos: Vec2,
    altitude: f32,
    base_scale: Vec3,
    yaw: f32,
    cover_threshold: f32,
}

#[derive(Resource)]
struct CloudDeckMaterial(Handle<StandardMaterial>);

#[derive(Component)]
struct SnowFlakeParticle {
    seed_pos: Vec3,
    phase: f32,
    size: f32,
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn wrap_centered(v: f32, span: f32) -> f32 {
    (v + span * 0.5).rem_euclid(span) - span * 0.5
}

#[inline]
fn shortest_angle_lerp(a: f32, b: f32, t: f32) -> f32 {
    let mut diff = (b - a) % std::f32::consts::TAU;
    if diff > std::f32::consts::PI {
        diff -= std::f32::consts::TAU;
    } else if diff < -std::f32::consts::PI {
        diff += std::f32::consts::TAU;
    }
    (a + diff * t).rem_euclid(std::f32::consts::TAU)
}

/// Returns true if world point `(x, y, z)` lies sheltered beneath the East/West stadium canopy roofs.
#[inline]
fn is_under_stadium_canopy(x: f32, y: f32, z: f32) -> bool {
    let ax = x.abs();
    (39.5..=62.5).contains(&ax) && z.abs() <= 55.5 && y <= 31.0
}

fn handle_weather_hotkeys(
    keys: Res<ButtonInput<KeyCode>>,
    phase: Res<State<PlayPhase>>,
    mut weather: ResMut<WorldWeatherState>,
) {
    if matches!(*phase.get(), PlayPhase::MatchSetup | PlayPhase::SeasonHub) {
        return;
    }
    if keys.just_pressed(KeyCode::F6) {
        let next = weather.to_kind.next();
        weather.transition_to(next, 4.5);
    }
    if keys.just_pressed(KeyCode::F7) {
        weather.time_of_day = weather.time_of_day.next();
    }
}

/// Ticks `WorldWeatherState` with `/home/matt/src/mmorpg`'s exact phased front transitions:
/// sky/clouds/wind ramp smoothly over `[0..1]`, while precipitation lags buildup `[0.35..1.0]`
/// and leads clearing `[0.0..0.65]` so clouds visibly build before rain/snow starts!
fn tick_weather_state(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    match_state: Option<Res<MatchState>>,
    mut weather: ResMut<WorldWeatherState>,
    mut wind: ResMut<WindState>,
) {
    let dt = time.delta_secs();
    let in_dome = match_state
        .as_deref()
        .is_some_and(|ms| ms.active_stadium().is_dome);

    if in_dome {
        weather.current = EvaluatedWeatherAtmosphere {
            cloud_cover: 0.0,
            sky_darken: 0.0,
            fog_scale: 1.0,
            rain_rate: 0.0,
            storminess: 0.0,
            snow_rate: 0.0,
            foggy: 0.0,
            wind_speed: 0.0,
            gust_strength: 0.0,
            wetness: 0.0,
        };
        weather.snow_accumulation = 0.0;
        wind.velocity = Vec3::ZERO;
        wind.mph = 0.0;
        wind.compass = "INDOOR";
        return;
    }
    weather.transition_elapsed =
        (weather.transition_elapsed + dt).min(weather.transition_duration);

    let p = weather.progress();
    let from_e = EvaluatedWeatherAtmosphere::from_kind(weather.from_kind, weather.from_intensity);
    let to_e = EvaluatedWeatherAtmosphere::from_kind(weather.to_kind, weather.to_intensity);

    let from_precip = (from_e.rain_rate + from_e.snow_rate).clamp(0.0, 1.0);
    let to_precip = (to_e.rain_rate + to_e.snow_rate).clamp(0.0, 1.0);

    let sky_t = smoothstep(0.0, 1.0, p);
    let precip_t = if to_precip > from_precip + 0.05 {
        smoothstep(0.35, 1.0, p)
    } else if to_precip < from_precip - 0.05 {
        smoothstep(0.0, 0.65, p)
    } else {
        sky_t
    };

    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    weather.current = EvaluatedWeatherAtmosphere {
        cloud_cover: mix(from_e.cloud_cover, to_e.cloud_cover, sky_t),
        sky_darken: mix(from_e.sky_darken, to_e.sky_darken, sky_t),
        fog_scale: mix(from_e.fog_scale, to_e.fog_scale, sky_t),
        rain_rate: mix(from_e.rain_rate, to_e.rain_rate, precip_t),
        storminess: mix(from_e.storminess, to_e.storminess, precip_t),
        snow_rate: mix(from_e.snow_rate, to_e.snow_rate, precip_t),
        foggy: mix(from_e.foggy, to_e.foggy, sky_t),
        wind_speed: mix(from_e.wind_speed, to_e.wind_speed, sky_t),
        gust_strength: mix(from_e.gust_strength, to_e.gust_strength, sky_t),
        wetness: mix(from_e.wetness, to_e.wetness, precip_t),
    };

    weather.wind_heading_rad =
        shortest_angle_lerp(weather.from_wind_heading, weather.to_wind_heading, sky_t);

    // Smooth snow dusting accumulation / melt on turf
    let target_snow_acc = (weather.current.snow_rate * 0.85).clamp(0.0, 0.85);
    let snow_rate_change = if target_snow_acc > weather.snow_accumulation {
        0.04
    } else {
        0.08
    };
    weather.snow_accumulation += (target_snow_acc - weather.snow_accumulation) * (dt * snow_rate_change).min(1.0);

    // Natural dynamic weather fronts during active play
    if weather.dynamic_fronts
        && !matches!(*phase.get(), PlayPhase::MatchSetup | PlayPhase::SeasonHub)
        && p >= 1.0
    {
        weather.next_front_timer -= dt;
        if weather.next_front_timer <= 0.0 {
            let next_k = WorldWeatherState::roll_next_front(weather.to_kind);
            weather.transition_to(next_k, 18.0);
            let mut rng = rand::rng();
            weather.next_front_timer = rng.random_range(80.0..145.0);
        }
    }

    // Gusty wind LFO (matching mmorpg `atmosphere.rs`) synced straight into kicking/passing WindState!
    let t = time.elapsed_secs();
    let gust_lfo = 0.5 + 0.32 * (t * 0.65).sin() + 0.18 * (t * 1.73 + 1.4).sin();
    let base_mps = weather.base_wind_preset.speed_mps();
    let eff_wind_mps =
        (base_mps * weather.current.wind_speed * (0.78 + gust_lfo * weather.current.gust_strength))
            .clamp(0.3, 14.5);

    weather.wind_phase += dt * (1.5 + (eff_wind_mps / 6.0) * 2.4);
    let wind_dir = Vec2::new(
        weather.wind_heading_rad.cos(),
        weather.wind_heading_rad.sin(),
    );
    weather.cloud_scroll += wind_dir * eff_wind_mps * dt * 0.3;

    wind.velocity = Vec3::new(wind_dir.x * eff_wind_mps, 0.0, wind_dir.y * eff_wind_mps);
    wind.mph = eff_wind_mps * 2.23694;
    let dirs = ["E", "NE", "N", "NW", "W", "SW", "S", "SE"];
    let idx = (((weather.wind_heading_rad + std::f32::consts::FRAC_PI_8)
        / std::f32::consts::FRAC_PI_4)
        .rem_euclid(8.0)) as usize;
    wind.compass = dirs[idx % 8];
}

/// Sculpted low-poly 3D cloud deck (fused multi-lobe flat-bottom cumulus inspired by `mmorpg/clouds.rs`).
fn spawn_cloud_deck(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let cloud_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.95, 0.96, 0.98),
        perceptual_roughness: 0.96,
        metallic: 0.0,
        ..default()
    });
    commands.insert_resource(CloudDeckMaterial(cloud_mat.clone()));

    let lobe_mesh = meshes.add(Sphere::new(1.0).mesh().ico(1).unwrap());
    let mut rng = rand::rng();

    // 7x7 jittered grid across 700x700 m sky deck -> wraps toroidally around the stadium!
    let grid = 7;
    let span = 640.0;
    let cell = span / grid as f32;

    for gx in 0..grid {
        for gz in 0..grid {
            let bx = (gx as f32 + 0.5) * cell - span * 0.5 + rng.random_range(-cell * 0.35..cell * 0.35);
            let bz = (gz as f32 + 0.5) * cell - span * 0.5 + rng.random_range(-cell * 0.35..cell * 0.35);
            let alt = rng.random_range(76.0..108.0);
            let sx = rng.random_range(16.0..32.0);
            let sy = rng.random_range(5.5..10.5);
            let sz = rng.random_range(13.0..26.0);
            let yaw = rng.random_range(0.0..std::f32::consts::TAU);
            // Stratified thresholds so Clear shows ~10 puffy clouds and Overcast fills the sky!
            let cover_threshold = rng.random_range(0.08..0.86);

            commands
                .spawn((
                    CloudInstance {
                        base_pos: Vec2::new(bx, bz),
                        altitude: alt,
                        base_scale: Vec3::new(sx, sy, sz),
                        yaw,
                        cover_threshold,
                    },
                    Transform::from_xyz(bx, alt, bz)
                        .with_rotation(Quat::from_rotation_y(yaw))
                        .with_scale(Vec3::new(sx, sy, sz)),
                    Visibility::default(),
                ))
                .with_children(|parent| {
                    // 5 fused flat-bottomed cumulus lobes per sculpted cloud!
                    let lobes: [(Vec3, Vec3); 5] = [
                        (Vec3::new(0.0, 0.22, 0.0), Vec3::new(0.85, 0.55, 0.78)),
                        (Vec3::new(-0.62, 0.05, 0.14), Vec3::new(0.68, 0.42, 0.62)),
                        (Vec3::new(0.60, 0.08, -0.10), Vec3::new(0.70, 0.44, 0.64)),
                        (Vec3::new(0.18, 0.10, 0.52), Vec3::new(0.56, 0.38, 0.56)),
                        (Vec3::new(-0.22, 0.04, -0.48), Vec3::new(0.58, 0.36, 0.54)),
                    ];
                    for (pos, sc) in lobes {
                        parent.spawn((
                            Mesh3d(lobe_mesh.clone()),
                            MeshMaterial3d(cloud_mat.clone()),
                            Transform::from_translation(pos).with_scale(sc),
                        ));
                    }
                });
        }
    }
}

/// Pre-spawns a lightweight pooled set of 240 unlit 3D snowflake crystals for zero-churn Snow weather.
fn spawn_snow_pool(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let flake_mesh = meshes.add(Sphere::new(0.055).mesh().ico(0).unwrap());
    let flake_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.95, 0.98, 1.0),
        emissive: LinearRgba::new(0.55, 0.62, 0.72, 1.0),
        unlit: true,
        ..default()
    });
    let mut rng = rand::rng();
    for i in 0..240 {
        let seed_pos = Vec3::new(
            rng.random_range(-20.0..20.0),
            rng.random_range(-9.0..9.0),
            rng.random_range(-20.0..20.0),
        );
        commands.spawn((
            SnowFlakeParticle {
                seed_pos,
                phase: i as f32 * 0.73,
                size: rng.random_range(0.75..1.35),
            },
            Mesh3d(flake_mesh.clone()),
            MeshMaterial3d(flake_mat.clone()),
            Transform::from_translation(seed_pos),
            Visibility::Hidden,
        ));
    }
}

fn update_cloud_deck(
    weather: Res<WorldWeatherState>,
    lightning: Res<LightningState>,
    cloud_mat_res: Option<Res<CloudDeckMaterial>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut clouds: Query<(&CloudInstance, &mut Transform, &mut Visibility)>,
) {
    let cur = weather.current;
    let span = 640.0;

    // Tint clouds by TimeOfDay + storm darkening + lightning flash!
    if let Some(mat_res) = cloud_mat_res {
        if let Some(mut mat) = materials.get_mut(&mat_res.0) {
            let (base_day, emissive_base) = match weather.time_of_day {
                TimeOfDayPreset::Afternoon => (Vec3::new(0.95, 0.96, 0.98), Vec3::new(0.10, 0.11, 0.13)),
                TimeOfDayPreset::GoldenHour => (Vec3::new(1.00, 0.76, 0.56), Vec3::new(0.18, 0.10, 0.05)),
                TimeOfDayPreset::NightLights => (Vec3::new(0.15, 0.19, 0.28), Vec3::new(0.03, 0.04, 0.07)),
            };
            let storm_dark = smoothstep(0.55, 0.98, cur.cloud_cover) * 0.44 + cur.storminess * 0.16;
            let mut col = base_day * (1.0 - storm_dark).max(0.24);
            let mut em = emissive_base * (1.0 - storm_dark * 0.6);
            if lightning.flash > 0.01 {
                let fl = lightning.flash;
                col = col.lerp(Vec3::new(0.86, 0.93, 1.0), (fl * 0.65).min(0.85));
                em += Vec3::new(0.65, 0.78, 1.0) * fl;
            }
            mat.base_color = Color::srgb(col.x, col.y, col.z);
            mat.emissive = LinearRgba::new(em.x, em.y, em.z, 1.0);
        }
    }

    for (cloud, mut tf, mut vis) in &mut clouds {
        let vis_scale = smoothstep(
            cloud.cover_threshold - 0.14,
            cloud.cover_threshold + 0.18,
            cur.cloud_cover,
        );
        if vis_scale <= 0.02 {
            *vis = Visibility::Hidden;
            continue;
        }
        *vis = Visibility::Inherited;
        let wx = wrap_centered(cloud.base_pos.x + weather.cloud_scroll.x, span);
        let wz = wrap_centered(cloud.base_pos.y + weather.cloud_scroll.y, span);
        let horiz_dist = Vec2::new(wx, wz).length();
        // Gentle Earth-curvature drop & wrap-edge fade (from mmorpg `clouds.rs`)
        let drop = (horiz_dist * horiz_dist) / 14_000.0;
        let edge_fade = 1.0 - smoothstep(230.0, 320.0, horiz_dist);
        let s = (vis_scale * edge_fade).max(0.001);

        tf.translation = Vec3::new(wx, cloud.altitude - drop, wz);
        tf.rotation = Quat::from_rotation_y(cloud.yaw);
        tf.scale = cloud.base_scale * s;
    }
}

fn update_atmosphere_and_lighting(
    mut commands: Commands,
    match_state: Option<Res<MatchState>>,
    settings: Option<Res<GameSettings>>,
    weather: Res<WorldWeatherState>,
    lightning: Res<LightningState>,
    mut clear_color: ResMut<ClearColor>,
    mut ambient: ResMut<GlobalAmbientLight>,
    surface_mats: Option<Res<FieldSurfaceMaterials>>,
    blade_mats: Option<Res<GrassBladeMaterials>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut sun_q: Query<(&mut DirectionalLight, &mut Transform), (With<StadiumSunLight>, Without<StadiumFillLight>)>,
    mut fill_q: Query<&mut DirectionalLight, (With<StadiumFillLight>, Without<StadiumSunLight>)>,
    mut spots_q: Query<&mut SpotLight, With<StadiumFloodSpot>>,
    mut cam_q: Query<
        (Entity, Option<&mut DistanceFog>, Option<&mut EnvironmentMapLight>),
        With<MainGameCamera>,
    >,
) {
    let cur = weather.current;
    let fl = lightning.flash;
    let in_dome = match_state
        .as_deref()
        .is_some_and(|ms| ms.active_stadium().is_dome);

    let (daylight, sky_clear, sun_pos, sun_col, sun_base_lux, amb_base_col, amb_base_lux, flood_base) =
        match weather.time_of_day {
            TimeOfDayPreset::Afternoon => (
                1.0_f32,
                Vec3::new(0.45, 0.70, 0.94),
                Vec3::new(35.0, 68.0, 28.0),
                Vec3::new(1.0, 0.98, 0.93),
                24_000.0_f32,
                Vec3::new(0.74, 0.84, 0.96),
                520.0_f32,
                8_000_000.0_f32,
            ),
            TimeOfDayPreset::GoldenHour => (
                0.55_f32,
                Vec3::new(0.76, 0.50, 0.36),
                Vec3::new(72.0, 21.0, 32.0),
                Vec3::new(1.0, 0.70, 0.42),
                17_500.0_f32,
                Vec3::new(0.85, 0.62, 0.48),
                440.0_f32,
                65_000_000.0_f32,
            ),
            TimeOfDayPreset::NightLights => (
                0.08_f32,
                Vec3::new(0.04, 0.07, 0.14),
                Vec3::new(-45.0, 52.0, -30.0),
                Vec3::new(0.62, 0.74, 0.96),
                2_600.0_f32,
                Vec3::new(0.32, 0.40, 0.56),
                320.0_f32,
                165_000_000.0_f32,
            ),
        };

    let precip = (cur.rain_rate + cur.snow_rate).clamp(0.0, 1.0);
    let overcast_t = (smoothstep(0.55, 0.98, cur.cloud_cover) * 0.65 + precip * 0.40 + cur.foggy * 0.35)
        .clamp(0.0, 0.90);

    // Sky color shifts cleanly toward storm-slate, snow-mist, or fog-gray (matching mmorpg `atmosphere.rs`)
    let overcast_sky = if cur.snow_rate > 0.15 {
        Vec3::new(0.14, 0.18, 0.25).lerp(Vec3::new(0.72, 0.78, 0.85), daylight)
    } else {
        Vec3::new(0.06, 0.08, 0.13).lerp(Vec3::new(0.42, 0.47, 0.54), daylight)
    };
    let mut sky_col = sky_clear.lerp(overcast_sky, overcast_t) * (1.0 - cur.sky_darken * 0.32);
    if fl > 0.01 {
        sky_col += Vec3::new(0.65, 0.75, 0.92) * fl;
    }
    clear_color.0 = Color::srgb(
        sky_col.x.clamp(0.0, 1.0),
        sky_col.y.clamp(0.0, 1.0),
        sky_col.z.clamp(0.0, 1.0),
    );

    // Sun / Moon directional light (inside Apex Dome: crisp shadow-free overhead arena wash!)
    let shadows_allowed = settings
        .as_deref()
        .is_none_or(|s| s.shadows != ShadowQuality::Off);
    if let Ok((mut sun, mut sun_tf)) = sun_q.single_mut() {
        sun.shadow_maps_enabled = !in_dome && shadows_allowed;
        if in_dome {
            sun.illuminance = 19_500.0;
            sun.color = Color::srgb(0.96, 0.98, 1.0);
            *sun_tf = Transform::from_xyz(12.0, 70.0, 8.0).looking_at(Vec3::ZERO, Vec3::Y);
        } else {
            let cloud_dim = 1.0 - cur.cloud_cover * 0.42 - cur.storminess * 0.20;
            sun.illuminance = (sun_base_lux * cloud_dim.max(0.22) + fl * 18_000.0).max(500.0);
            let sc = sun_col.lerp(Vec3::new(0.78, 0.88, 1.0), (fl * 0.7).min(0.8));
            sun.color = Color::srgb(sc.x, sc.y, sc.z);
            *sun_tf = Transform::from_translation(sun_pos).looking_at(Vec3::ZERO, Vec3::Y);
        }
    }

    if let Ok(mut fill) = fill_q.single_mut() {
        fill.illuminance = if in_dome {
            7_500.0
        } else {
            3_800.0 + (1.0 - daylight) * 4_200.0 + fl * 9_000.0
        };
    }

    // Global ambient light
    let amb_col = amb_base_col.lerp(overcast_sky, overcast_t * 0.5) + Vec3::new(0.55, 0.65, 0.85) * fl;
    ambient.color = Color::srgb(
        amb_col.x.clamp(0.0, 1.0),
        amb_col.y.clamp(0.0, 1.0),
        amb_col.z.clamp(0.0, 1.0),
    );
    ambient.brightness = amb_base_lux * (1.0 - cur.sky_darken * 0.22) + fl * 800.0;

    // Stadium floodlights ignite automatically during Night, Golden Hour, Overcast, Rain, Storm, Snow, or Fog!
    let storm_flood_boost = (cur.sky_darken * 95_000_000.0 + cur.foggy * 45_000_000.0).min(115_000_000.0);
    let target_spot_intensity = (flood_base + storm_flood_boost).min(195_000_000.0);
    for mut spot in &mut spots_q {
        spot.intensity = target_spot_intensity;
    }

    // DistanceFog on MainGameCamera (weather fog visibility & forward sun scatter!)
    let weather_fog = (precip * 0.80 + cur.foggy * 0.95 + smoothstep(0.65, 0.98, cur.cloud_cover) * 0.35)
        .clamp(0.0, 1.0);
    let fog_visibility = if cur.foggy > 0.2 {
        (115.0 * cur.fog_scale.clamp(0.22, 1.0) + 45.0).clamp(58.0, 260.0)
    } else {
        (520.0 * (1.0 - weather_fog * 0.72)).clamp(115.0, 560.0)
    };
    let fog_col = Color::srgba(
        sky_col.x.clamp(0.0, 1.0),
        sky_col.y.clamp(0.0, 1.0),
        sky_col.z.clamp(0.0, 1.0),
        1.0,
    );
    let sun_scatter_alpha = (0.35 * daylight * (1.0 - weather_fog * 0.7)).clamp(0.0, 0.35);
    let desired_fog = DistanceFog {
        color: fog_col,
        directional_light_color: Color::srgba(sun_col.x, sun_col.y, sun_col.z, sun_scatter_alpha),
        directional_light_exponent: 4.0,
        falloff: FogFalloff::from_visibility_squared(fog_visibility),
    };
    if let Ok((cam_e, existing_fog, env_light)) = cam_q.single_mut() {
        if let Some(mut fog) = existing_fog {
            *fog = desired_fog;
        } else {
            commands.entity(cam_e).insert(desired_fog);
        }
        if let Some(mut env) = env_light {
            let base_env = match weather.time_of_day {
                TimeOfDayPreset::Afternoon => 520.0,
                TimeOfDayPreset::GoldenHour => 380.0,
                TimeOfDayPreset::NightLights => 230.0,
            };
            env.intensity = base_env * (1.0 - cur.sky_darken * 0.35) + fl * 320.0;
        }
    }

    // Reactive turf rain-wetness sheen & snow dusting (matching mmorpg `terrain.wgsl` wetness math!)
    if let Some(surf) = surface_mats {
        let wet = cur.wetness;
        let snow_acc = weather.snow_accumulation;
        let apply_turf = |mat: &mut StandardMaterial, base: Vec3, base_rough: f32| {
            let luma = base.dot(Vec3::new(0.299, 0.587, 0.114));
            let mut c = base.lerp(Vec3::splat(luma), wet * 0.22) * (1.0 - wet * 0.18);
            // Subtle crisp snow frosting during Snow games
            c = c.lerp(Vec3::new(0.84, 0.88, 0.93), snow_acc * 0.52);
            mat.base_color = Color::srgb(c.x, c.y, c.z);
            mat.perceptual_roughness = (base_rough * (1.0 - wet * 0.56)).clamp(0.32, 0.96);
        };
        if let Some(mut m) = materials.get_mut(&surf.grass_light) {
            apply_turf(&mut m, surf.grass_light_base, 0.90);
        }
        if let Some(mut m) = materials.get_mut(&surf.grass_dark) {
            apply_turf(&mut m, surf.grass_dark_base, 0.90);
        }
        if let Some(mut m) = materials.get_mut(&surf.apron) {
            apply_turf(&mut m, surf.apron_base, 0.95);
        }
        if let Some(mut m) = materials.get_mut(&surf.home_ez) {
            apply_turf(&mut m, surf.home_ez_base, 0.88);
        }
        if let Some(mut m) = materials.get_mut(&surf.away_ez) {
            apply_turf(&mut m, surf.away_ez_base, 0.88);
        }

        // Sync all 12 volumetric grass shell layers with stadium colors, root-to-tip AO, rain sheen & snow frosting!
        if let Some(bm) = blade_mats {
            let apply_shell_stack = |materials: &mut Assets<StandardMaterial>,
                                     stack: &[Handle<StandardMaterial>],
                                     base: Vec3,
                                     base_rough: f32,
                                     is_painted_bright: bool| {
                let luma = base.dot(Vec3::new(0.299, 0.587, 0.114));
                let mut weathered = base.lerp(Vec3::splat(luma), wet * 0.22) * (1.0 - wet * 0.18);
                weathered = weathered.lerp(Vec3::new(0.84, 0.88, 0.93), snow_acc * 0.52);
                let rough = (base_rough * (1.0 - wet * 0.56)).clamp(0.32, 0.96);
                for (layer, handle) in stack.iter().enumerate() {
                    if let Some(mut m) = materials.get_mut(handle) {
                        let c = weathered * shell_ao_multiplier(layer, is_painted_bright);
                        m.base_color = Color::srgb(
                            c.x.clamp(0.0, 1.0),
                            c.y.clamp(0.0, 1.0),
                            c.z.clamp(0.0, 1.0),
                        );
                        m.perceptual_roughness = rough;
                    }
                }
            };
            apply_shell_stack(&mut materials, &bm.light, surf.grass_light_base, 0.84, false);
            apply_shell_stack(&mut materials, &bm.dark, surf.grass_dark_base, 0.86, false);
            apply_shell_stack(&mut materials, &bm.apron, surf.apron_base, 0.90, false);
            apply_shell_stack(&mut materials, &bm.home_ez, surf.home_ez_base, 0.78, true);
            apply_shell_stack(&mut materials, &bm.away_ez, surf.away_ez_base, 0.78, true);
            apply_shell_stack(
                &mut materials,
                &bm.white_paint,
                Vec3::new(0.95, 0.96, 0.95),
                0.80,
                true,
            );
        }
    }
}

/// Toroidal world-space 3D rain streaks, fluttering snow crystals, and jagged storm lightning bolts!
fn update_precipitation_and_lightning(
    time: Res<Time>,
    mut gizmos: Gizmos,
    settings: Option<Res<GameSettings>>,
    weather: Res<WorldWeatherState>,
    wind: Res<WindState>,
    mut lightning: ResMut<LightningState>,
    mut lightning_writer: MessageWriter<LightningFlashMessage>,
    cam_q: Query<&Transform, With<MainGameCamera>>,
    mut snow_q: Query<(&SnowFlakeParticle, &mut Transform, &mut Visibility), Without<MainGameCamera>>,
) {
    let dt = time.delta_secs();
    let t = time.elapsed_secs();
    let cur = weather.current;
    let cam_pos = cam_q.single().map_or(Vec3::new(0.0, 8.0, 0.0), |tf| tf.translation);

    let daylight = match weather.time_of_day {
        TimeOfDayPreset::Afternoon => 1.0,
        TimeOfDayPreset::GoldenHour => 0.65,
        TimeOfDayPreset::NightLights => 0.45, // Stadium floodlights illuminate rain & snow dramatically!
    };

    let particle_scale = settings
        .as_deref()
        .map_or(WeatherEffectsQuality::High, |s| s.weather_effects)
        .particle_scale();

    // --- 1. TOROIDAL 3D WIND-SLANTED RAIN STREAKS ---
    if cur.rain_rate > 0.02 {
        let count = ((cur.rain_rate * 460.0 * particle_scale) as usize).clamp(16, 480);
        let span_xz = 38.0;
        let span_y = 20.0;
        let fall_speed = 19.0;
        let wind_drift = Vec3::new(wind.velocity.x * 0.42, -fall_speed, wind.velocity.z * 0.42);
        let streak_dir = wind_drift.normalize();
        let streak_len = 0.72 + cur.rain_rate * 0.45;
        let day_l = 0.34 + 0.56 * daylight + lightning.flash * 0.4;
        let alpha = (0.34 + cur.rain_rate * 0.28).clamp(0.15, 0.72);
        let rain_col = Color::srgba(
            (0.68 * day_l).min(1.0),
            (0.79 * day_l).min(1.0),
            (0.95 * day_l).min(1.0),
            alpha,
        );

        for i in 0..count {
            // Deterministic spatial hash per raindrop
            let h1 = ((i as u32).wrapping_mul(747796405).wrapping_add(2891336453)) as f32 / u32::MAX as f32;
            let h2 = ((i as u32).wrapping_mul(277803737).wrapping_add(1013904223)) as f32 / u32::MAX as f32;
            let h3 = ((i as u32).wrapping_mul(1664525).wrapping_add(3266489917)) as f32 / u32::MAX as f32;

            let raw_x = (h1 - 0.5) * span_xz + wind_drift.x * t - cam_pos.x;
            let raw_y = (h2 - 0.5) * span_y + wind_drift.y * t - (cam_pos.y + 3.5);
            let raw_z = (h3 - 0.5) * span_xz + wind_drift.z * t - cam_pos.z;

            let p = Vec3::new(
                cam_pos.x + wrap_centered(raw_x, span_xz),
                (cam_pos.y + 3.5) + wrap_centered(raw_y, span_y),
                cam_pos.z + wrap_centered(raw_z, span_xz),
            );
            if p.y < 0.25 || is_under_stadium_canopy(p.x, p.y, p.z) {
                continue;
            }
            gizmos.line(p, p + streak_dir * streak_len, rain_col);
        }
    }

    // --- 2. TOROIDAL 3D FLUTTERING SNOWFLAKES ---
    let active_flakes = if cur.snow_rate > 0.02 {
        ((cur.snow_rate * 240.0 * particle_scale) as usize).clamp(12, 240)
    } else {
        0
    };
    let snow_span_xz = 40.0;
    let snow_span_y = 18.0;
    for (idx, (flake, mut tf, mut vis)) in snow_q.iter_mut().enumerate() {
        if idx >= active_flakes {
            *vis = Visibility::Hidden;
            continue;
        }
        let flutter_x = (t * 1.4 + flake.phase).sin() * 0.72;
        let flutter_z = (t * 1.1 + flake.phase * 1.63).cos() * 0.72;
        let raw_x = flake.seed_pos.x + wind.velocity.x * 0.45 * t + flutter_x - cam_pos.x;
        let raw_y = flake.seed_pos.y - 2.35 * t - (cam_pos.y + 3.5);
        let raw_z = flake.seed_pos.z + wind.velocity.z * 0.45 * t + flutter_z - cam_pos.z;

        let p = Vec3::new(
            cam_pos.x + wrap_centered(raw_x, snow_span_xz),
            (cam_pos.y + 3.5) + wrap_centered(raw_y, snow_span_y),
            cam_pos.z + wrap_centered(raw_z, snow_span_xz),
        );
        if p.y < 0.15 || is_under_stadium_canopy(p.x, p.y, p.z) {
            *vis = Visibility::Hidden;
            continue;
        }
        *vis = Visibility::Inherited;
        tf.translation = p;
        tf.scale = Vec3::splat(flake.size * (0.65 + 0.45 * cur.snow_rate));
    }

    // --- 3. STORM LIGHTNING BOLTS & SKY FLASH ---
    lightning.flash = (lightning.flash - dt * 4.2).max(0.0);
    lightning.active_bolt_timer = (lightning.active_bolt_timer - dt).max(0.0);

    if cur.rain_rate > 0.62 && cur.cloud_cover > 0.70 {
        lightning.next_strike_timer -= dt;
        if lightning.next_strike_timer <= 0.0 {
            let mut rng = rand::rng();
            lightning.next_strike_timer = rng.random_range(5.5..14.5);
            lightning.flash = 1.0;
            lightning.active_bolt_timer = 0.24;

            // Spawn jagged 9-segment bolt + 2 forks beyond the stadium bowl!
            let angle = rng.random_range(0.0..std::f32::consts::TAU);
            let dist = rng.random_range(115.0..205.0);
            let strike_base = Vec3::new(angle.cos() * dist, 0.0, angle.sin() * dist);
            let top = strike_base + Vec3::Y * 145.0;

            lightning.bolt_segments.clear();
            let steps = 9;
            let mut prev = top;
            for step in 1..=steps {
                let frac = step as f32 / steps as f32;
                let jitter_scale = 7.0 * (1.0 - 0.4 * frac);
                let next = if step == steps {
                    strike_base
                } else {
                    top.lerp(strike_base, frac)
                        + Vec3::new(
                            rng.random_range(-jitter_scale..jitter_scale),
                            0.0,
                            rng.random_range(-jitter_scale..jitter_scale),
                        )
                };
                lightning.bolt_segments.push((prev, next, false));

                // Fork branches at steps 3 and 5
                if step == 3 || step == 5 {
                    let mut b_prev = next;
                    let b_dir = Vec3::new(
                        rng.random_range(-1.0..1.0),
                        -0.85,
                        rng.random_range(-1.0..1.0),
                    )
                    .normalize();
                    for _ in 0..3 {
                        let b_next = b_prev + b_dir * rng.random_range(7.0..13.0)
                            + Vec3::new(rng.random_range(-3.0..3.0), 0.0, rng.random_range(-3.0..3.0));
                        lightning.bolt_segments.push((b_prev, b_next, true));
                        b_prev = b_next;
                    }
                }
                prev = next;
            }

            lightning_writer.write(LightningFlashMessage {
                intensity: 1.0,
                distance_m: dist,
            });
        }
    }

    if lightning.active_bolt_timer > 0.0 {
        let fade = (lightning.active_bolt_timer / 0.24).clamp(0.0, 1.0);
        let core_col = Color::srgba(0.92, 0.96, 1.0, fade);
        let branch_col = Color::srgba(0.62, 0.80, 1.0, fade * 0.72);
        for &(a, b, is_branch) in &lightning.bolt_segments {
            let col = if is_branch { branch_col } else { core_col };
            gizmos.line(a, b, col);
            if !is_branch {
                // Slightly offset twin stroke so the main bolt reads thick & luminous from midfield!
                gizmos.line(a + Vec3::X * 0.35, b + Vec3::X * 0.35, branch_col);
                gizmos.line(a - Vec3::X * 0.35, b - Vec3::X * 0.35, branch_col);
            }
        }
    }
}
