use std::collections::HashMap;
use std::time::Duration;

use avian3d::prelude::*;
use bevy::asset::RenderAssetUsages;
use bevy::gltf::GltfMaterialName;
use bevy::image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use gridiron_core::{Position, *};

use crate::ball::{BallState, Football, GameLayer, ThrowChargeState};
use crate::camera::{CameraMode, CameraRig};
use crate::field::MatchState;
use crate::kicking::KickMeterState;
use crate::player::{
    is_qb_pocket_mode, ControlState, DiveKind, DlRushStyle, FootballPlayer, HuddleBreakTarget,
    PlayPhase, PlayerControlIntent, RagdollBoneMap, TrenchActionKind, TurnoverGainKind,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlayerAnimKind {
    Idle,
    ThreePointStance,
    Run,
    Sprint,
    BallCarry,
    ThrowWindup,
    ThrowRelease,
    CatchReach,
    BlockEngage,
    OlPassPunch,
    OlPassMirror,
    OlAnchorRecoil,
    OlRunDrive,
    OlReachBlock,
    DlBullRush,
    DlHandFight,
    DlSwimLeft,
    DlSwimRight,
    DlRipLeft,
    DlRipRight,
    DlSpinMove,
    TrenchStagger,
    TackleWrap,
    HolderKneel,
    KickWindup,
    Kick,
    TackleDive,
    CatchDive,
    GetUp,
    QbShotgunStance,
    QbPocketIdle,
    QbDropback,
    QbPocketStepUp,
    QbPocketSlideL,
    QbPocketSlideR,
    OlThreePointLeft,
    OlTwoPointRight,
    OlTwoPointLeft,
    OlCenterStance,
    DbBackpedal,
    PassSetLeft,
    PassSetRight,
    Celebrate,
}

impl PlayerAnimKind {
    const ALL: [(PlayerAnimKind, &'static str); 43] = [
        (PlayerAnimKind::Idle, "Idle"),
        (PlayerAnimKind::ThreePointStance, "ThreePointStance"),
        (PlayerAnimKind::Run, "Run"),
        (PlayerAnimKind::Sprint, "Sprint"),
        (PlayerAnimKind::BallCarry, "BallCarry"),
        (PlayerAnimKind::ThrowWindup, "ThrowWindup"),
        (PlayerAnimKind::ThrowRelease, "ThrowRelease"),
        (PlayerAnimKind::CatchReach, "CatchReach"),
        (PlayerAnimKind::BlockEngage, "BlockEngage"),
        (PlayerAnimKind::OlPassPunch, "OlPassPunch"),
        (PlayerAnimKind::OlPassMirror, "OlPassMirror"),
        (PlayerAnimKind::OlAnchorRecoil, "OlAnchorRecoil"),
        (PlayerAnimKind::OlRunDrive, "OlRunDrive"),
        (PlayerAnimKind::OlReachBlock, "OlReachBlock"),
        (PlayerAnimKind::DlBullRush, "DlBullRush"),
        (PlayerAnimKind::DlHandFight, "DlHandFight"),
        (PlayerAnimKind::DlSwimLeft, "DlSwimLeft"),
        (PlayerAnimKind::DlSwimRight, "DlSwimRight"),
        (PlayerAnimKind::DlRipLeft, "DlRipLeft"),
        (PlayerAnimKind::DlRipRight, "DlRipRight"),
        (PlayerAnimKind::DlSpinMove, "DlSpinMove"),
        (PlayerAnimKind::TrenchStagger, "TrenchStagger"),
        (PlayerAnimKind::TackleWrap, "TackleWrap"),
        (PlayerAnimKind::HolderKneel, "HolderKneel"),
        (PlayerAnimKind::KickWindup, "KickWindup"),
        (PlayerAnimKind::Kick, "Kick"),
        (PlayerAnimKind::TackleDive, "TackleDive"),
        (PlayerAnimKind::CatchDive, "CatchDive"),
        (PlayerAnimKind::GetUp, "GetUp"),
        (PlayerAnimKind::QbShotgunStance, "QbShotgunStance"),
        (PlayerAnimKind::QbPocketIdle, "QbPocketIdle"),
        (PlayerAnimKind::QbDropback, "QbDropback"),
        (PlayerAnimKind::QbPocketStepUp, "QbPocketStepUp"),
        (PlayerAnimKind::QbPocketSlideL, "QbPocketSlideL"),
        (PlayerAnimKind::QbPocketSlideR, "QbPocketSlideR"),
        (PlayerAnimKind::OlThreePointLeft, "OlThreePointLeft"),
        (PlayerAnimKind::OlTwoPointRight, "OlTwoPointRight"),
        (PlayerAnimKind::OlTwoPointLeft, "OlTwoPointLeft"),
        (PlayerAnimKind::OlCenterStance, "OlCenterStance"),
        (PlayerAnimKind::DbBackpedal, "DbBackpedal"),
        (PlayerAnimKind::PassSetLeft, "PassSetLeft"),
        (PlayerAnimKind::PassSetRight, "PassSetRight"),
        (PlayerAnimKind::Celebrate, "Celebrate"),
    ];
}

#[derive(Default, Clone)]
pub struct TeamUniformHandles {
    pub jersey: Handle<StandardMaterial>,
    pub accent: Handle<StandardMaterial>,
    pub pants: Handle<StandardMaterial>,
    pub helmet: Handle<StandardMaterial>,
    pub helmet_stripe: Handle<StandardMaterial>,
    pub socks: Handle<StandardMaterial>,
    pub numeral_fill: [u8; 4],
    pub numeral_trim: [u8; 4],
}

#[derive(Resource, Default)]
pub struct PlayerVisualAssets {
    pub player_gltf: Handle<Gltf>,
    pub player_scene: Handle<WorldAsset>,
    pub anim_graph: Option<Handle<AnimationGraph>>,
    pub anim_nodes: HashMap<PlayerAnimKind, AnimationNodeIndex>,

    // Dynamic uniform material sets for BOTH Home and Away PGFL franchises!
    pub home_uniform: TeamUniformHandles,
    pub away_uniform: TeamUniformHandles,
    pub synced_team_ids: Option<(String, String)>,
    pub uniform_pbr_synced: bool,
    pub skin_tones: Vec<Handle<StandardMaterial>>,
    /// Cached per-(team, jersey_number) varsity numeral decal materials!
    pub jersey_number_mats: HashMap<(TeamSide, u8), Handle<StandardMaterial>>,

    // Ground highlight rings
    pub controlled_ring_mat: Handle<StandardMaterial>,
    pub carrier_ring_mat: Handle<StandardMaterial>,
    pub ring_mesh: Handle<Mesh>,
}

impl PlayerVisualAssets {
    pub fn uniforms(&self, side: TeamSide) -> &TeamUniformHandles {
        match side {
            TeamSide::Home => &self.home_uniform,
            TeamSide::Away => &self.away_uniform,
        }
    }
}

#[derive(Component)]
pub struct PendingPlayerRigSetup {
    pub owner: Entity,
    pub team: TeamSide,
    pub slot_index: usize,
    pub jersey: u8,
    pub skin_tone: u8,
    pub build_scale: Vec3,
}

/// Tracks smooth procedural banking roll & head-look state per player.
#[derive(Component, Default)]
pub struct ProceduralMotionState {
    pub prev_vel: Vec3,
    pub bank_roll: f32,
    pub head_yaw: f32,
    pub head_pitch: f32,
}

#[derive(Component)]
pub struct PlayerAnimBinding {
    pub owner: Entity,
    pub current: Option<PlayerAnimKind>,
}

#[derive(Component)]
pub struct PlayerHighlightRing {
    pub owner: Entity,
}

/// Tags a player's entire visual rig root so First-Person mode cleanly hides the controlled
/// player's body/head/eyes/helmet meshes (preventing any inside-of-model clipping while animations,
/// bone transforms, and the held football continue updating normally).
#[derive(Component)]
pub struct FirstPersonPlayerRig {
    pub owner: Entity,
}

/// Restores proportional helmet/head scale for wide linemen while keeping skill players at 1:1.
#[inline]
pub fn normal_head_scale(build_scale: Vec3) -> Vec3 {
    if build_scale.x > 1.08 {
        let inv_x = 1.0 / build_scale.x.powf(0.70);
        let inv_z = 1.0 / build_scale.z.powf(0.70);
        Vec3::new(inv_x, 1.0, inv_z)
    } else {
        Vec3::ONE
    }
}

fn create_uniform_handles(
    materials: &mut Assets<StandardMaterial>,
    kit: UniformKit,
) -> TeamUniformHandles {
    TeamUniformHandles {
        jersey: materials.add(StandardMaterial {
            base_color: Color::srgb(kit.jersey.0, kit.jersey.1, kit.jersey.2),
            perceptual_roughness: 0.86,
            reflectance: 0.22,
            ..default()
        }),
        accent: materials.add(StandardMaterial {
            base_color: Color::srgb(kit.accent.0, kit.accent.1, kit.accent.2),
            perceptual_roughness: 0.60,
            reflectance: 0.30,
            ..default()
        }),
        pants: materials.add(StandardMaterial {
            base_color: Color::srgb(kit.pants.0, kit.pants.1, kit.pants.2),
            perceptual_roughness: 0.74,
            reflectance: 0.26,
            ..default()
        }),
        helmet: materials.add(StandardMaterial {
            base_color: Color::srgb(kit.helmet.0, kit.helmet.1, kit.helmet.2),
            metallic: 0.36,
            perceptual_roughness: 0.14,
            clearcoat: 1.0,
            clearcoat_perceptual_roughness: 0.05,
            ..default()
        }),
        helmet_stripe: materials.add(StandardMaterial {
            base_color: Color::srgb(
                kit.helmet_stripe.0,
                kit.helmet_stripe.1,
                kit.helmet_stripe.2,
            ),
            metallic: 0.18,
            perceptual_roughness: 0.18,
            clearcoat: 0.88,
            clearcoat_perceptual_roughness: 0.07,
            ..default()
        }),
        socks: materials.add(StandardMaterial {
            base_color: Color::srgb(kit.socks.0, kit.socks.1, kit.socks.2),
            perceptual_roughness: 0.90,
            reflectance: 0.18,
            ..default()
        }),
        numeral_fill: kit.numeral_fill,
        numeral_trim: kit.numeral_trim,
    }
}

fn apply_kit_to_uniform_handles(
    materials: &mut Assets<StandardMaterial>,
    handles: &mut TeamUniformHandles,
    kit: UniformKit,
) {
    if let Some(mut m) = materials.get_mut(&handles.jersey) {
        m.base_color = Color::srgb(kit.jersey.0, kit.jersey.1, kit.jersey.2);
    }
    if let Some(mut m) = materials.get_mut(&handles.accent) {
        m.base_color = Color::srgb(kit.accent.0, kit.accent.1, kit.accent.2);
    }
    if let Some(mut m) = materials.get_mut(&handles.pants) {
        m.base_color = Color::srgb(kit.pants.0, kit.pants.1, kit.pants.2);
    }
    if let Some(mut m) = materials.get_mut(&handles.helmet) {
        m.base_color = Color::srgb(kit.helmet.0, kit.helmet.1, kit.helmet.2);
    }
    if let Some(mut m) = materials.get_mut(&handles.helmet_stripe) {
        m.base_color = Color::srgb(
            kit.helmet_stripe.0,
            kit.helmet_stripe.1,
            kit.helmet_stripe.2,
        );
    }
    if let Some(mut m) = materials.get_mut(&handles.socks) {
        m.base_color = Color::srgb(kit.socks.0, kit.socks.1, kit.socks.2);
    }
    handles.numeral_fill = kit.numeral_fill;
    handles.numeral_trim = kit.numeral_trim;
}

pub fn init_player_visual_assets(
    mut assets: ResMut<PlayerVisualAssets>,
    asset_server: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    assets.player_gltf = asset_server.load("models/player.glb");
    assets.player_scene =
        asset_server.load(GltfAssetLabel::Scene(0).from_asset("models/player.glb"));

    let league = LeagueLibrary::load_or_embedded();
    let home_kit = league.team_by_index(0).colors.uniform_kit(TeamSide::Home);
    let away_kit = league.team_by_index(1).colors.uniform_kit(TeamSide::Away);
    assets.home_uniform = create_uniform_handles(&mut materials, home_kit);
    assets.away_uniform = create_uniform_handles(&mut materials, away_kit);

    let tone_rgbs = [
        (0.46, 0.29, 0.19),
        (0.74, 0.54, 0.40),
        (0.32, 0.20, 0.13),
        (0.62, 0.44, 0.31),
        (0.82, 0.64, 0.50),
    ];
    assets.skin_tones = tone_rgbs
        .into_iter()
        .map(|(r, g, b)| {
            materials.add(StandardMaterial {
                base_color: Color::srgb(r, g, b),
                perceptual_roughness: 0.62,
                reflectance: 0.30,
                ..default()
            })
        })
        .collect();

    assets.controlled_ring_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.15, 0.88, 1.0),
        emissive: LinearRgba::new(0.10, 0.65, 0.95, 1.0),
        perceptual_roughness: 0.5,
        ..default()
    });
    assets.carrier_ring_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(1.0, 0.82, 0.15),
        emissive: LinearRgba::new(0.85, 0.60, 0.05, 1.0),
        perceptual_roughness: 0.5,
        ..default()
    });
    assets.ring_mesh = meshes.add(Torus::new(0.42, 0.50));
}

pub fn build_player_animation_graph(
    mut visuals: ResMut<PlayerVisualAssets>,
    gltf_assets: Res<Assets<Gltf>>,
    mut graphs: ResMut<Assets<AnimationGraph>>,
) {
    if visuals.anim_graph.is_some() {
        return;
    }
    let Some(gltf) = gltf_assets.get(&visuals.player_gltf) else {
        return;
    };

    let mut graph = AnimationGraph::new();
    let mut nodes = HashMap::new();
    for (kind, name) in PlayerAnimKind::ALL {
        if let Some(clip) = gltf.named_animations.get(name) {
            let idx = graph.add_clip(clip.clone(), 1.0, graph.root);
            nodes.insert(kind, idx);
        }
    }

    visuals.anim_graph = Some(graphs.add(graph));
    visuals.anim_nodes = nodes;
}

/// Keeps Home & Away uniform materials synced to the active PGFL teams in `MatchState`.
pub fn sync_team_uniform_materials(
    match_state: Option<Res<MatchState>>,
    mut visuals: ResMut<PlayerVisualAssets>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let Some(ms) = match_state else {
        return;
    };
    let key = (ms.home_team().id.clone(), ms.away_team().id.clone());
    if visuals.synced_team_ids.as_ref() == Some(&key) {
        return;
    }

    let home_kit = ms.home_team().colors.uniform_kit(TeamSide::Home);
    let away_kit = ms.away_team().colors.uniform_kit(TeamSide::Away);
    let mut home_u = visuals.home_uniform.clone();
    let mut away_u = visuals.away_uniform.clone();
    apply_kit_to_uniform_handles(&mut materials, &mut home_u, home_kit);
    apply_kit_to_uniform_handles(&mut materials, &mut away_u, away_kit);
    visuals.home_uniform = home_u;
    visuals.away_uniform = away_u;
    visuals.jersey_number_mats.clear();
    visuals.synced_team_ids = Some(key);
}

pub fn compute_body_build_scale(position: Position, attrs: &PlayerAttributes) -> Vec3 {
    let sy = (attrs.height_m / 1.88).clamp(0.92, 1.10);
    match position.group() {
        PositionGroup::Quarterback => Vec3::new(0.94, sy * 1.03, 0.92),
        PositionGroup::Receiver | PositionGroup::DefensiveBack => Vec3::new(0.90, sy, 0.89),
        PositionGroup::RunningBack => Vec3::new(1.06, sy * 0.96, 1.08),
        PositionGroup::TightEnd => Vec3::new(1.12, sy * 1.03, 1.13),
        PositionGroup::Linebacker => Vec3::new(1.11, sy * 1.00, 1.12),
        PositionGroup::OffensiveLine => Vec3::new(1.33, sy * 1.04, 1.38),
        PositionGroup::DefensiveLine => {
            if matches!(position, Position::De) {
                Vec3::new(1.18, sy * 1.03, 1.20)
            } else {
                Vec3::new(1.32, sy * 1.02, 1.36)
            }
        }
        PositionGroup::SpecialTeams => Vec3::new(0.91, sy, 0.90),
    }
}

pub fn spawn_player_entity(
    commands: &mut Commands,
    _meshes: &mut Assets<Mesh>,
    visuals: &PlayerVisualAssets,
    team: TeamSide,
    slot_index: usize,
    slot: &PlayerSlot,
    roster_player: &ResolvedRosterPlayer,
    world_pos: Vec3,
    facing_yaw: f32,
) -> Entity {
    let attrs = roster_player.attributes;
    let build_scale = compute_body_build_scale(slot.position, &attrs);
    let h = 1.88 * build_scale.y;
    let radius = (0.27 + (attrs.mass_kg - 85.0).max(0.0) * 0.0018).clamp(0.28, 0.39);
    let cyl_len = (h - 2.0 * radius).max(0.45);
    let center_y = h * 0.5;
    let spawn_pos = Vec3::new(world_pos.x, center_y, world_pos.z);

    let root = commands
        .spawn((
            FootballPlayer {
                team,
                slot_index,
                name: roster_player.name.clone(),
                position: slot.position,
                jersey: roster_player.jersey,
                overall: roster_player.overall,
                is_star: roster_player.is_star,
                attributes: attrs,
                build_scale,
                assignment: slot.assignment.clone(),
                route_waypoint_idx: 0,
                start_world_pos: spawn_pos,
                stamina: 1.0,
                stamina_exhausted: false,
                stamina_regen_delay: 0.0,
                knocked_down: false,
                ragdoll_active: false,
                touched_by_opponent_for_down: false,
                fall_timer: 0.0,
                ragdoll_settle_timer: 0.0,
                getup_timer: 0.0,
                dive_kind: None,
                dive_timer: 0.0,
                jump_timer: 0.0,
                stagger_timer: 0.0,
                action_cooldown: 0.0,
                facing_yaw,
                is_engaged_blocking: false,
                engaged_face_dir: Vec3::ZERO,
                trench_action: TrenchActionKind::None,
                trench_action_timer: 0.0,
                trench_engage_time: 0.0,
                trench_leverage: 0.0,
                trench_impact_timer: 0.0,
                trench_partner: None,
                dl_rush_style: DlRushStyle::HandFight,
                shed_timer: 0.0,
                rush_move_timer: 1.25,
                snap_reaction_timer: 0.0,
                is_wrapping_carrier: false,
                has_thrown_or_handed_off: false,
                handoff_grace_timer: 0.0,
                wrapped_by: Vec::new(),
                wrap_timer: 0.0,
                best_forward_yard: None,
                possession_gain_own_yard: None,
                exited_own_endzone: false,
                turnover_gain_kind: TurnoverGainKind::None,
                tracked_target_vel: Vec3::ZERO,
                left_elbow_bone: None,
                right_elbow_bone: None,
                right_hand_bone: None,
                left_hand_bone: None,
                kick_anim_timer: 0.0,
                throw_release_timer: 0.0,
                ai_throw_windup_timer: 0.0,
                ai_pending_throw_vel: None,
                active_skill_move: None,
                skill_move_timer: 0.0,
                skill_move_duration: 0.0,
                skill_move_dir: Vec3::ZERO,
                evasion_window: 0.0,
                qb_slide_active: false,
            },
            RagdollBoneMap::default(),
            ProceduralMotionState::default(),
            PlayerControlIntent::default(),
            (
                RigidBody::Dynamic,
                Collider::capsule(radius, cyl_len),
                CollisionLayers::new(
                    GameLayer::Player,
                    [GameLayer::World, GameLayer::Player, GameLayer::Ragdoll],
                ),
                Mass(attrs.mass_kg),
                LockedAxes::ROTATION_LOCKED,
                LinearDamping(0.05),
                AngularDamping(1.2),
                // Zero ground sliding friction on upright capsules so cleat locomotion uses a clean
                // 1:1 NFL force-velocity model (ragdoll limbs use their own high turf friction).
                Friction::ZERO.with_combine_rule(CoefficientCombine::Min),
                Restitution::new(0.08),
                CollidingEntities::default(),
                CollisionEventsEnabled,
            ),
            Transform::from_translation(spawn_pos).with_rotation(Quat::from_rotation_y(facing_yaw)),
            Visibility::default(),
        ))
        .id();

    let feet_y = -center_y;

    commands.entity(root).with_children(|parent| {
        parent.spawn((
            FirstPersonPlayerRig { owner: root },
            PendingPlayerRigSetup {
                owner: root,
                team,
                slot_index,
                jersey: roster_player.jersey,
                skin_tone: roster_player.skin_tone,
                build_scale,
            },
            WorldAssetRoot(visuals.player_scene.clone()),
            Transform::from_xyz(0.0, feet_y, 0.0).with_scale(build_scale),
            Visibility::Inherited,
        ));

        parent.spawn((
            PlayerHighlightRing { owner: root },
            Mesh3d(visuals.ring_mesh.clone()),
            MeshMaterial3d(visuals.controlled_ring_mat.clone()),
            Transform::from_xyz(0.0, feet_y + 0.04, 0.0),
            Visibility::Hidden,
        ));
    });

    root
}

/// Draws a crisp chamfered athletic varsity block digit (`0..=9`) into a 1-byte occupancy mask.
fn stamp_varsity_digit(
    mask: &mut [u8],
    size: usize,
    digit: u8,
    x0: f32,
    y0: f32,
    dw: f32,
    dh: f32,
) {
    let t = 0.24_f32;
    let c = 0.17_f32; // 45-degree athletic corner chamfer in normalized digit space
    let rects: &[(f32, f32, f32, f32)] = match digit {
        0 => &[
            (0.0, 0.0, 1.0, t),
            (0.0, 1.0 - t, 1.0, 1.0),
            (0.0, 0.0, t, 1.0),
            (1.0 - t, 0.0, 1.0, 1.0),
        ],
        1 => &[
            (0.38, 0.0, 0.38 + t, 1.0),
            (0.14, 0.0, 0.44, t * 0.92),
            (0.12, 1.0 - t * 0.88, 0.88, 1.0),
        ],
        2 => &[
            (0.0, 0.0, 1.0, t),
            (1.0 - t, 0.0, 1.0, 0.56),
            (0.0, 0.39, 1.0, 0.39 + t),
            (0.0, 0.45, t, 1.0),
            (0.0, 1.0 - t, 1.0, 1.0),
        ],
        3 => &[
            (0.0, 0.0, 1.0, t),
            (0.20, 0.39, 1.0, 0.39 + t),
            (0.0, 1.0 - t, 1.0, 1.0),
            (1.0 - t, 0.0, 1.0, 1.0),
        ],
        4 => &[
            (0.0, 0.0, t, 0.60),
            (0.0, 0.40, 1.0, 0.40 + t),
            (1.0 - t, 0.0, 1.0, 1.0),
        ],
        5 => &[
            (0.0, 0.0, 1.0, t),
            (0.0, 0.0, t, 0.56),
            (0.0, 0.39, 1.0, 0.39 + t),
            (1.0 - t, 0.44, 1.0, 1.0),
            (0.0, 1.0 - t, 1.0, 1.0),
        ],
        6 => &[
            (0.0, 0.0, 1.0, t),
            (0.0, 0.0, t, 1.0),
            (0.0, 0.39, 1.0, 0.39 + t),
            (1.0 - t, 0.44, 1.0, 1.0),
            (0.0, 1.0 - t, 1.0, 1.0),
        ],
        7 => &[
            (0.0, 0.0, 1.0, t),
            (1.0 - t, 0.0, 1.0, 1.0),
            (0.0, 0.0, t, 0.27),
        ],
        8 => &[
            (0.0, 0.0, 1.0, t),
            (0.0, 0.39, 1.0, 0.39 + t),
            (0.0, 1.0 - t, 1.0, 1.0),
            (0.0, 0.0, t, 1.0),
            (1.0 - t, 0.0, 1.0, 1.0),
        ],
        9 => &[
            (0.0, 0.0, 1.0, t),
            (0.0, 0.0, t, 0.58),
            (0.0, 0.39, 1.0, 0.39 + t),
            (1.0 - t, 0.0, 1.0, 1.0),
            (0.0, 1.0 - t, 1.0, 1.0),
        ],
        _ => &[],
    };

    // Per-digit outer corner chamfers: (top_left, top_right, bottom_left, bottom_right)
    let (ch_tl, ch_tr, ch_bl, ch_br) = match digit {
        0 => (true, true, true, true),
        1 => (true, false, false, false),
        2 => (true, true, false, false),
        3 => (true, true, true, true),
        4 => (true, false, false, false),
        5 => (false, false, true, true),
        6 => (true, true, true, true),
        7 => (false, true, false, false),
        8 => (true, true, true, true),
        9 => (true, true, true, true),
        _ => (false, false, false, false),
    };

    let ix0 = x0.floor().max(0.0) as usize;
    let ix1 = (x0 + dw).ceil().min(size as f32) as usize;
    let iy0 = y0.floor().max(0.0) as usize;
    let iy1 = (y0 + dh).ceil().min(size as f32) as usize;

    for py in iy0..iy1 {
        let v = ((py as f32 + 0.5) - y0) / dh;
        if !(0.0..=1.0).contains(&v) {
            continue;
        }
        for px in ix0..ix1 {
            let u = ((px as f32 + 0.5) - x0) / dw;
            if !(0.0..=1.0).contains(&u) {
                continue;
            }
            if !rects
                .iter()
                .any(|&(u0, v0, u1, v1)| u >= u0 && u <= u1 && v >= v0 && v <= v1)
            {
                continue;
            }
            // Outer 45-degree athletic corner chamfers
            if (ch_tl && u + v < c)
                || (ch_tr && (1.0 - u) + v < c)
                || (ch_bl && u + (1.0 - v) < c)
                || (ch_br && (1.0 - u) + (1.0 - v) < c)
            {
                continue;
            }
            // Subtle varsity waist notch on 3 and 8 for unmistakable athletic silhouette
            if matches!(digit, 3 | 8) && (v - 0.50).abs() < 0.08 {
                let notch = 0.08 - (v - 0.50).abs();
                if (1.0 - u) < notch || (digit == 8 && u < notch) {
                    continue;
                }
            }
            // Mid-bend chamfers on 2, 5, 6, 9
            if digit == 2 && (1.0 - u) + (0.63 - v).max(0.0) < 0.11 && v > 0.45 && v < 0.63 {
                continue;
            }
            if matches!(digit, 5 | 6) && (1.0 - u) + (v - 0.39).max(0.0) < 0.11 && v > 0.39 && v < 0.55 {
                continue;
            }
            if digit == 9 && u + (0.63 - v).max(0.0) < 0.11 && v > 0.45 && v < 0.63 {
                continue;
            }
            mask[py * size + px] = 1;
        }
    }
}

/// Generates & caches a crisp alpha-masked varsity jersey numeral `StandardMaterial` (`0..=99`).
fn get_or_create_jersey_number_material(
    visuals: &mut PlayerVisualAssets,
    team: TeamSide,
    jersey: u8,
    images: &mut Assets<Image>,
    materials: &mut Assets<StandardMaterial>,
) -> Handle<StandardMaterial> {
    if let Some(existing) = visuals.jersey_number_mats.get(&(team, jersey)) {
        return existing.clone();
    }

    let size: usize = 256;
    let mut mask = vec![0u8; size * size];
    let n = jersey % 100;
    if n < 10 {
        stamp_varsity_digit(&mut mask, size, n, 76.0, 20.0, 104.0, 216.0);
    } else {
        stamp_varsity_digit(&mut mask, size, n / 10, 28.0, 20.0, 92.0, 216.0);
        stamp_varsity_digit(&mut mask, size, n % 10, 136.0, 20.0, 92.0, 216.0);
    }

    let uniforms = visuals.uniforms(team);
    let (fill_rgba, trim_rgba) = (uniforms.numeral_fill, uniforms.numeral_trim);

    let mut pixels = vec![0u8; size * size * 4];
    let rad: i32 = 6;
    for y in 0..size {
        for x in 0..size {
            let idx = (y * size + x) * 4;
            if mask[y * size + x] != 0 {
                pixels[idx..idx + 4].copy_from_slice(&fill_rgba);
                continue;
            }
            let mut near = false;
            'outer: for dy in -rad..=rad {
                let ny = y as i32 + dy;
                if ny < 0 || ny >= size as i32 {
                    continue;
                }
                for dx in -rad..=rad {
                    if dx * dx + dy * dy > rad * rad {
                        continue;
                    }
                    let nx = x as i32 + dx;
                    if nx >= 0 && nx < size as i32 && mask[ny as usize * size + nx as usize] != 0 {
                        near = true;
                        break 'outer;
                    }
                }
            }
            if near {
                pixels[idx..idx + 4].copy_from_slice(&trim_rgba);
            }
        }
    }

    let mut img = Image::new(
        Extent3d {
            width: size as u32,
            height: size as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    let img_handle = images.add(img);

    let mat_handle = materials.add(StandardMaterial {
        base_color: Color::WHITE,
        base_color_texture: Some(img_handle),
        alpha_mode: AlphaMode::Mask(0.40),
        perceptual_roughness: 0.72,
        reflectance: 0.25,
        cull_mode: None,
        ..default()
    });
    visuals.jersey_number_mats.insert((team, jersey), mat_handle.clone());
    mat_handle
}

/// Binds each instantiated `player.glb` rig to the shared `AnimationGraph`, populates `RagdollBoneMap`,
/// swaps team uniform materials + per-player jersey numbers + varied skin tones, and counter-scales heavy lineman helmets.
pub fn setup_spawned_player_rigs(
    mut commands: Commands,
    mut visuals: ResMut<PlayerVisualAssets>,
    pending_query: Query<(Entity, &PendingPlayerRigSetup)>,
    children_query: Query<&Children>,
    names_query: Query<&Name>,
    mut anim_players: Query<&mut AnimationPlayer>,
    mut mesh_mats: Query<(&GltfMaterialName, &mut MeshMaterial3d<StandardMaterial>)>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: Option<ResMut<Assets<Image>>>,
    mut transforms: Query<&mut Transform>,
    mut players: Query<(&mut FootballPlayer, &mut RagdollBoneMap)>,
) {
    let Some(graph_handle) = visuals.anim_graph.clone() else {
        return;
    };

    for (rig_root, pending) in &pending_query {
        let mut found_anim_player: Option<Entity> = None;
        for desc in children_query.iter_descendants(rig_root) {
            if anim_players.contains(desc) {
                found_anim_player = Some(desc);
                break;
            }
        }
        let Some(anim_entity) = found_anim_player else {
            continue;
        };

        if let Ok(mut player) = anim_players.get_mut(anim_entity) {
            let mut transitions = AnimationTransitions::new();
            if let Some(&idle_idx) = visuals.anim_nodes.get(&PlayerAnimKind::Idle) {
                let active = transitions
                    .play(&mut player, idle_idx, Duration::ZERO)
                    .repeat();
                // Desynchronize player breathing/idle cycles organically across all 22 players!
                let phase_offset = (pending.slot_index as f32 * 0.29
                    + if pending.team == TeamSide::Away { 0.41 } else { 0.0 })
                    % 1.45;
                active.seek_to(phase_offset);
            }
            commands.entity(anim_entity).insert((
                AnimationGraphHandle(graph_handle.clone()),
                transitions,
                PlayerAnimBinding {
                    owner: pending.owner,
                    current: Some(PlayerAnimKind::Idle),
                },
            ));
        }

        let skin_choice = if visuals.skin_tones.is_empty() {
            None
        } else {
            let idx = (pending.skin_tone as usize) % visuals.skin_tones.len();
            Some(visuals.skin_tones[idx].clone())
        };

        let jersey_num_mat = images.as_deref_mut().map(|imgs| {
            get_or_create_jersey_number_material(
                &mut visuals,
                pending.team,
                pending.jersey,
                imgs,
                &mut materials,
            )
        });

        let mut bone_map = RagdollBoneMap {
            anim_player: Some(anim_entity),
            rig_root: Some(rig_root),
            ..default()
        };

        // Sync baked PBR normal maps from loaded glTF materials onto BOTH Home & Away team materials once!
        // Bevy's glTF loader only populates `uv_transform` from `baseColorTexture`, not `normalTexture`,
        // so we explicitly tile the fine woven fabric normal maps and leave smooth `JerseyAccent` untextured.
        if !visuals.uniform_pbr_synced {
            let mut synced_any = false;
            for desc in children_query.iter_descendants(rig_root) {
                if let Ok((mat_name, mat)) = mesh_mats.get(desc) {
                    let norm_copy = materials
                        .get(&mat.0)
                        .and_then(|m| m.normal_map_texture.clone());
                    if let Some(norm_tex) = norm_copy {
                        let target_spec = match mat_name.0.as_str() {
                            "Jersey" => Some((
                                visuals.home_uniform.jersey.clone(),
                                visuals.away_uniform.jersey.clone(),
                                8.0_f32,
                            )),
                            "Pants" => Some((
                                visuals.home_uniform.pants.clone(),
                                visuals.away_uniform.pants.clone(),
                                10.0_f32,
                            )),
                            "Socks" => Some((
                                visuals.home_uniform.socks.clone(),
                                visuals.away_uniform.socks.clone(),
                                12.0_f32,
                            )),
                            _ => None,
                        };
                        if let Some((h_th, a_th, uv_tile)) = target_spec {
                            let uv_tf = bevy::math::Affine2::from_scale(Vec2::splat(uv_tile));
                            for th in [h_th, a_th] {
                                if let Some(mut target_mat) = materials.get_mut(&th) {
                                    target_mat.normal_map_texture = Some(norm_tex.clone());
                                    target_mat.uv_transform = uv_tf;
                                    synced_any = true;
                                }
                            }
                        }
                    }
                }
            }
            if synced_any {
                visuals.uniform_pbr_synced = true;
            }
        }

        let team_uniform = visuals.uniforms(pending.team).clone();
        for desc in children_query.iter_descendants(rig_root) {
            if let Ok((mat_name, mut mat)) = mesh_mats.get_mut(desc) {
                match mat_name.0.as_str() {
                    "Jersey" => mat.0 = team_uniform.jersey.clone(),
                    "JerseyAccent" => mat.0 = team_uniform.accent.clone(),
                    "Pants" => mat.0 = team_uniform.pants.clone(),
                    "HelmetShell" => mat.0 = team_uniform.helmet.clone(),
                    "HelmetStripe" => mat.0 = team_uniform.helmet_stripe.clone(),
                    "Socks" => mat.0 = team_uniform.socks.clone(),
                    _ => {}
                }
                if mat_name.0 == "Skin" {
                    if let Some(ref skin_mat) = skin_choice {
                        mat.0 = skin_mat.clone();
                    }
                }
                if mat_name.0 == "JerseyNumber" {
                    if let Some(ref jmat) = jersey_num_mat {
                        mat.0 = jmat.clone();
                    }
                }
            }

            if let Ok(name) = names_query.get(desc) {
                match name.as_str() {
                    "Hips" => bone_map.hips = Some(desc),
                    "Spine" => bone_map.spine = Some(desc),
                    "Chest" => bone_map.chest = Some(desc),
                    "Neck" => bone_map.neck = Some(desc),
                    "Head" => {
                        bone_map.head = Some(desc);
                        if let Ok(mut tf) = transforms.get_mut(desc) {
                            tf.scale = normal_head_scale(pending.build_scale);
                        }
                    }
                    "Shoulder.L" => bone_map.shoulder_l = Some(desc),
                    "UpperArm.L" => bone_map.upper_arm_l = Some(desc),
                    "LowerArm.L" => {
                        bone_map.lower_arm_l = Some(desc);
                        if let Ok((mut fp, _)) = players.get_mut(pending.owner) {
                            fp.left_elbow_bone = Some(desc);
                        }
                    }
                    "Shoulder.R" => bone_map.shoulder_r = Some(desc),
                    "UpperArm.R" => bone_map.upper_arm_r = Some(desc),
                    "LowerArm.R" => {
                        bone_map.lower_arm_r = Some(desc);
                        if let Ok((mut fp, _)) = players.get_mut(pending.owner) {
                            fp.right_elbow_bone = Some(desc);
                        }
                    }
                    "Hand.L" => {
                        if let Ok((mut fp, _)) = players.get_mut(pending.owner) {
                            fp.left_hand_bone = Some(desc);
                        }
                    }
                    "Hand.R" => {
                        if let Ok((mut fp, _)) = players.get_mut(pending.owner) {
                            fp.right_hand_bone = Some(desc);
                        }
                    }
                    "UpperLeg.L" => bone_map.upper_leg_l = Some(desc),
                    "LowerLeg.L" => bone_map.lower_leg_l = Some(desc),
                    "UpperLeg.R" => bone_map.upper_leg_r = Some(desc),
                    "LowerLeg.R" => bone_map.lower_leg_r = Some(desc),
                    _ => {}
                }
            }
        }

        if let Ok((_, mut map)) = players.get_mut(pending.owner) {
            *map = bone_map;
        }

        commands.entity(rig_root).remove::<PendingPlayerRigSetup>();
    }
}

/// Selects the authentic pre-snap trench stance for offensive linemen, inline tight ends,
/// and defensive linemen:
/// - Center (`C`): shotgun snap stance with right hand on the football (`OlCenterStance`)
/// - Guards (`LG` / `RG`): outside-hand-down 3-point stances (`OlThreePointLeft` / `ThreePointStance`)
/// - Tackles (`LT` / `RT`): 2-point pass-pro stances on pass/punt/FG (`OlTwoPointLeft` / `OlTwoPointRight`),
///   and outside-hand-down 3-point drive stances on run plays
/// - Inline `TE` (non-kickoff): 3-point on run blocks, 2-point on pass/route plays, mirrored by side
/// - Defensive Line (`DE`/`DT`/`NT`): outside-hand-down 3-point mirrored by left/right side of ball
pub fn select_presnap_lineman_anim(
    position: Position,
    assignment: &PlayAssignment,
    facing_yaw: f32,
    world_x: f32,
    is_kickoff: bool,
) -> Option<PlayerAnimKind> {
    if is_kickoff {
        return None;
    }
    let on_my_right = world_x * facing_yaw.cos() >= 0.0;
    match position {
        Position::C => Some(PlayerAnimKind::OlCenterStance),
        Position::Lg => Some(PlayerAnimKind::OlThreePointLeft),
        Position::Rg => Some(PlayerAnimKind::ThreePointStance),
        Position::Lt => {
            if matches!(assignment, PlayAssignment::PassBlock { .. }) {
                Some(PlayerAnimKind::OlTwoPointLeft)
            } else {
                Some(PlayerAnimKind::OlThreePointLeft)
            }
        }
        Position::Rt => {
            if matches!(assignment, PlayAssignment::PassBlock { .. }) {
                Some(PlayerAnimKind::OlTwoPointRight)
            } else {
                Some(PlayerAnimKind::ThreePointStance)
            }
        }
        Position::Te => {
            if matches!(assignment, PlayAssignment::RunBlock { .. }) {
                Some(if on_my_right {
                    PlayerAnimKind::ThreePointStance
                } else {
                    PlayerAnimKind::OlThreePointLeft
                })
            } else {
                Some(if on_my_right {
                    PlayerAnimKind::OlTwoPointRight
                } else {
                    PlayerAnimKind::OlTwoPointLeft
                })
            }
        }
        Position::De | Position::Dt | Position::Nt => Some(if on_my_right {
            PlayerAnimKind::ThreePointStance
        } else {
            PlayerAnimKind::OlThreePointLeft
        }),
        _ => None,
    }
}

/// Selects the directional Tom Brady pocket animation from a QB's facing yaw and horizontal velocity.
pub fn select_qb_pocket_anim(facing_yaw: f32, horiz_vel: Vec3) -> PlayerAnimKind {
    let horiz_speed = horiz_vel.length();
    if horiz_speed <= 0.40 {
        return PlayerAnimKind::QbPocketIdle;
    }
    let facing_fwd = Vec3::new(-facing_yaw.sin(), 0.0, -facing_yaw.cos());
    let facing_right = Vec3::new(facing_yaw.cos(), 0.0, -facing_yaw.sin());
    let local_fwd = horiz_vel.dot(facing_fwd);
    let local_right = horiz_vel.dot(facing_right);
    if local_fwd > 0.40 && local_fwd >= local_right.abs() * 0.80 {
        PlayerAnimKind::QbPocketStepUp
    } else if local_fwd < -0.40 && (-local_fwd) >= local_right.abs() * 0.80 {
        PlayerAnimKind::QbDropback
    } else if local_right < 0.0 {
        PlayerAnimKind::QbPocketSlideL
    } else {
        PlayerAnimKind::QbPocketSlideR
    }
}

/// Drives smooth Bevy `AnimationTransitions` for all non-ragdolled players.
pub fn drive_player_animations(
    phase: Res<State<PlayPhase>>,
    match_state: Option<Res<MatchState>>,
    visuals: Res<PlayerVisualAssets>,
    ball_state: Option<Res<BallState>>,
    throw_charge: Option<Res<ThrowChargeState>>,
    kick_meter: Option<Res<KickMeterState>>,
    ball_tf_q: Query<&Transform, (With<Football>, Without<FootballPlayer>)>,
    players: Query<(
        &Transform,
        &LinearVelocity,
        &FootballPlayer,
        &PlayerControlIntent,
        Option<&HuddleBreakTarget>,
    )>,
    mut anim_bindings: Query<(
        &mut PlayerAnimBinding,
        &mut AnimationPlayer,
        &mut AnimationTransitions,
    )>,
) {
    if visuals.anim_nodes.is_empty() {
        return;
    }

    let is_presnap = *phase.get() == PlayPhase::PreSnap;
    let is_live = *phase.get() == PlayPhase::LivePlay;
    let (possession, los_yd, is_kickoff, is_kick_snap) = match_state
        .as_deref()
        .map(|ms| {
            (
                ms.rules.possession,
                ms.rules.line_of_scrimmage_yd,
                matches!(ms.rules.snap_kind, SnapKind::Kickoff { .. }),
                ms.rules.snap_kind.is_kick_play(),
            )
        })
        .unwrap_or((TeamSide::Home, 25.0, false, false));
    let carrier_entity = ball_state.as_deref().and_then(|bs| match *bs {
        BallState::Held(e) | BallState::HeldAfterWhistle(e) => Some(e),
        _ => None,
    });
    let snapped_target_qb = ball_state.as_deref().and_then(|bs| match *bs {
        BallState::Snapped { target_qb, .. } => Some(target_qb),
        _ => None,
    });
    let ball_world_pos = ball_tf_q.single().ok().map(|tf| tf.translation);
    let is_charging_throw = throw_charge.as_deref().is_some_and(|tc| tc.charging);

    for (mut binding, mut anim_player, mut transitions) in &mut anim_bindings {
        let Ok((p_tf, vel, player, intent, break_target)) = players.get(binding.owner) else {
            continue;
        };

        // While articulated ragdoll owns the skeleton, do not overwrite bone transforms!
        if player.ragdoll_active {
            binding.current = None;
            continue;
        }

        let horiz_vel = Vec3::new(vel.x, 0.0, vel.z);
        let horiz_speed = horiz_vel.length();
        let is_carrier = carrier_entity == Some(binding.owner);
        let is_settled_presnap =
            is_presnap && break_target.is_none_or(|bt| bt.arrived) && horiz_speed < 0.55;
        let presnap_trench_stance = if is_settled_presnap {
            select_presnap_lineman_anim(
                player.position,
                &player.assignment,
                player.facing_yaw,
                p_tf.translation.x,
                is_kickoff,
            )
        } else {
            None
        };
        let is_shotgun_qb = player.position == Position::Qb
            && player.team == possession
            && !matches!(player.assignment, PlayAssignment::Holder);
        let is_winding_up =
            is_live && is_carrier && (is_charging_throw || player.ai_throw_windup_timer > 0.0);
        let is_holder_kneeling = matches!(player.assignment, PlayAssignment::Holder)
            && player.team == possession
            && (is_settled_presnap
                || (is_live
                    && (kick_meter
                        .as_deref()
                        .is_some_and(|km| km.pending_kick.is_some())
                        || matches!(
                            ball_state.as_deref(),
                            Some(BallState::KickInFlight {
                                kind: crate::kicking::KickKind::FieldGoal
                                    | crate::kicking::KickKind::ExtraPoint,
                                flight_time,
                                ..
                            }) if *flight_time < 0.48
                        ))));
        let is_kicking_windup = is_settled_presnap
            && is_kick_snap
            && player.team == possession
            && matches!(player.assignment, PlayAssignment::Kicker { is_punt: true })
            && kick_meter
                .as_deref()
                .is_some_and(|km| km.pending_kick.is_none() && (km.charging || km.ai_timer <= 0.52));
        let in_qb_pocket = is_live
            && is_qb_pocket_mode(
                player,
                p_tf.translation.z,
                possession,
                los_yd,
                is_carrier,
                intent.sprint,
                horiz_speed,
            );

        let should_reach_for_ball = is_live
            && !is_carrier
            && !player.knocked_down
            && !player.is_engaged_blocking
            && player.dive_kind.is_none()
            && player.getup_timer <= 0.0
            && ball_world_pos.is_some_and(|bpos| {
                let to_ball = bpos - p_tf.translation;
                let dist = to_ball.length();
                let horiz = Vec3::new(to_ball.x, 0.0, to_ball.z);
                let fwd = Vec3::new(-player.facing_yaw.sin(), 0.0, -player.facing_yaw.cos());
                let facing_ball =
                    horiz.length_squared() < 0.09 || horiz.normalize_or_zero().dot(fwd) > 0.12;
                match ball_state.as_deref() {
                    Some(BallState::InFlight {
                        thrower,
                        thrower_team,
                        flight_time,
                        ..
                    }) => {
                        *flight_time > 0.06
                            && binding.owner != *thrower
                            && facing_ball
                            && (dist < 5.5 || (player.jump_timer > 0.0 && dist < 7.5))
                            && (player.team != *thrower_team
                                || player.position.is_eligible_receiver())
                    }
                    Some(BallState::KickInFlight {
                        kicking_team,
                        kind,
                        flight_time,
                        ..
                    }) => {
                        matches!(
                            kind,
                            crate::kicking::KickKind::Kickoff | crate::kicking::KickKind::Punt
                        ) && *flight_time > 0.45
                            && player.team != *kicking_team
                            && dist < 6.5
                    }
                    _ => false,
                }
            });

        let facing_fwd = Vec3::new(-player.facing_yaw.sin(), 0.0, -player.facing_yaw.cos());
        let local_fwd = horiz_vel.dot(facing_fwd);
        let is_play_dead = *phase.get() == PlayPhase::PlayDead;
        let is_td_celebration = is_play_dead
            && is_carrier
            && !player.knocked_down
            && match_state
                .as_deref()
                .is_some_and(|ms| ms.last_headline.contains("TOUCHDOWN"));
        let is_ol_pass_set = is_live
            && player.position.is_offensive_line()
            && matches!(player.assignment, PlayAssignment::PassBlock { .. })
            && !player.is_engaged_blocking
            && player.trench_action == TrenchActionKind::None
            && local_fwd < 0.35
            && horiz_speed > 0.25;
        let is_db_backpedal = is_live
            && matches!(
                player.position.group(),
                PositionGroup::DefensiveBack | PositionGroup::Linebacker
            )
            && !is_carrier
            && local_fwd < -0.65
            && horiz_speed > 0.8;

        // Map explicit trench-combat action (Punch, Mirror, Anchor, RunDrive, Reach, Bull, HandFight, Swim, Rip, Spin, Stagger)
        let trench_anim_override = if is_live {
            match player.trench_action {
                TrenchActionKind::OlPassPunch => Some(PlayerAnimKind::OlPassPunch),
                TrenchActionKind::OlPassMirror => Some(PlayerAnimKind::OlPassMirror),
                TrenchActionKind::OlAnchorRecoil => Some(PlayerAnimKind::OlAnchorRecoil),
                TrenchActionKind::OlRunDrive => Some(PlayerAnimKind::OlRunDrive),
                TrenchActionKind::OlReachBlock => Some(PlayerAnimKind::OlReachBlock),
                TrenchActionKind::DlBullRush => Some(PlayerAnimKind::DlBullRush),
                TrenchActionKind::DlHandFight => Some(PlayerAnimKind::DlHandFight),
                TrenchActionKind::DlSwimLeft => Some(PlayerAnimKind::DlSwimLeft),
                TrenchActionKind::DlSwimRight => Some(PlayerAnimKind::DlSwimRight),
                TrenchActionKind::DlRipLeft => Some(PlayerAnimKind::DlRipLeft),
                TrenchActionKind::DlRipRight => Some(PlayerAnimKind::DlRipRight),
                TrenchActionKind::DlSpinMove => Some(PlayerAnimKind::DlSpinMove),
                TrenchActionKind::Staggered => Some(PlayerAnimKind::TrenchStagger),
                TrenchActionKind::None => None,
            }
        } else {
            None
        };

        let desired = if player.getup_timer > 0.0 {
            PlayerAnimKind::GetUp
        } else if let Some(dk) = player.dive_kind {
            match dk {
                DiveKind::Catch => PlayerAnimKind::CatchDive,
                DiveKind::Tackle | DiveKind::Yardage => PlayerAnimKind::TackleDive,
            }
        } else if player.kick_anim_timer > 0.0 {
            PlayerAnimKind::Kick
        } else if is_kicking_windup {
            PlayerAnimKind::KickWindup
        } else if is_holder_kneeling {
            PlayerAnimKind::HolderKneel
        } else if player.throw_release_timer > 0.0 {
            PlayerAnimKind::ThrowRelease
        } else if let Some(trench_anim) = presnap_trench_stance {
            trench_anim
        } else if (is_settled_presnap && is_shotgun_qb) || snapped_target_qb == Some(binding.owner) {
            PlayerAnimKind::QbShotgunStance
        } else if is_td_celebration {
            PlayerAnimKind::Celebrate
        } else if is_winding_up {
            PlayerAnimKind::ThrowWindup
        } else if should_reach_for_ball {
            PlayerAnimKind::CatchReach
        } else if player.is_wrapping_carrier {
            PlayerAnimKind::TackleWrap
        } else if let Some(ta) = trench_anim_override {
            ta
        } else if is_live && player.stagger_timer > 0.0 && !is_carrier {
            PlayerAnimKind::TrenchStagger
        } else if player.is_engaged_blocking {
            // Fallback if engaged without an explicit trench action (e.g. downfield WR/DB block)
            if player.team == possession {
                PlayerAnimKind::OlPassMirror
            } else {
                PlayerAnimKind::DlHandFight
            }
        } else if in_qb_pocket {
            // Tom Brady directional pocket footwork with high-and-tight two-hand ball carriage!
            select_qb_pocket_anim(player.facing_yaw, horiz_vel)
        } else if is_ol_pass_set {
            if matches!(player.position, Position::Lt | Position::Lg) {
                PlayerAnimKind::PassSetLeft
            } else {
                PlayerAnimKind::PassSetRight
            }
        } else if is_db_backpedal {
            PlayerAnimKind::DbBackpedal
        } else if is_carrier && horiz_speed > 0.7 {
            PlayerAnimKind::BallCarry
        } else if horiz_speed > 5.6 {
            PlayerAnimKind::Sprint
        } else if horiz_speed > 0.7 {
            PlayerAnimKind::Run
        } else {
            PlayerAnimKind::Idle
        };

        if binding.current != Some(desired) {
            if let Some(&node_idx) = visuals.anim_nodes.get(&desired) {
                let blend_ms = match desired {
                    PlayerAnimKind::Kick
                    | PlayerAnimKind::ThrowRelease
                    | PlayerAnimKind::TackleDive
                    | PlayerAnimKind::CatchDive
                    | PlayerAnimKind::GetUp
                    | PlayerAnimKind::OlPassPunch
                    | PlayerAnimKind::DlSwimLeft
                    | PlayerAnimKind::DlSwimRight
                    | PlayerAnimKind::DlRipLeft
                    | PlayerAnimKind::DlRipRight
                    | PlayerAnimKind::DlSpinMove
                    | PlayerAnimKind::TrenchStagger => 50,
                    PlayerAnimKind::CatchReach
                    | PlayerAnimKind::TackleWrap
                    | PlayerAnimKind::ThrowWindup
                    | PlayerAnimKind::KickWindup
                    | PlayerAnimKind::OlAnchorRecoil
                    | PlayerAnimKind::OlRunDrive
                    | PlayerAnimKind::OlReachBlock
                    | PlayerAnimKind::DlBullRush
                    | PlayerAnimKind::DlHandFight
                    | PlayerAnimKind::OlPassMirror => 80,
                    PlayerAnimKind::QbPocketStepUp
                    | PlayerAnimKind::QbDropback
                    | PlayerAnimKind::QbPocketSlideL
                    | PlayerAnimKind::QbPocketSlideR
                    | PlayerAnimKind::QbPocketIdle
                    | PlayerAnimKind::DbBackpedal
                    | PlayerAnimKind::PassSetLeft
                    | PlayerAnimKind::PassSetRight => 100,
                    _ => 140,
                };
                let active =
                    transitions.play(&mut anim_player, node_idx, Duration::from_millis(blend_ms));
                let is_oneshot = matches!(
                    desired,
                    PlayerAnimKind::KickWindup
                        | PlayerAnimKind::Kick
                        | PlayerAnimKind::ThrowWindup
                        | PlayerAnimKind::ThrowRelease
                        | PlayerAnimKind::TackleDive
                        | PlayerAnimKind::CatchDive
                        | PlayerAnimKind::GetUp
                        | PlayerAnimKind::OlPassPunch
                        | PlayerAnimKind::DlSwimLeft
                        | PlayerAnimKind::DlSwimRight
                        | PlayerAnimKind::DlRipLeft
                        | PlayerAnimKind::DlRipRight
                        | PlayerAnimKind::DlSpinMove
                        | PlayerAnimKind::TrenchStagger
                );
                if !is_oneshot {
                    active.repeat();
                    // Desynchronize looping trench cycles organically so 5 OL & 4 DL never move in robotic unison!
                    if matches!(
                        desired,
                        PlayerAnimKind::OlPassMirror
                            | PlayerAnimKind::OlAnchorRecoil
                            | PlayerAnimKind::OlRunDrive
                            | PlayerAnimKind::OlReachBlock
                            | PlayerAnimKind::DlBullRush
                            | PlayerAnimKind::DlHandFight
                            | PlayerAnimKind::PassSetLeft
                            | PlayerAnimKind::PassSetRight
                    ) {
                        let phase_seed = (player.slot_index as f32 * 0.17
                            + if player.team == TeamSide::Away { 0.29 } else { 0.0 })
                            % 0.52;
                        active.seek_to(phase_seed);
                    }
                }
                binding.current = Some(desired);
            }
        }

        if let Some(cur_kind) = binding.current {
            if let Some(&node_idx) = visuals.anim_nodes.get(&cur_kind) {
                if let Some(active) = anim_player.animation_mut(node_idx) {
                    let speed_scale = match cur_kind {
                        PlayerAnimKind::Run => (horiz_speed / 4.8).clamp(0.65, 1.55),
                        PlayerAnimKind::Sprint | PlayerAnimKind::BallCarry => {
                            (horiz_speed / 7.5).clamp(0.75, 1.45)
                        }
                        PlayerAnimKind::DbBackpedal => (horiz_speed / 4.2).clamp(0.80, 1.50),
                        PlayerAnimKind::PassSetLeft | PlayerAnimKind::PassSetRight => {
                            (horiz_speed / 2.4).clamp(0.85, 1.55)
                        }
                        PlayerAnimKind::OlRunDrive | PlayerAnimKind::DlBullRush => {
                            (0.95 + horiz_speed * 0.14 + player.trench_leverage.abs() * 0.25)
                                .clamp(0.85, 1.50)
                        }
                        PlayerAnimKind::OlPassMirror
                        | PlayerAnimKind::OlAnchorRecoil
                        | PlayerAnimKind::OlReachBlock
                        | PlayerAnimKind::DlHandFight => {
                            (0.92 + horiz_speed * 0.12).clamp(0.85, 1.40)
                        }
                        PlayerAnimKind::OlPassPunch
                        | PlayerAnimKind::DlSwimLeft
                        | PlayerAnimKind::DlSwimRight
                        | PlayerAnimKind::DlRipLeft
                        | PlayerAnimKind::DlRipRight
                        | PlayerAnimKind::DlSpinMove
                        | PlayerAnimKind::TrenchStagger => 1.12,
                        PlayerAnimKind::QbPocketStepUp => (horiz_speed / 3.4).clamp(0.85, 1.55),
                        PlayerAnimKind::QbDropback => (horiz_speed / 3.8).clamp(0.80, 1.45),
                        PlayerAnimKind::QbPocketSlideL | PlayerAnimKind::QbPocketSlideR => {
                            (horiz_speed / 3.2).clamp(0.80, 1.50)
                        }
                        PlayerAnimKind::ThrowWindup => 1.25,
                        PlayerAnimKind::KickWindup => 1.15,
                        PlayerAnimKind::Kick => 1.08,
                        PlayerAnimKind::ThrowRelease => 1.22,
                        PlayerAnimKind::GetUp => 1.15,
                        _ => 1.0,
                    };
                    active.set_speed(speed_scale);
                }
            }
        }
    }
}

pub fn update_player_indicators(
    phase: Res<State<PlayPhase>>,
    pause_state: Option<Res<State<crate::replay::GamePauseState>>>,
    control: Res<ControlState>,
    ball_state: Option<Res<BallState>>,
    visuals: Res<PlayerVisualAssets>,
    mut rings: Query<(
        &PlayerHighlightRing,
        &mut Visibility,
        &mut MeshMaterial3d<StandardMaterial>,
    )>,
) {
    let in_replay = pause_state
        .as_deref()
        .is_some_and(|ps| *ps.get() == crate::replay::GamePauseState::InstantReplay);
    if *phase.get() == PlayPhase::PlayCall || in_replay {
        for (_, mut vis, _) in &mut rings {
            *vis = Visibility::Hidden;
        }
        return;
    }
    let carrier = ball_state.as_deref().and_then(|bs| match *bs {
        BallState::Held(e) | BallState::HeldAfterWhistle(e) => Some(e),
        _ => None,
    });

    for (ring, mut vis, mut mat) in &mut rings {
        let is_controlled =
            control.controlled == Some(ring.owner) && !control.ai_takes_over_controlled;
        let is_carrier = carrier == Some(ring.owner);

        if is_carrier {
            *vis = Visibility::Inherited;
            mat.0 = visuals.carrier_ring_mat.clone();
        } else if is_controlled {
            *vis = Visibility::Inherited;
            mat.0 = visuals.controlled_ring_mat.clone();
        } else {
            *vis = Visibility::Hidden;
        }
    }
}

/// Hides the controlled player's visual rig root while in First-Person mode so helmet, eyes,
/// head, and interior body geometry never clip into the camera, and restores it immediately in
/// Third-Person / CoachCam, during Instant Replay, or when switching players.
pub fn update_first_person_head_visibility(
    rig: Res<CameraRig>,
    control: Res<ControlState>,
    pause_state: Option<Res<State<crate::replay::GamePauseState>>>,
    mut player_rigs: Query<(&FirstPersonPlayerRig, &mut Visibility)>,
) {
    let in_replay = pause_state
        .as_deref()
        .is_some_and(|ps| *ps.get() == crate::replay::GamePauseState::InstantReplay);
    let hidden_owner = if !in_replay
        && rig.mode == CameraMode::FirstPerson
        && !control.ai_takes_over_controlled
    {
        control.controlled
    } else {
        None
    };

    for (part, mut vis) in &mut player_rigs {
        let desired = if hidden_owner == Some(part.owner) {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
        if *vis != desired {
            *vis = desired;
        }
    }
}

/// Procedural athletic polish layered cleanly after AnimationGraph playback:
/// 1. Banking roll into sharp cuts & route breaks (from lateral acceleration on `rig_root`).
/// 2. Subtle head-tracking toward the football in flight so WRs & DBs visibly track the pass!
pub fn apply_procedural_motion_polish(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    ball_state: Option<Res<BallState>>,
    ball_tf_q: Query<&Transform, (With<Football>, Without<FootballPlayer>)>,
    mut players: Query<(
        &FootballPlayer,
        &RagdollBoneMap,
        &Transform,
        &LinearVelocity,
        &mut ProceduralMotionState,
    )>,
    mut rig_and_bone_tfs: Query<&mut Transform, (Without<FootballPlayer>, Without<Football>)>,
) {
    let dt = time.delta_secs().max(0.001);
    let is_live = *phase.get() == PlayPhase::LivePlay;
    let ball_pos = ball_tf_q.single().ok().map(|tf| tf.translation);
    let ball_airborne = matches!(
        ball_state.as_deref(),
        Some(BallState::InFlight { .. } | BallState::KickInFlight { .. })
    );

    for (player, bone_map, p_tf, vel, mut motion) in &mut players {
        let horiz_vel = Vec3::new(vel.x, 0.0, vel.z);
        let speed = horiz_vel.length();

        if player.ragdoll_active || player.knocked_down || player.dive_kind.is_some() {
            motion.prev_vel = horiz_vel;
            motion.bank_roll = 0.0;
            motion.head_yaw = 0.0;
            motion.head_pitch = 0.0;
            if let Some(rig_root) = bone_map.rig_root {
                if let Ok(mut rtf) = rig_and_bone_tfs.get_mut(rig_root) {
                    rtf.rotation = Quat::IDENTITY;
                }
            }
            continue;
        }

        // 1. Athletic banking lean into cuts/turns & route-break hip-drop!
        let accel = (horiz_vel - motion.prev_vel) / dt;
        motion.prev_vel = horiz_vel;
        let facing_fwd = Vec3::new(-player.facing_yaw.sin(), 0.0, -player.facing_yaw.cos());
        let facing_right = Vec3::new(player.facing_yaw.cos(), 0.0, -player.facing_yaw.sin());
        let lateral_accel = accel.dot(facing_right);
        let fwd_accel = accel.dot(facing_fwd);
        let target_roll = if is_live && speed > 2.2 && !player.is_engaged_blocking {
            // Lean INTO the turn: accelerating right (+X) tilts top right (-Z roll around -Z fwd)
            (-lateral_accel * 0.017 * (speed / 6.5).clamp(0.3, 1.15)).clamp(-0.22, 0.22)
        } else {
            0.0
        };
        motion.bank_roll += (target_roll - motion.bank_roll) * (dt * 10.0).min(1.0);

        // 1b. Procedural trench leverage pitch, pad-pop contact recoil, route-break hip dip & skill overlays!
        let mut skill_root_rot = Quat::from_rotation_z(motion.bank_roll);
        let mut skill_root_y_offset = 0.0_f32;

        // Route-break hip drop when WRs/RBs brake sharply into a cut
        if is_live && !player.is_engaged_blocking && speed > 2.4 && fwd_accel < -3.5 {
            let cut_drop = ((-fwd_accel - 3.5) * 0.012).clamp(0.0, 0.075);
            skill_root_y_offset -= cut_drop;
        }

        // Dynamic trench leverage lean: winner drives low & forward, loser braces back!
        if is_live && player.is_engaged_blocking {
            let lev_pitch = (-player.trench_leverage * 0.14).clamp(-0.14, 0.14);
            skill_root_rot = Quat::from_rotation_x(lev_pitch) * skill_root_rot;
            skill_root_y_offset -= player.trench_leverage.abs() * 0.03;
        }

        // Crisp pad-pop shock jolt on spine/chest when initial contact or punch lands!
        if is_live && player.trench_impact_timer > 0.0 {
            let imp_u = (player.trench_impact_timer / 0.18).clamp(0.0, 1.0);
            let shock = (imp_u * std::f32::consts::PI).sin();
            if let Some(spine_e) = bone_map.spine {
                if let Ok(mut stf) = rig_and_bone_tfs.get_mut(spine_e) {
                    stf.rotation = (stf.rotation * Quat::from_rotation_x(0.16 * shock)).normalize();
                }
            }
            if let Some(chest_e) = bone_map.chest {
                if let Ok(mut ctf) = rig_and_bone_tfs.get_mut(chest_e) {
                    ctf.rotation = (ctf.rotation * Quat::from_rotation_x(0.14 * shock)).normalize();
                }
            }
        }

        if let Some(sk) = player.active_skill_move {
            let dur = player.skill_move_duration.max(0.01);
            let frac = (1.0 - (player.skill_move_timer / dur)).clamp(0.0, 1.0);
            let envelope = (frac * std::f32::consts::PI).sin();
            match sk {
                crate::player::SkillMoveKind::Spin => {
                    skill_root_rot =
                        Quat::from_rotation_y(frac * std::f32::consts::TAU) * skill_root_rot;
                }
                crate::player::SkillMoveKind::JukeLeft => {
                    skill_root_rot = Quat::from_rotation_z(0.36 * envelope)
                        * Quat::from_rotation_y(0.24 * envelope);
                    skill_root_y_offset -= 0.10 * envelope;
                }
                crate::player::SkillMoveKind::JukeRight => {
                    skill_root_rot = Quat::from_rotation_z(-0.36 * envelope)
                        * Quat::from_rotation_y(-0.24 * envelope);
                    skill_root_y_offset -= 0.10 * envelope;
                }
                crate::player::SkillMoveKind::Truck => {
                    skill_root_rot =
                        Quat::from_rotation_x(-0.34 * envelope) * skill_root_rot;
                    skill_root_y_offset -= 0.08 * envelope;
                }
                crate::player::SkillMoveKind::HitStick => {
                    skill_root_rot =
                        Quat::from_rotation_x(-0.48 * envelope) * skill_root_rot;
                    skill_root_y_offset -= 0.12 * envelope;
                }
                crate::player::SkillMoveKind::QbSlide => {
                    // Feet-first baseball slide recline!
                    let slide_env = (frac * 1.6).min(1.0);
                    skill_root_rot = Quat::from_rotation_x(1.05 * slide_env);
                    skill_root_y_offset = -0.52 * slide_env;
                }
                crate::player::SkillMoveKind::StiffArm => {
                    skill_root_rot = Quat::from_rotation_y(-0.28 * envelope) * skill_root_rot;
                    if let Some(arm_e) = bone_map.upper_arm_r {
                        if let Ok(mut atf) = rig_and_bone_tfs.get_mut(arm_e) {
                            atf.rotation =
                                (atf.rotation * Quat::from_rotation_x(-1.15 * envelope)).normalize();
                        }
                    }
                    if let Some(fore_e) = bone_map.lower_arm_r {
                        if let Ok(mut ftf) = rig_and_bone_tfs.get_mut(fore_e) {
                            ftf.rotation =
                                (ftf.rotation * Quat::from_rotation_x(0.45 * envelope)).normalize();
                        }
                    }
                }
                // Pass-rush moves now play full-body 30 FPS skeletal animations (`DlSwim*`, `DlRip*`, `DlSpinMove`, `DlBullRush`)!
                crate::player::SkillMoveKind::PassRushBull
                | crate::player::SkillMoveKind::PassRushSwimLeft
                | crate::player::SkillMoveKind::PassRushSwimRight
                | crate::player::SkillMoveKind::PassRushRipLeft
                | crate::player::SkillMoveKind::PassRushRipRight
                | crate::player::SkillMoveKind::PassRushSpin => {}
                crate::player::SkillMoveKind::StripAttempt => {
                    if let Some(arm_e) = bone_map.upper_arm_r {
                        if let Ok(mut atf) = rig_and_bone_tfs.get_mut(arm_e) {
                            atf.rotation =
                                (atf.rotation * Quat::from_rotation_x(-0.95 * envelope)).normalize();
                        }
                    }
                }
            }
        }
        if let Some(rig_root) = bone_map.rig_root {
            if let Ok(mut rtf) = rig_and_bone_tfs.get_mut(rig_root) {
                rtf.rotation = skill_root_rot;
                let base_y = -(1.88 * player.build_scale.y * 0.5);
                rtf.translation.y = base_y + skill_root_y_offset;
            }
        }

        // 2. Subtle procedural head-tracking toward airborne football!
        let (target_hyaw, target_hpitch) = if is_live && ball_airborne {
            if let Some(bpos) = ball_pos {
                let to_ball = bpos - (p_tf.translation + Vec3::Y * 0.65);
                let dist = to_ball.length();
                if dist > 0.6 && dist < 38.0 {
                    let local_dir = p_tf.rotation.inverse() * (to_ball / dist);
                    // Forward is -Z, right is +X, up is +Y
                    let yaw = (-local_dir.x).atan2(-local_dir.z).clamp(-0.52, 0.52);
                    let pitch = local_dir.y.asin().clamp(-0.22, 0.36);
                    (yaw, pitch)
                } else {
                    (0.0, 0.0)
                }
            } else {
                (0.0, 0.0)
            }
        } else {
            (0.0, 0.0)
        };
        motion.head_yaw += (target_hyaw - motion.head_yaw) * (dt * 9.0).min(1.0);
        motion.head_pitch += (target_hpitch - motion.head_pitch) * (dt * 9.0).min(1.0);

        if motion.head_yaw.abs() > 0.005 || motion.head_pitch.abs() > 0.005 {
            if let Some(head_e) = bone_map.head {
                if let Ok(mut htf) = rig_and_bone_tfs.get_mut(head_e) {
                    let delta = Quat::from_euler(EulerRot::YXZ, motion.head_yaw, motion.head_pitch, 0.0);
                    htf.rotation = (htf.rotation * delta).normalize();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qb_pocket_anim_selects_step_up_dropback_and_slides() {
        // Facing -Z (yaw = 0): -Z is forward (step up), +Z is backward (dropback), +X is right, -X is left
        assert_eq!(
            select_qb_pocket_anim(0.0, Vec3::new(0.0, 0.0, 0.1)),
            PlayerAnimKind::QbPocketIdle
        );
        assert_eq!(
            select_qb_pocket_anim(0.0, Vec3::new(0.0, 0.0, -3.2)),
            PlayerAnimKind::QbPocketStepUp
        );
        assert_eq!(
            select_qb_pocket_anim(0.0, Vec3::new(0.0, 0.0, 3.5)),
            PlayerAnimKind::QbDropback
        );
        assert_eq!(
            select_qb_pocket_anim(0.0, Vec3::new(-2.8, 0.0, 0.0)),
            PlayerAnimKind::QbPocketSlideL
        );
        assert_eq!(
            select_qb_pocket_anim(0.0, Vec3::new(2.8, 0.0, 0.0)),
            PlayerAnimKind::QbPocketSlideR
        );
    }

    #[test]
    fn qb_pocket_anim_respects_reversed_drive_direction() {
        // Facing +Z (yaw = PI): +Z is forward (step up), -Z is dropback, -X is right, +X is left
        let yaw = std::f32::consts::PI;
        assert_eq!(
            select_qb_pocket_anim(yaw, Vec3::new(0.0, 0.0, 3.0)),
            PlayerAnimKind::QbPocketStepUp
        );
        assert_eq!(
            select_qb_pocket_anim(yaw, Vec3::new(0.0, 0.0, -3.0)),
            PlayerAnimKind::QbDropback
        );
        assert_eq!(
            select_qb_pocket_anim(yaw, Vec3::new(2.5, 0.0, 0.0)),
            PlayerAnimKind::QbPocketSlideL
        );
        assert_eq!(
            select_qb_pocket_anim(yaw, Vec3::new(-2.5, 0.0, 0.0)),
            PlayerAnimKind::QbPocketSlideR
        );
    }

    #[test]
    fn presnap_ol_stances_match_position_and_play_type() {
        let pass_blk = PlayAssignment::PassBlock { drop_depth_yards: 3.0 };
        let run_blk = PlayAssignment::RunBlock { push_dir: (0.0, 1.0) };
        let home_yaw = std::f32::consts::PI; // facing +Z, right is -X

        assert_eq!(
            select_presnap_lineman_anim(Position::C, &pass_blk, home_yaw, 0.0, false),
            Some(PlayerAnimKind::OlCenterStance)
        );
        assert_eq!(
            select_presnap_lineman_anim(Position::Lg, &pass_blk, home_yaw, 1.4, false),
            Some(PlayerAnimKind::OlThreePointLeft)
        );
        assert_eq!(
            select_presnap_lineman_anim(Position::Rg, &pass_blk, home_yaw, -1.4, false),
            Some(PlayerAnimKind::ThreePointStance)
        );
        // Tackles: 2-point on pass plays, outside-hand 3-point on run plays!
        assert_eq!(
            select_presnap_lineman_anim(Position::Lt, &pass_blk, home_yaw, 2.9, false),
            Some(PlayerAnimKind::OlTwoPointLeft)
        );
        assert_eq!(
            select_presnap_lineman_anim(Position::Rt, &pass_blk, home_yaw, -2.9, false),
            Some(PlayerAnimKind::OlTwoPointRight)
        );
        assert_eq!(
            select_presnap_lineman_anim(Position::Lt, &run_blk, home_yaw, 2.9, false),
            Some(PlayerAnimKind::OlThreePointLeft)
        );
        assert_eq!(
            select_presnap_lineman_anim(Position::Rt, &run_blk, home_yaw, -2.9, false),
            Some(PlayerAnimKind::ThreePointStance)
        );
        // Kickoff: no 3-point stances!
        assert_eq!(
            select_presnap_lineman_anim(Position::Te, &run_blk, home_yaw, -2.5, true),
            None
        );
    }

    #[test]
    fn glb_contains_all_43_player_animations_by_exact_name() {
        let glb_path = if std::path::Path::new("assets/models/player.glb").exists() {
            "assets/models/player.glb"
        } else {
            "../../assets/models/player.glb"
        };
        let bytes = std::fs::read(glb_path).expect("assets/models/player.glb must exist");
        assert!(bytes.len() > 20 && &bytes[0..4] == b"glTF");
        let json_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        assert_eq!(&bytes[16..20], b"JSON");
        let json_str = std::str::from_utf8(&bytes[20..20 + json_len]).unwrap();

        for (kind, name) in PlayerAnimKind::ALL {
            let needle = format!("\"name\":\"{name}\"");
            assert!(
                json_str.contains(&needle),
                "player.glb is missing animation clip {name:?} for {kind:?}"
            );
        }
        assert_eq!(PlayerAnimKind::ALL.len(), 43);
    }
}
