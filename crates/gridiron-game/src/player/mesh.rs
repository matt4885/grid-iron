use std::collections::HashMap;
use std::time::Duration;

use avian3d::prelude::*;
use bevy::gltf::GltfMaterialName;
use bevy::prelude::*;
use gridiron_core::{Position, *};

use crate::ball::{BallState, Football, ThrowChargeState};
use crate::field::MatchState;
use crate::player::{
    is_qb_pocket_mode, ControlState, DiveKind, FootballPlayer, PlayPhase, PlayerControlIntent,
    RagdollBoneMap,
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
    TackleWrap,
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
}

impl PlayerAnimKind {
    const ALL: [(PlayerAnimKind, &'static str); 24] = [
        (PlayerAnimKind::Idle, "Idle"),
        (PlayerAnimKind::ThreePointStance, "ThreePointStance"),
        (PlayerAnimKind::Run, "Run"),
        (PlayerAnimKind::Sprint, "Sprint"),
        (PlayerAnimKind::BallCarry, "BallCarry"),
        (PlayerAnimKind::ThrowWindup, "ThrowWindup"),
        (PlayerAnimKind::ThrowRelease, "ThrowRelease"),
        (PlayerAnimKind::CatchReach, "CatchReach"),
        (PlayerAnimKind::BlockEngage, "BlockEngage"),
        (PlayerAnimKind::TackleWrap, "TackleWrap"),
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
    ];
}

#[derive(Resource, Default)]
pub struct PlayerVisualAssets {
    pub player_gltf: Handle<Gltf>,
    pub player_scene: Handle<WorldAsset>,
    pub anim_graph: Option<Handle<AnimationGraph>>,
    pub anim_nodes: HashMap<PlayerAnimKind, AnimationNodeIndex>,

    // Away team override materials (Home uses the PGFL Navy/Gold/White built into player.glb!)
    pub away_jersey: Handle<StandardMaterial>,
    pub away_accent: Handle<StandardMaterial>,
    pub away_pants: Handle<StandardMaterial>,
    pub away_helmet: Handle<StandardMaterial>,
    pub away_helmet_stripe: Handle<StandardMaterial>,
    pub away_socks: Handle<StandardMaterial>,
    pub skin_tones: Vec<Handle<StandardMaterial>>,

    // Ground highlight rings
    pub controlled_ring_mat: Handle<StandardMaterial>,
    pub carrier_ring_mat: Handle<StandardMaterial>,
    pub ring_mesh: Handle<Mesh>,
}

#[derive(Component)]
pub struct PendingPlayerRigSetup {
    pub owner: Entity,
    pub team: TeamSide,
    pub slot_index: usize,
    pub build_scale: Vec3,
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

pub fn init_player_visual_assets(
    mut assets: ResMut<PlayerVisualAssets>,
    asset_server: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    assets.player_gltf = asset_server.load("models/player.glb");
    assets.player_scene =
        asset_server.load(GltfAssetLabel::Scene(0).from_asset("models/player.glb"));

    assets.away_jersey = materials.add(StandardMaterial {
        base_color: Color::srgb(0.72, 0.11, 0.15),
        perceptual_roughness: 0.70,
        ..default()
    });
    assets.away_accent = materials.add(StandardMaterial {
        base_color: Color::srgb(0.92, 0.93, 0.95),
        perceptual_roughness: 0.50,
        ..default()
    });
    assets.away_pants = materials.add(StandardMaterial {
        base_color: Color::srgb(0.18, 0.20, 0.24),
        perceptual_roughness: 0.74,
        ..default()
    });
    assets.away_helmet = materials.add(StandardMaterial {
        base_color: Color::srgb(0.88, 0.89, 0.92),
        metallic: 0.35,
        perceptual_roughness: 0.20,
        ..default()
    });
    assets.away_helmet_stripe = materials.add(StandardMaterial {
        base_color: Color::srgb(0.72, 0.11, 0.15),
        perceptual_roughness: 0.28,
        ..default()
    });
    assets.away_socks = materials.add(StandardMaterial {
        base_color: Color::srgb(0.72, 0.11, 0.15),
        perceptual_roughness: 0.80,
        ..default()
    });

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
                perceptual_roughness: 0.78,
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
    world_pos: Vec3,
    facing_yaw: f32,
) -> Entity {
    let attrs = slot.position.default_attributes();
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
                position: slot.position,
                jersey: slot.jersey,
                attributes: attrs,
                build_scale,
                assignment: slot.assignment.clone(),
                route_waypoint_idx: 0,
                start_world_pos: spawn_pos,
                stamina: 1.0,
                knocked_down: false,
                ragdoll_active: false,
                touched_by_opponent_for_down: false,
                fall_timer: 0.0,
                ragdoll_settle_timer: 0.0,
                getup_timer: 0.0,
                dive_kind: None,
                dive_timer: 0.0,
                stagger_timer: 0.0,
                action_cooldown: 0.0,
                facing_yaw,
                is_engaged_blocking: false,
                engaged_face_dir: Vec3::ZERO,
                shed_timer: 0.0,
                rush_move_timer: 0.45,
                is_wrapping_carrier: false,
                has_thrown_or_handed_off: false,
                wrapped_by: Vec::new(),
                wrap_timer: 0.0,
                best_forward_yard: None,
                possession_gain_own_yard: None,
                exited_own_endzone: false,
                tracked_target_vel: Vec3::ZERO,
                right_elbow_bone: None,
                right_hand_bone: None,
                left_hand_bone: None,
                kick_anim_timer: 0.0,
                throw_release_timer: 0.0,
                ai_throw_windup_timer: 0.0,
                ai_pending_throw_vel: None,
            },
            RagdollBoneMap::default(),
            PlayerControlIntent::default(),
            RigidBody::Dynamic,
            Collider::capsule(radius, cyl_len),
            Mass(attrs.mass_kg),
            LockedAxes::ROTATION_LOCKED,
            LinearDamping(0.35),
            AngularDamping(1.2),
            Friction::new(0.65),
            Restitution::new(0.08),
            CollidingEntities::default(),
            CollisionEventsEnabled,
            Transform::from_translation(spawn_pos).with_rotation(Quat::from_rotation_y(facing_yaw)),
            Visibility::default(),
        ))
        .id();

    let feet_y = -center_y;

    commands.entity(root).with_children(|parent| {
        parent.spawn((
            PendingPlayerRigSetup {
                owner: root,
                team,
                slot_index,
                build_scale,
            },
            WorldAssetRoot(visuals.player_scene.clone()),
            Transform::from_xyz(0.0, feet_y, 0.0).with_scale(build_scale),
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

/// Binds each instantiated `player.glb` rig to the shared `AnimationGraph`, populates `RagdollBoneMap`,
/// swaps team uniform materials + varied skin tones, and counter-scales heavy lineman helmets.
pub fn setup_spawned_player_rigs(
    mut commands: Commands,
    visuals: Res<PlayerVisualAssets>,
    pending_query: Query<(Entity, &PendingPlayerRigSetup)>,
    children_query: Query<&Children>,
    names_query: Query<&Name>,
    mut anim_players: Query<&mut AnimationPlayer>,
    mut mesh_mats: Query<(&GltfMaterialName, &mut MeshMaterial3d<StandardMaterial>)>,
    mut transforms: Query<&mut Transform>,
    mut players: Query<(&mut FootballPlayer, &mut RagdollBoneMap)>,
) {
    let Some(ref graph_handle) = visuals.anim_graph else {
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
                transitions
                    .play(&mut player, idle_idx, Duration::ZERO)
                    .repeat();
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
            let idx = (pending.slot_index + if pending.team == TeamSide::Away { 2 } else { 0 })
                % visuals.skin_tones.len();
            Some(visuals.skin_tones[idx].clone())
        };

        let mut bone_map = RagdollBoneMap {
            anim_player: Some(anim_entity),
            rig_root: Some(rig_root),
            ..default()
        };

        for desc in children_query.iter_descendants(rig_root) {
            if let Ok((mat_name, mut mat)) = mesh_mats.get_mut(desc) {
                if pending.team == TeamSide::Away {
                    match mat_name.0.as_str() {
                        "Jersey" => mat.0 = visuals.away_jersey.clone(),
                        "JerseyAccent" => mat.0 = visuals.away_accent.clone(),
                        "Pants" => mat.0 = visuals.away_pants.clone(),
                        "HelmetShell" => mat.0 = visuals.away_helmet.clone(),
                        "HelmetStripe" => mat.0 = visuals.away_helmet_stripe.clone(),
                        "Socks" => mat.0 = visuals.away_socks.clone(),
                        _ => {}
                    }
                }
                if mat_name.0 == "Skin" {
                    if let Some(ref skin_mat) = skin_choice {
                        mat.0 = skin_mat.clone();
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
                        if pending.build_scale.x > 1.08 {
                            if let Ok(mut tf) = transforms.get_mut(desc) {
                                let inv_x = 1.0 / pending.build_scale.x.powf(0.70);
                                let inv_z = 1.0 / pending.build_scale.z.powf(0.70);
                                tf.scale = Vec3::new(inv_x, 1.0, inv_z);
                            }
                        }
                    }
                    "Shoulder.L" => bone_map.shoulder_l = Some(desc),
                    "UpperArm.L" => bone_map.upper_arm_l = Some(desc),
                    "LowerArm.L" => bone_map.lower_arm_l = Some(desc),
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
    ball_tf_q: Query<&Transform, (With<Football>, Without<FootballPlayer>)>,
    players: Query<(&Transform, &LinearVelocity, &FootballPlayer, &PlayerControlIntent)>,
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
    let (possession, los_yd, is_kickoff) = match_state
        .as_deref()
        .map(|ms| {
            (
                ms.rules.possession,
                ms.rules.line_of_scrimmage_yd,
                matches!(ms.rules.snap_kind, SnapKind::Kickoff { .. }),
            )
        })
        .unwrap_or((TeamSide::Home, 25.0, false));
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
        let Ok((p_tf, vel, player, intent)) = players.get(binding.owner) else {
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
        let presnap_trench_stance = if is_presnap {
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
            && player.dive_kind.is_none()
            && player.getup_timer <= 0.0
            && ball_world_pos.is_some_and(|bpos| {
                let dist = p_tf.translation.distance(bpos);
                match ball_state.as_deref() {
                    Some(BallState::InFlight {
                        thrower,
                        thrower_team,
                        flight_time,
                        ..
                    }) => {
                        *flight_time > 0.14
                            && binding.owner != *thrower
                            && dist < 5.5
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

        let desired = if player.getup_timer > 0.0 {
            PlayerAnimKind::GetUp
        } else if let Some(dk) = player.dive_kind {
            match dk {
                DiveKind::Catch => PlayerAnimKind::CatchDive,
                DiveKind::Tackle | DiveKind::Yardage => PlayerAnimKind::TackleDive,
            }
        } else if player.kick_anim_timer > 0.0 {
            PlayerAnimKind::Kick
        } else if player.throw_release_timer > 0.0 {
            PlayerAnimKind::ThrowRelease
        } else if let Some(trench_anim) = presnap_trench_stance {
            trench_anim
        } else if (is_presnap && is_shotgun_qb) || snapped_target_qb == Some(binding.owner) {
            PlayerAnimKind::QbShotgunStance
        } else if is_winding_up {
            PlayerAnimKind::ThrowWindup
        } else if should_reach_for_ball {
            PlayerAnimKind::CatchReach
        } else if player.is_wrapping_carrier {
            PlayerAnimKind::TackleWrap
        } else if player.is_engaged_blocking {
            PlayerAnimKind::BlockEngage
        } else if in_qb_pocket {
            // Tom Brady directional pocket footwork with high-and-tight two-hand ball carriage!
            select_qb_pocket_anim(player.facing_yaw, horiz_vel)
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
                    | PlayerAnimKind::GetUp => 55,
                    PlayerAnimKind::CatchReach
                    | PlayerAnimKind::TackleWrap
                    | PlayerAnimKind::ThrowWindup => 85,
                    PlayerAnimKind::QbPocketStepUp
                    | PlayerAnimKind::QbDropback
                    | PlayerAnimKind::QbPocketSlideL
                    | PlayerAnimKind::QbPocketSlideR
                    | PlayerAnimKind::QbPocketIdle => 105,
                    _ => 150,
                };
                let active =
                    transitions.play(&mut anim_player, node_idx, Duration::from_millis(blend_ms));
                if !matches!(
                    desired,
                    PlayerAnimKind::Kick
                        | PlayerAnimKind::ThrowWindup
                        | PlayerAnimKind::ThrowRelease
                        | PlayerAnimKind::TackleDive
                        | PlayerAnimKind::CatchDive
                        | PlayerAnimKind::GetUp
                ) {
                    active.repeat();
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
                        PlayerAnimKind::QbPocketStepUp => (horiz_speed / 3.4).clamp(0.85, 1.55),
                        PlayerAnimKind::QbDropback => (horiz_speed / 3.8).clamp(0.80, 1.45),
                        PlayerAnimKind::QbPocketSlideL | PlayerAnimKind::QbPocketSlideR => {
                            (horiz_speed / 3.2).clamp(0.80, 1.50)
                        }
                        PlayerAnimKind::ThrowWindup => 1.25,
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
    control: Res<ControlState>,
    ball_state: Option<Res<BallState>>,
    visuals: Res<PlayerVisualAssets>,
    mut rings: Query<(
        &PlayerHighlightRing,
        &mut Visibility,
        &mut MeshMaterial3d<StandardMaterial>,
    )>,
) {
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
}
