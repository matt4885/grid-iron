use std::collections::HashSet;

use avian3d::prelude::*;
use bevy::asset::RenderAssetUsages;
use bevy::gltf::GltfMaterialName;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::light::{CascadeShadowConfigBuilder, NotShadowCaster};
use bevy::math::Affine2;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use gridiron_core::*;

use crate::grass::{spawn_3d_grass_field, update_grass_chunk_lod};
use crate::midfield::build_team_midfield_crest_image;

pub struct FieldPlugin;

impl Plugin for FieldPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ActiveStadiumState>()
            .add_systems(Startup, spawn_field_and_stadium)
            .add_systems(
                Update,
                (
                    update_scrimmage_markers,
                    sync_field_team_colors,
                    sync_stadium_architecture,
                    sync_stadium_team_materials,
                    update_grass_chunk_lod,
                ),
            );
    }
}

#[derive(Resource, Default)]
struct ActiveStadiumState {
    loaded_stadium_id: String,
    synced_team_key: Option<(String, String, String)>,
}

#[derive(Component)]
pub struct TurfGround;

#[derive(Component)]
pub struct StadiumSunLight;

#[derive(Component)]
pub struct StadiumFillLight;

#[derive(Component)]
pub struct StadiumFloodSpot;

#[derive(Component)]
pub struct StadiumArchitectureRoot;

/// Deterministic hash in `[-1.0, 1.0]` for crisp procedural turf grain & normal maps.
#[inline]
fn turf_hash(x: u32, y: u32, seed: u32) -> f32 {
    let mut h = x
        .wrapping_mul(374_761_393)
        .wrapping_add(y.wrapping_mul(668_265_263))
        .wrapping_add(seed.wrapping_mul(1_442_695_041));
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    ((h & 0xFFFF) as f32 / 32767.5) - 1.0
}

/// Generates a clean, crisp seamless tileable stadium turf understory & fine micro-normal map
/// that sits directly beneath the 12 Rocket-League volumetric grass shells and carries the far-field.
fn create_procedural_turf_textures(
    images: &mut Assets<Image>,
) -> (Handle<Image>, Handle<Image>) {
    let size: u32 = 256;
    let mut albedo_bytes = vec![0u8; (size * size * 4) as usize];
    let mut normal_bytes = vec![0u8; (size * size * 4) as usize];
    let mut heights = vec![0.0_f32; (size * size) as usize];

    for y in 0..size {
        for x in 0..size {
            // Fine, uniform manicured sports-turf grain (no painterly streaks or noisy blobs!)
            let fine = turf_hash(x, y, 11) * 0.45;
            let tuft = turf_hash(x / 2, y / 2, 29) * 0.30;
            let soft = turf_hash(x / 8, y / 8, 53) * 0.12;
            let h = fine + tuft + soft;
            heights[(y * size + x) as usize] = h;

            // Grounded rich turf base so the 12 sunlit volumetric grass shells pop cleanly above it
            let shade = (0.86 + h * 0.085).clamp(0.72, 0.98);
            let r = (shade * 0.96 * 255.0).clamp(0.0, 255.0) as u8;
            let g = (shade * 1.02 * 255.0).clamp(0.0, 255.0) as u8;
            let b = (shade * 0.92 * 255.0).clamp(0.0, 255.0) as u8;
            let idx = ((y * size + x) * 4) as usize;
            albedo_bytes[idx] = r;
            albedo_bytes[idx + 1] = g;
            albedo_bytes[idx + 2] = b;
            albedo_bytes[idx + 3] = 255;
        }
    }

    for y in 0..size {
        for x in 0..size {
            let xm = (x + size - 1) % size;
            let xp = (x + 1) % size;
            let ym = (y + size - 1) % size;
            let yp = (y + 1) % size;
            let dx = (heights[(y * size + xp) as usize] - heights[(y * size + xm) as usize]) * 0.80;
            let dy = (heights[(yp * size + x) as usize] - heights[(ym * size + x) as usize]) * 0.80;
            let n = Vec3::new(-dx, -dy, 1.0).normalize();
            let idx = ((y * size + x) * 4) as usize;
            normal_bytes[idx] = ((n.x * 0.5 + 0.5) * 255.0).clamp(0.0, 255.0) as u8;
            normal_bytes[idx + 1] = ((n.y * 0.5 + 0.5) * 255.0).clamp(0.0, 255.0) as u8;
            normal_bytes[idx + 2] = ((n.z * 0.5 + 0.5) * 255.0).clamp(0.0, 255.0) as u8;
            normal_bytes[idx + 3] = 255;
        }
    }

    let mut make_repeating = |data: Vec<u8>, format: TextureFormat| {
        let mut img = Image::new(
            Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            data,
            format,
            RenderAssetUsages::RENDER_WORLD,
        );
        img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: ImageAddressMode::Repeat,
            address_mode_v: ImageAddressMode::Repeat,
            mag_filter: ImageFilterMode::Linear,
            min_filter: ImageFilterMode::Linear,
            mipmap_filter: ImageFilterMode::Linear,
            anisotropy_clamp: 8,
            ..default()
        });
        images.add(img)
    };

    let albedo_handle = make_repeating(albedo_bytes, TextureFormat::Rgba8UnormSrgb);
    let normal_handle = make_repeating(normal_bytes, TextureFormat::Rgba8Unorm);
    (albedo_handle, normal_handle)
}

/// Stores handles to turf/apron/endzone/midfield materials so `WeatherPlugin` can smoothly apply
/// rain wetness darkening & snow frosting on top of the active PGFL teams' custom field colors!
#[derive(Resource, Default)]
pub struct FieldSurfaceMaterials {
    pub grass_light: Handle<StandardMaterial>,
    pub grass_dark: Handle<StandardMaterial>,
    pub apron: Handle<StandardMaterial>,
    pub home_ez: Handle<StandardMaterial>,
    pub away_ez: Handle<StandardMaterial>,
    pub midfield_base: Handle<StandardMaterial>,
    pub midfield_tip: Handle<StandardMaterial>,
    pub midfield_team_id: String,
    pub grass_light_base: Vec3,
    pub grass_dark_base: Vec3,
    pub apron_base: Vec3,
    pub home_ez_base: Vec3,
    pub away_ez_base: Vec3,
}

#[derive(Component)]
pub struct LineOfScrimmageMarker;

#[derive(Component)]
pub struct FirstDownMarker;

/// Explicit defensive special-teams formation override chosen from the playbook or audibles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DefensiveStCall {
    /// Automatically matches Punt Return / FG Block on kick snaps, or base defense on scrimmage.
    #[default]
    Auto,
    PuntReturn,
    FgBlock,
    BaseDefense,
}

/// Shared resource holding the active game rules, playbook library, PGFL league teams,
/// live match box-score stats, and selected plays.
#[derive(Resource)]
pub struct MatchState {
    pub rules: GameRulesState,
    pub playbooks: PlaybookLibrary,
    pub league: LeagueLibrary,
    pub home_team_idx: usize,
    pub away_team_idx: usize,
    pub stadium_idx: usize,
    pub stats: MatchStats,
    pub offensive_play_idx: usize,
    pub defensive_play_idx: usize,
    pub defensive_st_call: DefensiveStCall,
    pub last_headline: String,
    pub play_dead_timer: f32,
    pub show_play_art: bool,
    pub play_flipped: bool,
}

impl Default for MatchState {
    fn default() -> Self {
        Self::new()
    }
}

impl MatchState {
    pub fn new() -> Self {
        let playbooks = PlaybookLibrary::load_or_embedded();
        let league = LeagueLibrary::load_or_embedded();
        let default_stadium = stadium_index_by_id(&league.team_by_index(0).home_stadium_id);
        Self {
            rules: GameRulesState::new(),
            playbooks,
            league,
            home_team_idx: 0, // Iron City Forgers
            away_team_idx: 1, // Bayou Vipers
            stadium_idx: default_stadium,
            stats: MatchStats::default(),
            offensive_play_idx: 1, // Quick Slants
            defensive_play_idx: 0, // Cover 2 Zone
            defensive_st_call: DefensiveStCall::Auto,
            last_headline: "OPENING KICKOFF — AIM [A/D], HOLD [SPACE/LMB] TO KICK".to_string(),
            play_dead_timer: 0.0,
            show_play_art: true,
            play_flipped: false,
        }
    }

    pub fn active_stadium(&self) -> &'static StadiumDefinition {
        &PGFL_STADIUMS[self.stadium_idx % PGFL_STADIUMS.len()]
    }

    pub fn set_stadium_idx(&mut self, idx: usize) {
        self.stadium_idx = idx % PGFL_STADIUMS.len();
    }

    pub fn home_team(&self) -> &TeamDefinition {
        self.league.team_by_index(self.home_team_idx)
    }

    pub fn away_team(&self) -> &TeamDefinition {
        self.league.team_by_index(self.away_team_idx)
    }

    pub fn team(&self, side: TeamSide) -> &TeamDefinition {
        match side {
            TeamSide::Home => self.home_team(),
            TeamSide::Away => self.away_team(),
        }
    }

    pub fn team_abbr(&self, side: TeamSide) -> &str {
        &self.team(side).abbr
    }

    pub fn set_teams(&mut self, home_idx: usize, away_idx: usize) {
        let n = self.league.teams.len().max(1);
        self.home_team_idx = home_idx % n;
        self.away_team_idx = away_idx % n;
    }

    /// Replaces generic `HOME` / `AWAY` tokens in rulebook headlines with active PGFL team abbreviations.
    pub fn format_headline(&self, raw: String) -> String {
        raw.replace("HOME", &self.home_team().abbr)
            .replace("AWAY", &self.away_team().abbr)
    }

    pub fn start_new_match(&mut self, config: MatchConfig) {
        self.rules = GameRulesState::from_config(config);
        self.stats = MatchStats::default();
        self.offensive_play_idx = 1;
        self.defensive_play_idx = 0;
        self.defensive_st_call = DefensiveStCall::Auto;
        self.play_dead_timer = 0.0;
        self.play_flipped = false;
        self.last_headline =
            "OPENING KICKOFF — AIM [A/D], HOLD [SPACE/LMB] TO KICK".to_string();
    }

    pub fn active_offensive_play_resolved(&self) -> PlayDefinition {
        let base = self.active_offensive_play();
        if self.play_flipped && !self.rules.snap_kind.is_kick_play() {
            base.flipped()
        } else {
            base.clone()
        }
    }

    pub fn active_defensive_play_resolved(&self) -> PlayDefinition {
        let base = self.active_defensive_play();
        if self.play_flipped && !self.rules.snap_kind.is_kick_play() {
            base.flipped()
        } else {
            base.clone()
        }
    }

    pub fn active_offensive_play(&self) -> &PlayDefinition {
        match self.rules.snap_kind {
            SnapKind::Kickoff { .. } => self.playbooks.offense_by_id("kickoff"),
            SnapKind::Punt => self.playbooks.offense_by_id("punt"),
            SnapKind::FieldGoal | SnapKind::ExtraPointKick => {
                self.playbooks.offense_by_id("field_goal")
            }
            _ => {
                let list = self.playbooks.scrimmage_offense();
                list[self.offensive_play_idx % list.len()]
            }
        }
    }

    pub fn active_defensive_play(&self) -> &PlayDefinition {
        match self.rules.snap_kind {
            SnapKind::Kickoff { .. } => self.playbooks.defense_by_id("kick_return"),
            SnapKind::Punt => match self.defensive_st_call {
                DefensiveStCall::Auto | DefensiveStCall::PuntReturn => {
                    self.playbooks.defense_by_id("punt_return")
                }
                DefensiveStCall::FgBlock => self.playbooks.defense_by_id("fg_block"),
                DefensiveStCall::BaseDefense => {
                    let list = self.playbooks.scrimmage_defense();
                    list[self.defensive_play_idx % list.len()]
                }
            },
            SnapKind::FieldGoal | SnapKind::ExtraPointKick => match self.defensive_st_call {
                DefensiveStCall::Auto | DefensiveStCall::FgBlock => {
                    self.playbooks.defense_by_id("fg_block")
                }
                DefensiveStCall::PuntReturn => self.playbooks.defense_by_id("punt_return"),
                DefensiveStCall::BaseDefense => {
                    let list = self.playbooks.scrimmage_defense();
                    list[self.defensive_play_idx % list.len()]
                }
            },
            _ => match self.defensive_st_call {
                DefensiveStCall::PuntReturn => self.playbooks.defense_by_id("punt_return"),
                DefensiveStCall::FgBlock => self.playbooks.defense_by_id("fg_block"),
                DefensiveStCall::Auto | DefensiveStCall::BaseDefense => {
                    let list = self.playbooks.scrimmage_defense();
                    list[self.defensive_play_idx % list.len()]
                }
            },
        }
    }
}

fn spawn_field_and_stadium(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: Option<ResMut<Assets<Image>>>,
) {
    // Stylized sky / clear color (dynamically updated by WeatherPlugin)
    commands.insert_resource(ClearColor(Color::srgb(0.45, 0.70, 0.94)));

    // Stadium sun directional light + 4-cascade shadow maps covering the entire 120-yard field!
    commands.spawn((
        StadiumSunLight,
        DirectionalLight {
            illuminance: 24_000.0,
            shadow_maps_enabled: true,
            shadow_depth_bias: 0.03,
            shadow_normal_bias: 1.4,
            ..default()
        },
        CascadeShadowConfigBuilder {
            num_cascades: 4,
            minimum_distance: 0.5,
            maximum_distance: 155.0,
            first_cascade_far_bound: 14.0,
            overlap_proportion: 0.25,
        }
        .build(),
        Transform::from_xyz(35.0, 65.0, 28.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    // Soft opposite fill light so shaded sides of stylized players stay crisp & legible
    commands.spawn((
        StadiumFillLight,
        DirectionalLight {
            illuminance: 5_000.0,
            color: Color::srgb(0.75, 0.85, 1.0),
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(-30.0, 35.0, -35.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    // Four towering corner stadium floodlight spotlights (ramped dynamically at GoldenHour / Night / Storm!)
    for sx in [-1.0_f32, 1.0] {
        for sz in [-1.0_f32, 1.0] {
            commands.spawn((
                StadiumFloodSpot,
                SpotLight {
                    intensity: 15_000_000.0,
                    range: 240.0,
                    outer_angle: 1.05,
                    inner_angle: 0.55,
                    color: Color::srgb(1.0, 0.96, 0.88),
                    shadow_maps_enabled: false,
                    ..default()
                },
                Transform::from_xyz(sx * 46.5, 45.5, sz * 70.5).looking_at(Vec3::ZERO, Vec3::Y),
            ));
        }
    }

    // Static physics turf plane (oversized so players/ball outside sidelines still stay on ground)
    commands.spawn((
        TurfGround,
        RigidBody::Static,
        Collider::cuboid(FIELD_WIDTH_M + 40.0, 1.0, FIELD_TOTAL_LENGTH_M + 40.0),
        Friction::new(0.75),
        Restitution::new(0.15),
        Transform::from_xyz(0.0, -0.5, 0.0),
    ));

    // Procedural PBR grass albedo + blade normal textures (tiled seamlessly across turf & end zones!)
    let turf_textures = images
        .as_deref_mut()
        .map(create_procedural_turf_textures);
    let make_turf_mat = |materials: &mut Assets<StandardMaterial>,
                         base_color: Color,
                         roughness: f32,
                         tile_scale: Vec2| {
        let (base_color_texture, normal_map_texture) = match &turf_textures {
            Some((a, n)) => (Some(a.clone()), Some(n.clone())),
            None => (None, None),
        };
        materials.add(StandardMaterial {
            base_color,
            base_color_texture,
            normal_map_texture,
            perceptual_roughness: roughness,
            reflectance: 0.32,
            uv_transform: Affine2::from_scale(tile_scale),
            ..default()
        })
    };

    // Outer stadium apron / sideline turf (extends cleanly beneath stadium bowl walls)
    let apron_mat = make_turf_mat(
        &mut materials,
        Color::srgb(0.13, 0.34, 0.14),
        0.94,
        Vec2::new(44.0, 74.0),
    );
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(
            FIELD_WIDTH_M + 86.0,
            FIELD_TOTAL_LENGTH_M + 86.0,
        ))),
        MeshMaterial3d(apron_mat.clone()),
        Transform::from_xyz(0.0, -0.015, 0.0),
    ));

    // Alternating 5-yard mowed grass strips across the 100-yard playing field
    let grass_light = make_turf_mat(
        &mut materials,
        Color::srgb(0.20, 0.52, 0.21),
        0.88,
        Vec2::new(26.0, 2.5),
    );
    let grass_dark = make_turf_mat(
        &mut materials,
        Color::srgb(0.16, 0.44, 0.17),
        0.90,
        Vec2::new(26.0, 2.5),
    );

    let strip_len = yards_to_meters(5.0);
    let strip_mesh = meshes.add(Plane3d::default().mesh().size(FIELD_WIDTH_M, strip_len));
    for i in 0..20 {
        let abs_yard_center = (i as f32) * 5.0 + 2.5;
        let z = abs_yard_to_z(abs_yard_center);
        let mat = if i % 2 == 0 {
            grass_light.clone()
        } else {
            grass_dark.clone()
        };
        commands.spawn((
            Mesh3d(strip_mesh.clone()),
            MeshMaterial3d(mat),
            Transform::from_xyz(0.0, 0.0, z),
        ));
    }

    // End zones (clean, smoothly painted satin stadium finish — zero noisy turf speckling!)
    let home_ez_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.09, 0.22, 0.46),
        perceptual_roughness: 0.78,
        reflectance: 0.28,
        ..default()
    });
    let away_ez_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.58, 0.11, 0.15),
        perceptual_roughness: 0.78,
        reflectance: 0.28,
        ..default()
    });

    // Save surface handles so WeatherPlugin and team-color syncing can update turf & crest live!
    let midfield_base_mat = materials.add(StandardMaterial {
        base_color: Color::srgba(1.0, 1.0, 1.0, 0.0),
        alpha_mode: AlphaMode::Mask(0.5),
        perceptual_roughness: 0.80,
        reflectance: 0.25,
        ..default()
    });
    let midfield_tip_mat = materials.add(StandardMaterial {
        base_color: Color::srgba(1.0, 1.0, 1.0, 0.0),
        alpha_mode: AlphaMode::Mask(0.45),
        perceptual_roughness: 0.82,
        reflectance: 0.25,
        ..default()
    });
    commands.insert_resource(FieldSurfaceMaterials {
        grass_light: grass_light.clone(),
        grass_dark: grass_dark.clone(),
        apron: apron_mat,
        home_ez: home_ez_mat.clone(),
        away_ez: away_ez_mat.clone(),
        midfield_base: midfield_base_mat.clone(),
        midfield_tip: midfield_tip_mat.clone(),
        midfield_team_id: String::new(),
        grass_light_base: Vec3::new(0.19, 0.50, 0.20),
        grass_dark_base: Vec3::new(0.16, 0.44, 0.17),
        apron_base: Vec3::new(0.13, 0.34, 0.14),
        home_ez_base: Vec3::new(0.09, 0.21, 0.44),
        away_ez_base: Vec3::new(0.05, 0.34, 0.22),
    });
    let ez_mesh = meshes.add(Plane3d::default().mesh().size(FIELD_WIDTH_M, ENDZONE_DEPTH_M));
    commands.spawn((
        Mesh3d(ez_mesh.clone()),
        MeshMaterial3d(home_ez_mat),
        Transform::from_xyz(0.0, 0.002, abs_yard_to_z(-5.0)),
    ));
    commands.spawn((
        Mesh3d(ez_mesh),
        MeshMaterial3d(away_ez_mat),
        Transform::from_xyz(0.0, 0.002, abs_yard_to_z(105.0)),
    ));

    // White painted lines
    let white_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.95, 0.96, 0.95),
        perceptual_roughness: 0.85,
        ..default()
    });

    // Sidelines
    let sideline_mesh = meshes.add(Cuboid::new(0.28, 0.012, FIELD_TOTAL_LENGTH_M + 0.56));
    for side in [-1.0_f32, 1.0] {
        commands.spawn((
            Mesh3d(sideline_mesh.clone()),
            MeshMaterial3d(white_mat.clone()),
            Transform::from_xyz(side * (FIELD_HALF_WIDTH_M + 0.14), 0.006, 0.0),
        ));
    }

    // End lines & Goal lines & 5-yard lines
    let full_line_mesh = meshes.add(Cuboid::new(FIELD_WIDTH_M, 0.012, 0.14));
    let thick_line_mesh = meshes.add(Cuboid::new(FIELD_WIDTH_M, 0.014, 0.26));
    for yd in (-10..=110).step_by(5) {
        if yd == -5 || yd == 105 {
            continue;
        }
        let z = abs_yard_to_z(yd as f32);
        let mesh = if yd == -10 || yd == 0 || yd == 50 || yd == 100 || yd == 110 {
            thick_line_mesh.clone()
        } else {
            full_line_mesh.clone()
        };
        commands.spawn((
            Mesh3d(mesh),
            MeshMaterial3d(white_mat.clone()),
            Transform::from_xyz(0.0, 0.007, z),
        ));
    }

    // Hash marks & 1-yard sideline tick marks every 1 yard between goal lines
    let hash_mesh = meshes.add(Cuboid::new(0.55, 0.011, 0.10));
    let sideline_tick_mesh = meshes.add(Cuboid::new(0.45, 0.011, 0.09));
    for yd in 1..100 {
        if yd % 5 == 0 {
            continue;
        }
        let z = abs_yard_to_z(yd as f32);
        for side in [-1.0_f32, 1.0] {
            commands.spawn((
                Mesh3d(hash_mesh.clone()),
                MeshMaterial3d(white_mat.clone()),
                Transform::from_xyz(side * HASH_OFFSET_M, 0.006, z),
            ));
            commands.spawn((
                Mesh3d(sideline_tick_mesh.clone()),
                MeshMaterial3d(white_mat.clone()),
                Transform::from_xyz(side * (FIELD_HALF_WIDTH_M - 0.55), 0.006, z),
            ));
        }
    }

    // Crisp painted varsity yard-line numbers (10, 20, 30, 40, 50, 40, 30, 20, 10) + directional arrows
    spawn_yard_numbers(&mut commands, &mut meshes, white_mat.clone());

    // Bright orange end-zone corner pylons (4 goal-line corners + 4 back-endline corners)
    let pylon_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(1.0, 0.42, 0.04),
        emissive: LinearRgba::new(0.18, 0.05, 0.0, 1.0),
        perceptual_roughness: 0.6,
        ..default()
    });
    let pylon_mesh = meshes.add(Cuboid::new(0.11, 0.46, 0.11));
    for side in [-1.0_f32, 1.0] {
        for z_yd in [-10.0_f32, 0.0, 100.0, 110.0] {
            commands.spawn((
                Mesh3d(pylon_mesh.clone()),
                MeshMaterial3d(pylon_mat.clone()),
                Transform::from_xyz(
                    side * (FIELD_HALF_WIDTH_M + 0.18),
                    0.23,
                    abs_yard_to_z(z_yd),
                ),
            ));
        }
    }

    // Sideline coaching boxes (between the 25-yard lines)
    let box_len = yards_to_meters(50.0);
    let coach_line_mesh = meshes.add(Cuboid::new(0.16, 0.011, box_len));
    let coach_end_mesh = meshes.add(Cuboid::new(2.2, 0.011, 0.16));
    for side in [-1.0_f32, 1.0] {
        commands.spawn((
            Mesh3d(coach_line_mesh.clone()),
            MeshMaterial3d(white_mat.clone()),
            Transform::from_xyz(side * (FIELD_HALF_WIDTH_M + 2.4), 0.005, 0.0),
        ));
        for end_z in [-box_len * 0.5, box_len * 0.5] {
            commands.spawn((
                Mesh3d(coach_end_mesh.clone()),
                MeshMaterial3d(white_mat.clone()),
                Transform::from_xyz(side * (FIELD_HALF_WIDTH_M + 1.3), 0.005, end_z),
            ));
        }
    }

    // Custom Team-Branded Midfield Shield Crest (ground paint + volumetric grass-tip stencil!)
    let crest_mesh = meshes.add(Plane3d::default().mesh().size(9.4, 9.4));
    let crest_rot = Quat::from_rotation_y(std::f32::consts::PI);
    commands.spawn((
        Mesh3d(crest_mesh.clone()),
        MeshMaterial3d(midfield_base_mat),
        Transform::from_xyz(0.0, 0.0085, 0.0).with_rotation(crest_rot),
        NotShadowCaster,
    ));
    commands.spawn((
        Mesh3d(crest_mesh),
        MeshMaterial3d(midfield_tip_mat),
        Transform::from_xyz(0.0, 0.0452, 0.0).with_rotation(crest_rot),
        NotShadowCaster,
    ));

    // Dynamic Line of Scrimmage (crisp broadcast electric blue) and First Down (broadcast gold) markers
    let los_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.14, 0.60, 1.0),
        emissive: LinearRgba::new(0.18, 0.72, 1.85, 1.0),
        perceptual_roughness: 0.5,
        ..default()
    });
    let fd_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(1.0, 0.86, 0.14),
        emissive: LinearRgba::new(1.55, 1.15, 0.08, 1.0),
        perceptual_roughness: 0.5,
        ..default()
    });
    let marker_mesh = meshes.add(Cuboid::new(FIELD_WIDTH_M, 0.018, 0.22));
    commands.spawn((
        LineOfScrimmageMarker,
        Mesh3d(marker_mesh.clone()),
        MeshMaterial3d(los_mat),
        Transform::from_xyz(0.0, 0.048, 0.0),
    ));
    commands.spawn((
        FirstDownMarker,
        Mesh3d(marker_mesh),
        MeshMaterial3d(fd_mat),
        Transform::from_xyz(0.0, 0.048, 0.0),
    ));

    // Rocket-League-style 12-layer volumetric shell-textured grass covering the entire stadium!
    spawn_3d_grass_field(
        &mut commands,
        &mut meshes,
        &mut materials,
        images.as_deref_mut(),
    );

    // Goalposts at both end lines (with real physics colliders!)
    let post_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.98, 0.82, 0.10),
        metallic: 0.25,
        perceptual_roughness: 0.35,
        ..default()
    });
    spawn_goalpost(&mut commands, &mut meshes, post_mat.clone(), -FIELD_HALF_LENGTH_M);
    spawn_goalpost(&mut commands, &mut meshes, post_mat, FIELD_HALF_LENGTH_M);

    // Stylized PGFL Signature Stadium (hot-swappable at runtime via `sync_stadium_architecture`!)
    let default_stadium = &PGFL_STADIUMS[0];
    let stadium_scene =
        asset_server.load(GltfAssetLabel::Scene(0).from_asset(default_stadium.model_path));
    commands.spawn((
        StadiumArchitectureRoot,
        WorldAssetRoot(stadium_scene),
        Transform::IDENTITY,
    ));
    commands.insert_resource(ActiveStadiumState {
        loaded_stadium_id: default_stadium.id.to_string(),
        synced_team_key: None,
    });
}

fn spawn_yard_numbers(
    commands: &mut Commands,
    meshes: &mut ResMut<Assets<Mesh>>,
    mat: Handle<StandardMaterial>,
) {
    // Regulation-proportioned painted block numerals (~2 yds tall x 1.25 yds wide per digit)
    let digit_h = yards_to_meters(2.0);
    let digit_w = yards_to_meters(1.22);
    let gap = yards_to_meters(0.36);
    let x_offset = FIELD_HALF_WIDTH_M - yards_to_meters(8.2);
    let paint_y = 0.009;

    // 9 yard lines: 10, 20, 30, 40, 50, 40, 30, 20, 10
    for abs_yd in (10..=90).step_by(10) {
        let display_num = if abs_yd <= 50 { abs_yd } else { 100 - abs_yd };
        let tens_digit = (display_num / 10) as u8;
        let ones_digit = 0_u8;
        let z_center = abs_yard_to_z(abs_yd as f32);

        // Goal-line arrow direction in world Z: -1 toward Home GL (0), +1 toward Away GL (100), 0 at 50
        let arrow_world_z: f32 = if abs_yd < 50 {
            -1.0
        } else if abs_yd > 50 {
            1.0
        } else {
            0.0
        };

        for side in [-1.0_f32, 1.0] {
            // Basis so digits read right-side-up from each sideline:
            //   -X sideline (side = -1): top -> +X, left-to-right -> +Z
            //   +X sideline (side = +1): top -> -X, left-to-right -> -Z
            let up_x = -side;
            let right_z = -side;
            let center_x = side * x_offset;

            // Left digit (tens) sits at negative local-right, right digit ('0') sits at positive local-right
            let left_u0 = -(digit_w + gap * 0.5);
            let right_u0 = gap * 0.5;

            spawn_block_digit(
                commands,
                meshes,
                mat.clone(),
                tens_digit,
                center_x,
                z_center,
                paint_y,
                left_u0,
                digit_w,
                digit_h,
                right_z,
                up_x,
            );
            spawn_block_digit(
                commands,
                meshes,
                mat.clone(),
                ones_digit,
                center_x,
                z_center,
                paint_y,
                right_u0,
                digit_w,
                digit_h,
                right_z,
                up_x,
            );

            // Directional goal-line triangle arrow next to 10, 20, 30, 40
            if arrow_world_z != 0.0 {
                // Convert world Z arrow side into local u coordinate
                let arrow_u_sign = arrow_world_z * right_z;
                let arrow_u = arrow_u_sign * (digit_w + gap * 0.5 + 0.52);
                let arrow_x = center_x + up_x * (digit_h * 0.20);
                let arrow_z = z_center + right_z * arrow_u;

                // Crisp stepped triangle pointing along arrow_world_z
                for step in 0..3 {
                    let s = step as f32;
                    let bar_h = 0.48 - s * 0.14;
                    let bar_w = 0.14;
                    let z_off = arrow_world_z * (s * 0.13);
                    commands.spawn((
                        Mesh3d(meshes.add(Cuboid::new(bar_h, 0.011, bar_w))),
                        MeshMaterial3d(mat.clone()),
                        Transform::from_xyz(arrow_x, paint_y, arrow_z + z_off),
                    ));
                }
            }
        }
    }
}

/// Spawns crisp athletic block-varsity strokes for digits `0..=5` directly onto the field plane.
fn spawn_block_digit(
    commands: &mut Commands,
    meshes: &mut ResMut<Assets<Mesh>>,
    mat: Handle<StandardMaterial>,
    digit: u8,
    center_x: f32,
    center_z: f32,
    y: f32,
    u_origin: f32,
    w: f32,
    h: f32,
    right_z: f32,
    up_x: f32,
) {
    // Normalized [0..1] x [0..1] stroke rectangles: (u0, v0, u1, v1)
    let t = 0.23_f32;
    let rects: &[(f32, f32, f32, f32)] = match digit {
        0 => &[
            (0.0, 1.0 - t, 1.0, 1.0),
            (0.0, 0.0, 1.0, t),
            (0.0, 0.0, t, 1.0),
            (1.0 - t, 0.0, 1.0, 1.0),
        ],
        1 => &[
            (0.40, 0.0, 0.40 + t, 1.0),
            (0.14, 1.0 - t, 0.44, 1.0),
            (0.12, 0.0, 0.90, t),
        ],
        2 => &[
            (0.0, 1.0 - t, 1.0, 1.0),
            (1.0 - t, 0.44, 1.0, 1.0),
            (0.0, 0.40, 1.0, 0.40 + t),
            (0.0, 0.0, t, 0.56),
            (0.0, 0.0, 1.0, t),
        ],
        3 => &[
            (0.0, 1.0 - t, 1.0, 1.0),
            (0.18, 0.40, 1.0, 0.40 + t),
            (0.0, 0.0, 1.0, t),
            (1.0 - t, 0.0, 1.0, 1.0),
        ],
        4 => &[
            (0.0, 0.40, t, 1.0),
            (0.0, 0.36, 1.0, 0.36 + t),
            (1.0 - t, 0.0, 1.0, 1.0),
        ],
        5 => &[
            (0.0, 1.0 - t, 1.0, 1.0),
            (0.0, 0.44, t, 1.0),
            (0.0, 0.40, 1.0, 0.40 + t),
            (1.0 - t, 0.0, 1.0, 0.56),
            (0.0, 0.0, 1.0, t),
        ],
        _ => &[],
    };

    for &(u0, v0, u1, v1) in rects {
        let su = (u1 - u0) * w;
        let sv = (v1 - v0) * h;
        let u_mid = u_origin + (u0 + u1) * 0.5 * w;
        // Center vertically around center_x (-0.5..+0.5 of digit height)
        let v_mid = ((v0 + v1) * 0.5 - 0.5) * h;

        let wx = center_x + up_x * v_mid;
        let wz = center_z + right_z * u_mid;
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::new(sv, 0.011, su))),
            MeshMaterial3d(mat.clone()),
            Transform::from_xyz(wx, y, wz),
        ));
    }
}

fn spawn_goalpost(
    commands: &mut Commands,
    meshes: &mut ResMut<Assets<Mesh>>,
    mat: Handle<StandardMaterial>,
    endline_z: f32,
) {
    let dir = endline_z.signum();
    let base_z = endline_z + dir * 1.4;
    let crossbar_y = GOALPOST_CROSSBAR_HEIGHT_M;
    let upright_h = GOALPOST_UPRIGHT_TOP_M - crossbar_y;
    let half_w = GOALPOST_WIDTH_M * 0.5;

    // Main vertical support post behind endline
    commands.spawn((
        RigidBody::Static,
        Collider::cylinder(0.14, crossbar_y),
        Mesh3d(meshes.add(Cylinder::new(0.14, crossbar_y))),
        MeshMaterial3d(mat.clone()),
        Transform::from_xyz(0.0, crossbar_y * 0.5, base_z),
    ));

    // Gooseneck reaching to endline
    commands.spawn((
        RigidBody::Static,
        Collider::cuboid(0.20, 0.20, 1.5),
        Mesh3d(meshes.add(Cuboid::new(0.20, 0.20, 1.5))),
        MeshMaterial3d(mat.clone()),
        Transform::from_xyz(0.0, crossbar_y, endline_z + dir * 0.7),
    ));

    // Crossbar
    commands.spawn((
        RigidBody::Static,
        Collider::cuboid(GOALPOST_WIDTH_M, 0.16, 0.16),
        Mesh3d(meshes.add(Cuboid::new(GOALPOST_WIDTH_M, 0.16, 0.16))),
        MeshMaterial3d(mat.clone()),
        Transform::from_xyz(0.0, crossbar_y, endline_z),
    ));

    // Left & Right uprights
    for side in [-1.0_f32, 1.0] {
        commands.spawn((
            RigidBody::Static,
            Collider::cylinder(0.08, upright_h),
            Mesh3d(meshes.add(Cylinder::new(0.08, upright_h))),
            MeshMaterial3d(mat.clone()),
            Transform::from_xyz(side * half_w, crossbar_y + upright_h * 0.5, endline_z),
        ));
    }
}

fn update_scrimmage_markers(
    match_state: Res<MatchState>,
    mut los_query: Query<&mut Transform, (With<LineOfScrimmageMarker>, Without<FirstDownMarker>)>,
    mut fd_query: Query<
        (&mut Transform, &mut Visibility),
        (With<FirstDownMarker>, Without<LineOfScrimmageMarker>),
    >,
) {
    let rules = &match_state.rules;
    let los_z = offense_yard_to_z(rules.line_of_scrimmage_yd, rules.possession);
    if let Ok(mut tf) = los_query.single_mut() {
        tf.translation.z = los_z;
    }

    if let Ok((mut tf, mut vis)) = fd_query.single_mut() {
        if rules.first_down_line_yd >= 100.0 || rules.snap_kind != SnapKind::Scrimmage {
            *vis = Visibility::Hidden;
        } else {
            *vis = Visibility::Inherited;
            tf.translation.z = offense_yard_to_z(rules.first_down_line_yd, rules.possession);
        }
    }
}

/// Keeps the painted end zones, turf palette, and custom team midfield shield crest synced to
/// the active PGFL teams & stadium!
fn sync_field_team_colors(
    match_state: Res<MatchState>,
    mut surf: Option<ResMut<FieldSurfaceMaterials>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: Option<ResMut<Assets<Image>>>,
) {
    let Some(ref mut surf) = surf else {
        return;
    };
    let home = match_state.home_team();
    let hc = home.colors;
    let ac = match_state.away_team().colors;
    let st = match_state.active_stadium();

    surf.grass_light_base = Vec3::new(st.turf_light.0, st.turf_light.1, st.turf_light.2);
    surf.grass_dark_base = Vec3::new(st.turf_dark.0, st.turf_dark.1, st.turf_dark.2);
    surf.apron_base = Vec3::new(st.apron.0, st.apron.1, st.apron.2);
    surf.home_ez_base = Vec3::new(hc.endzone.0, hc.endzone.1, hc.endzone.2);
    surf.away_ez_base = Vec3::new(ac.endzone.0, ac.endzone.1, ac.endzone.2);

    if surf.midfield_team_id != home.id {
        if let Some(ref mut imgs) = images {
            let base_tex = imgs.add(build_team_midfield_crest_image(home, false));
            let tip_tex = imgs.add(build_team_midfield_crest_image(home, true));
            if let Some(mut m) = materials.get_mut(&surf.midfield_base) {
                m.base_color = Color::WHITE;
                m.base_color_texture = Some(base_tex);
            }
            if let Some(mut m) = materials.get_mut(&surf.midfield_tip) {
                m.base_color = Color::WHITE;
                m.base_color_texture = Some(tip_tex);
            }
            surf.midfield_team_id = home.id.clone();
        }
    }
}

/// Hot-swaps the 3D stadium `.glb` architecture whenever the selected venue changes!
fn sync_stadium_architecture(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    match_state: Res<MatchState>,
    mut active: ResMut<ActiveStadiumState>,
    existing: Query<Entity, With<StadiumArchitectureRoot>>,
) {
    let stadium = match_state.active_stadium();
    if active.loaded_stadium_id == stadium.id {
        return;
    }

    for e in &existing {
        commands.entity(e).despawn();
    }

    let scene_handle =
        asset_server.load(GltfAssetLabel::Scene(0).from_asset(stadium.model_path));
    commands.spawn((
        StadiumArchitectureRoot,
        WorldAssetRoot(scene_handle),
        Transform::IDENTITY,
    ));
    active.loaded_stadium_id = stadium.id.to_string();
    active.synced_team_key = None;
}

/// Dynamically tints stadium crowd sections, wall pads, ribbon boards, and team fascia inside
/// the active glTF stadium scene to match the current Home & Away PGFL clubs while leaving
/// each venue's signature architectural landmarks untouched.
fn sync_stadium_team_materials(
    match_state: Res<MatchState>,
    mut active: ResMut<ActiveStadiumState>,
    roots: Query<Entity, With<StadiumArchitectureRoot>>,
    children_query: Query<&Children>,
    mat_query: Query<(&GltfMaterialName, &MeshMaterial3d<StandardMaterial>)>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let home = match_state.home_team();
    let away = match_state.away_team();
    let stadium = match_state.active_stadium();
    let key = (home.id.clone(), away.id.clone(), stadium.id.to_string());

    if active.synced_team_key.as_ref() == Some(&key) {
        return;
    }

    let hc = home.colors;
    let ac = away.colors;
    let home_pri = Color::srgb(hc.primary.0, hc.primary.1, hc.primary.2);
    let home_sec = Color::srgb(hc.secondary.0, hc.secondary.1, hc.secondary.2);
    let home_pad = Color::srgb(
        hc.primary.0 * 0.72,
        hc.primary.1 * 0.72,
        hc.primary.2 * 0.72,
    );
    let away_pri = Color::srgb(ac.primary.0, ac.primary.1, ac.primary.2);

    let mut stack: Vec<Entity> = roots.iter().collect();
    let mut visited_mats: HashSet<AssetId<StandardMaterial>> = HashSet::new();
    let mut touched = 0usize;

    while let Some(entity) = stack.pop() {
        if let Ok((gltf_name, mat_handle)) = mat_query.get(entity) {
            let name = gltf_name.0.as_str();
            let id = mat_handle.0.id();
            let is_team_mat = name.starts_with("StadiumTeamPrimary")
                || name.starts_with("StadiumTeamAccent")
                || name.starts_with("StadiumWallPad")
                || name.starts_with("StadiumRibbon")
                || name.starts_with("CrowdHome")
                || name.starts_with("CrowdAway")
                || name.starts_with("CrowdGold");

            if is_team_mat {
                touched += 1;
                if visited_mats.insert(id) {
                    if let Some(mut mat) = materials.get_mut(&mat_handle.0) {
                        if name.starts_with("StadiumTeamPrimary") || name.starts_with("CrowdHome") {
                            mat.base_color = home_pri;
                        } else if name.starts_with("StadiumWallPad") {
                            mat.base_color = home_pad;
                        } else if name.starts_with("StadiumTeamAccent")
                            || name.starts_with("CrowdGold")
                        {
                            mat.base_color = home_sec;
                        } else if name.starts_with("CrowdAway") {
                            mat.base_color = away_pri;
                        } else if name.starts_with("StadiumRibbonGold") {
                            mat.base_color = home_sec;
                            let lin = LinearRgba::from(home_sec);
                            mat.emissive = LinearRgba::new(lin.red * 1.4, lin.green * 1.4, lin.blue * 1.4, 1.0);
                        } else if name.starts_with("StadiumRibbon") {
                            mat.base_color = home_pri;
                            let lin = LinearRgba::from(home_pri);
                            mat.emissive = LinearRgba::new(lin.red * 1.5, lin.green * 1.5, lin.blue * 1.5, 1.0);
                        }
                    }
                }
            }
        }
        if let Ok(children) = children_query.get(entity) {
            for child in children.iter() {
                stack.push(child);
            }
        }
    }

    if touched > 0 {
        active.synced_team_key = Some(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defensive_special_teams_override_selects_punt_return_block_or_base_defense() {
        let mut ms = MatchState::new();
        ms.rules.snap_kind = SnapKind::Punt;

        // Auto on Punt defaults to Punt Return
        ms.defensive_st_call = DefensiveStCall::Auto;
        assert_eq!(ms.active_defensive_play().id, "punt_return");

        // Defense can explicitly call Punt/FG Block or Safe Base Defense against a Punt
        ms.defensive_st_call = DefensiveStCall::FgBlock;
        assert_eq!(ms.active_defensive_play().id, "fg_block");

        ms.defensive_st_call = DefensiveStCall::BaseDefense;
        assert_ne!(ms.active_defensive_play().id, "punt_return");
        assert_ne!(ms.active_defensive_play().id, "fg_block");

        // Defense can also call Punt Return on a 4th-down scrimmage snap expecting a punt
        ms.rules.snap_kind = SnapKind::Scrimmage;
        ms.defensive_st_call = DefensiveStCall::PuntReturn;
        assert_eq!(ms.active_defensive_play().id, "punt_return");
    }
}
