use std::collections::HashMap;
use std::time::Duration;

use bevy::gltf::GltfMaterialName;
use bevy::prelude::*;
use gridiron_core::*;

use crate::ball::{Football, PlayDeadMessage};
use crate::field::MatchState;
use crate::officiating::PenaltyFlagThrownMessage;
use crate::player::{angle_diff, horizontal_dir_to_yaw, FootballPlayer, PlayPhase};
use crate::replay::GamePauseState;

pub struct OfficialsPlugin;

impl Plugin for OfficialsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RefereeVisualAssets>()
            .add_systems(Startup, (init_referee_visuals, spawn_officiating_crew, spawn_chain_gang).chain())
            .add_systems(OnEnter(PlayPhase::PlayCall), position_crew_presnap)
            .add_systems(OnEnter(PlayPhase::PreSnap), position_crew_presnap)
            .add_systems(
                Update,
                (
                    build_referee_animation_graph,
                    setup_spawned_referee_rigs,
                    handle_official_signals.run_if(in_state(GamePauseState::Running)),
                    update_officiating_crew_ai.run_if(in_state(GamePauseState::Running)),
                    drive_referee_animations.run_if(in_state(GamePauseState::Running)),
                    update_chain_gang_markers,
                )
                    .chain(),
            );
    }
}

/// The 7-man NFL officiating crew on the field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OfficialRole {
    /// Head Referee — White Hat! Behind the offensive backfield.
    Referee,
    /// Umpire — Black Hat, behind the defensive line / linebackers.
    Umpire,
    /// Down Judge — West sideline (`-X`) on the Line of Scrimmage (with the Chain Gang).
    DownJudge,
    /// Line Judge — East sideline (`+X`) on the Line of Scrimmage.
    LineJudge,
    /// Field Judge — East sideline (`+X`) 20 yards downfield; under East upright on FG/PAT!
    FieldJudge,
    /// Side Judge — West sideline (`-X`) 20 yards downfield; under West upright on FG/PAT!
    SideJudge,
    /// Back Judge — Deep middle 22 yards downfield.
    BackJudge,
}

impl OfficialRole {
    pub const ALL: [OfficialRole; 7] = [
        OfficialRole::Referee,
        OfficialRole::Umpire,
        OfficialRole::DownJudge,
        OfficialRole::LineJudge,
        OfficialRole::FieldJudge,
        OfficialRole::SideJudge,
        OfficialRole::BackJudge,
    ];

    pub fn is_white_hat(self) -> bool {
        self == OfficialRole::Referee
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RefAnimKind {
    Idle,
    Jog,
    Sprint,
    SignalTouchdown,
    SignalIncomplete,
    ThrowFlag,
}

impl RefAnimKind {
    const ALL: [(RefAnimKind, &'static str); 6] = [
        (RefAnimKind::Idle, "Idle"),
        (RefAnimKind::Jog, "Jog"),
        (RefAnimKind::Sprint, "Sprint"),
        (RefAnimKind::SignalTouchdown, "SignalTouchdown"),
        (RefAnimKind::SignalIncomplete, "SignalIncomplete"),
        (RefAnimKind::ThrowFlag, "ThrowFlag"),
    ];
}

#[derive(Component)]
pub struct Official {
    pub role: OfficialRole,
    pub facing_yaw: f32,
    pub speed: f32,
    pub active_signal: Option<RefAnimKind>,
    pub signal_timer: f32,
}

#[derive(Component)]
struct PendingRefereeRigSetup {
    owner: Entity,
    is_white_hat: bool,
    skin_idx: usize,
}

#[derive(Component)]
struct RefereeAnimBinding {
    owner: Entity,
    current: Option<RefAnimKind>,
}

#[derive(Component)]
struct ChainDownBox {
    /// `-1.0` = West (primary Chain Crew), `+1.0` = East (auxiliary Chain Crew).
    side: f32,
}

#[derive(Component)]
struct ChainRearPole;

#[derive(Component)]
struct ChainFirstDownPole {
    /// `-1.0` = West (primary 1st-down pole), `+1.0` = East (auxiliary 1st-down marker).
    side: f32,
}

#[derive(Component)]
struct ChainLinkBar;

#[derive(Resource, Default)]
struct RefereeVisualAssets {
    gltf_handle: Handle<Gltf>,
    scene_handle: Handle<WorldAsset>,
    anim_graph: Option<Handle<AnimationGraph>>,
    anim_nodes: HashMap<RefAnimKind, AnimationNodeIndex>,
    white_cap_mat: Handle<StandardMaterial>,
    black_piping_mat: Handle<StandardMaterial>,
    skin_tones: Vec<Handle<StandardMaterial>>,
}

fn init_referee_visuals(
    asset_server: Res<AssetServer>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut visuals: ResMut<RefereeVisualAssets>,
) {
    visuals.gltf_handle = asset_server.load("models/referee.glb");
    visuals.scene_handle = asset_server.load(GltfAssetLabel::Scene(0).from_asset("models/referee.glb"));

    visuals.white_cap_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.96, 0.97, 0.98),
        perceptual_roughness: 0.65,
        ..default()
    });
    visuals.black_piping_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.08, 0.08, 0.10),
        perceptual_roughness: 0.65,
        ..default()
    });
    visuals.skin_tones = [
        Color::srgb(0.84, 0.67, 0.54),
        Color::srgb(0.74, 0.54, 0.40),
        Color::srgb(0.56, 0.38, 0.27),
        Color::srgb(0.38, 0.25, 0.18),
    ]
    .into_iter()
    .map(|c| {
        materials.add(StandardMaterial {
            base_color: c,
            perceptual_roughness: 0.72,
            ..default()
        })
    })
    .collect();
}

fn build_referee_animation_graph(
    gltfs: Res<Assets<Gltf>>,
    mut graphs: ResMut<Assets<AnimationGraph>>,
    mut visuals: ResMut<RefereeVisualAssets>,
) {
    if visuals.anim_graph.is_some() {
        return;
    }
    let Some(gltf) = gltfs.get(&visuals.gltf_handle) else {
        return;
    };

    let mut graph = AnimationGraph::new();
    let mut nodes = HashMap::new();
    for (kind, name) in RefAnimKind::ALL {
        if let Some(clip) = gltf.named_animations.get(name) {
            let idx = graph.add_clip(clip.clone(), 1.0, graph.root);
            nodes.insert(kind, idx);
        }
    }
    visuals.anim_graph = Some(graphs.add(graph));
    visuals.anim_nodes = nodes;
}

fn spawn_officiating_crew(mut commands: Commands, visuals: Res<RefereeVisualAssets>) {
    for (i, role) in OfficialRole::ALL.iter().copied().enumerate() {
        let root = commands
            .spawn((
                Official {
                    role,
                    facing_yaw: 0.0,
                    speed: 0.0,
                    active_signal: None,
                    signal_timer: 0.0,
                },
                Transform::from_xyz(-FIELD_HALF_WIDTH_M - 1.5, 0.0, (i as f32 - 3.0) * 8.0),
                Visibility::default(),
            ))
            .id();

        commands.entity(root).with_children(|parent| {
            parent.spawn((
                PendingRefereeRigSetup {
                    owner: root,
                    is_white_hat: role.is_white_hat(),
                    skin_idx: i,
                },
                WorldAssetRoot(visuals.scene_handle.clone()),
                Transform::IDENTITY,
            ));
        });
    }
}

fn setup_spawned_referee_rigs(
    mut commands: Commands,
    visuals: Res<RefereeVisualAssets>,
    pending_q: Query<(Entity, &PendingRefereeRigSetup)>,
    children_q: Query<&Children>,
    mut anim_players: Query<&mut AnimationPlayer>,
    mut mesh_mats: Query<(&GltfMaterialName, &mut MeshMaterial3d<StandardMaterial>)>,
) {
    let Some(ref graph_handle) = visuals.anim_graph else {
        return;
    };

    for (rig_root, pending) in &pending_q {
        let mut anim_entity = None;
        for desc in children_q.iter_descendants(rig_root) {
            if anim_players.contains(desc) {
                anim_entity = Some(desc);
                break;
            }
        }
        let Some(anim_e) = anim_entity else {
            continue;
        };

        if let Ok(mut ap) = anim_players.get_mut(anim_e) {
            let mut transitions = AnimationTransitions::new();
            if let Some(&idle_idx) = visuals.anim_nodes.get(&RefAnimKind::Idle) {
                transitions.play(&mut ap, idle_idx, Duration::ZERO).repeat();
            }
            commands.entity(anim_e).insert((
                AnimationGraphHandle(graph_handle.clone()),
                transitions,
                RefereeAnimBinding {
                    owner: pending.owner,
                    current: Some(RefAnimKind::Idle),
                },
            ));
        }

        let skin_mat = if visuals.skin_tones.is_empty() {
            None
        } else {
            Some(visuals.skin_tones[pending.skin_idx % visuals.skin_tones.len()].clone())
        };

        for desc in children_q.iter_descendants(rig_root) {
            if let Ok((mat_name, mut mat)) = mesh_mats.get_mut(desc) {
                match mat_name.0.as_str() {
                    "RefCap" if pending.is_white_hat => {
                        mat.0 = visuals.white_cap_mat.clone();
                    }
                    "RefCapPiping" if pending.is_white_hat => {
                        mat.0 = visuals.black_piping_mat.clone();
                    }
                    "RefSkin" => {
                        if let Some(ref sm) = skin_mat {
                            mat.0 = sm.clone();
                        }
                    }
                    _ => {}
                }
            }
        }

        commands.entity(rig_root).remove::<PendingRefereeRigSetup>();
    }
}

/// Spawns authentic NFL sideline chain markers on BOTH sidelines:
/// - **West sideline (`-X`, Primary Chain Crew):** Down Box at LOS + 10-yard Rear & Front
///   chain poles (`chain_pole.glb`) connected by the 10-yard silver chain.
/// - **East sideline (`+X`, Auxiliary Chain Crew):** Auxiliary Down Box at LOS + Auxiliary
///   1st-Down marker pole (`chain_pole.glb`, no chain on the auxiliary side, matching real NFL rules).
fn spawn_chain_gang(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let chain_pole_scene: Handle<WorldAsset> =
        asset_server.load(GltfAssetLabel::Scene(0).from_asset("models/chain_pole.glb"));
    let down_box_scene: Handle<WorldAsset> =
        asset_server.load(GltfAssetLabel::Scene(0).from_asset("models/down_box.glb"));

    let chain_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.84, 0.86, 0.90),
        metallic: 0.85,
        perceptual_roughness: 0.28,
        ..default()
    });

    let down_box_x = FIELD_HALF_WIDTH_M + 2.05;
    let chain_x = FIELD_HALF_WIDTH_M + 2.65;

    for side in [-1.0_f32, 1.0_f32] {
        let facing_inward = if side > 0.0 {
            Quat::from_rotation_y(std::f32::consts::PI)
        } else {
            Quat::IDENTITY
        };

        // Sideline Down Box (LOS marker) on both West & East sidelines
        commands.spawn((
            ChainDownBox { side },
            Transform::from_xyz(side * down_box_x, 0.0, 0.0).with_rotation(facing_inward),
            Visibility::default(),
            children![(
                WorldAssetRoot(down_box_scene.clone()),
                Transform::IDENTITY,
            )],
        ));

        // 1st-Down Target Bullseye Pole on both West (primary) & East (auxiliary) sidelines
        commands.spawn((
            ChainFirstDownPole { side },
            Transform::from_xyz(side * chain_x, 0.0, 9.144).with_rotation(facing_inward),
            Visibility::default(),
            children![(
                WorldAssetRoot(chain_pole_scene.clone()),
                Transform::IDENTITY,
            )],
        ));
    }

    // West-sideline Rear Chain Pole (anchored 10 yards behind the 1st-down marker)
    commands.spawn((
        ChainRearPole,
        Transform::from_xyz(-chain_x, 0.0, 0.0),
        Visibility::default(),
        children![(
            WorldAssetRoot(chain_pole_scene),
            Transform::IDENTITY,
        )],
    ));

    // 10-yard silver chain connecting Rear & Front poles along the West sideline turf
    commands.spawn((
        ChainLinkBar,
        Mesh3d(meshes.add(Cuboid::new(0.035, 0.018, 1.0))),
        MeshMaterial3d(chain_mat),
        Transform::from_xyz(-chain_x, 0.015, 4.572),
        Visibility::default(),
    ));
}

#[allow(clippy::type_complexity)]
fn update_chain_gang_markers(
    match_state: Res<MatchState>,
    mut down_q: Query<
        (&ChainDownBox, &mut Transform, &mut Visibility),
        (Without<ChainFirstDownPole>, Without<ChainRearPole>, Without<ChainLinkBar>),
    >,
    mut fd_q: Query<
        (&ChainFirstDownPole, &mut Transform, &mut Visibility),
        (Without<ChainDownBox>, Without<ChainRearPole>, Without<ChainLinkBar>),
    >,
    mut rear_q: Query<
        (&mut Transform, &mut Visibility),
        (With<ChainRearPole>, Without<ChainDownBox>, Without<ChainFirstDownPole>, Without<ChainLinkBar>),
    >,
    mut chain_q: Query<
        (&mut Transform, &mut Visibility),
        (With<ChainLinkBar>, Without<ChainDownBox>, Without<ChainFirstDownPole>, Without<ChainRearPole>),
    >,
) {
    let rules = &match_state.rules;
    let show = matches!(rules.snap_kind, SnapKind::Scrimmage | SnapKind::TwoPointConversion);
    let show_fd = show && rules.first_down_line_yd < 100.0;

    let down_box_x = FIELD_HALF_WIDTH_M + 2.05;
    let chain_x = FIELD_HALF_WIDTH_M + 2.65;

    let los_z = offense_yard_to_z(rules.line_of_scrimmage_yd, rules.possession);
    let fd_yd = rules.first_down_line_yd.min(100.0);
    let rear_yd = (rules.first_down_line_yd - 10.0).max(0.0);
    let fd_z = offense_yard_to_z(fd_yd, rules.possession);
    let rear_z = offense_yard_to_z(rear_yd, rules.possession);

    for (box_m, mut tf, mut vis) in &mut down_q {
        *vis = if show { Visibility::Inherited } else { Visibility::Hidden };
        tf.translation = Vec3::new(box_m.side * down_box_x, 0.0, los_z);
    }
    for (fd_m, mut tf, mut vis) in &mut fd_q {
        *vis = if show_fd { Visibility::Inherited } else { Visibility::Hidden };
        tf.translation = Vec3::new(fd_m.side * chain_x, 0.0, fd_z);
    }
    if let Ok((mut tf, mut vis)) = rear_q.single_mut() {
        *vis = if show_fd { Visibility::Inherited } else { Visibility::Hidden };
        tf.translation = Vec3::new(-chain_x, 0.0, rear_z);
    }
    if let Ok((mut tf, mut vis)) = chain_q.single_mut() {
        *vis = if show_fd { Visibility::Inherited } else { Visibility::Hidden };
        let mid_z = (rear_z + fd_z) * 0.5;
        let len = (fd_z - rear_z).abs().max(0.2);
        tf.translation = Vec3::new(-chain_x, 0.015, mid_z);
        tf.scale = Vec3::new(1.0, 1.0, len);
    }
}

/// Computes each official's authentic NFL pre-snap alignment `(world_pos, look_target)`.
fn presnap_official_pose(role: OfficialRole, rules: &GameRulesState) -> (Vec3, Vec3) {
    let poss = rules.possession;
    let los_yd = rules.line_of_scrimmage_yd;
    let drive_z = drive_direction(poss);
    let right_x = offense_right_x(poss);
    let los_z = offense_yard_to_z(los_yd, poss);

    let clamp_z = |z: f32| z.clamp(-FIELD_HALF_LENGTH_M + 1.2, FIELD_HALF_LENGTH_M - 1.2);
    let yard_z = |yd: f32| clamp_z(offense_yard_to_z(yd, poss));

    match rules.snap_kind {
        SnapKind::FieldGoal | SnapKind::ExtraPointKick => {
            let target_endline_z = drive_z * FIELD_HALF_LENGTH_M;
            let spot_z = offense_yard_to_z(los_yd - 7.0, poss);
            match role {
                OfficialRole::Referee => (
                    Vec3::new(right_x * 4.5, 0.0, clamp_z(offense_yard_to_z(los_yd - 11.5, poss))),
                    Vec3::new(0.0, 0.0, spot_z),
                ),
                OfficialRole::Umpire => (
                    Vec3::new(-right_x * 6.0, 0.0, yard_z(los_yd + 4.0)),
                    Vec3::new(0.0, 0.0, los_z),
                ),
                OfficialRole::DownJudge => (
                    Vec3::new(-FIELD_HALF_WIDTH_M - 1.35, 0.0, los_z),
                    Vec3::new(0.0, 0.0, los_z),
                ),
                OfficialRole::LineJudge => (
                    Vec3::new(FIELD_HALF_WIDTH_M + 1.35, 0.0, los_z),
                    Vec3::new(0.0, 0.0, los_z),
                ),
                // Authentic NFL mechanics: Field Judge & Side Judge stand directly under the two uprights!
                OfficialRole::FieldJudge => (
                    Vec3::new(GOALPOST_WIDTH_M * 0.5 + 0.35, 0.0, target_endline_z + drive_z * 1.4),
                    Vec3::new(0.0, 0.0, spot_z),
                ),
                OfficialRole::SideJudge => (
                    Vec3::new(-(GOALPOST_WIDTH_M * 0.5 + 0.35), 0.0, target_endline_z + drive_z * 1.4),
                    Vec3::new(0.0, 0.0, spot_z),
                ),
                OfficialRole::BackJudge => (
                    Vec3::new(-right_x * 5.0, 0.0, clamp_z(offense_yard_to_z(los_yd - 9.0, poss))),
                    Vec3::new(0.0, 0.0, spot_z),
                ),
            }
        }
        SnapKind::Kickoff { .. } => match role {
            OfficialRole::Referee => (
                Vec3::new(0.0, 0.0, yard_z(92.0)),
                Vec3::new(0.0, 0.0, los_z),
            ),
            OfficialRole::Umpire => (
                Vec3::new(FIELD_HALF_WIDTH_M + 1.2, 0.0, los_z),
                Vec3::new(0.0, 0.0, los_z),
            ),
            OfficialRole::DownJudge => (
                Vec3::new(-FIELD_HALF_WIDTH_M - 1.2, 0.0, yard_z(60.0)),
                Vec3::new(0.0, 0.0, los_z),
            ),
            OfficialRole::LineJudge => (
                Vec3::new(FIELD_HALF_WIDTH_M + 1.2, 0.0, yard_z(60.0)),
                Vec3::new(0.0, 0.0, los_z),
            ),
            OfficialRole::FieldJudge => (
                Vec3::new(FIELD_HALF_WIDTH_M + 1.2, 0.0, yard_z(85.0)),
                Vec3::new(0.0, 0.0, los_z),
            ),
            OfficialRole::SideJudge => (
                Vec3::new(-FIELD_HALF_WIDTH_M - 1.2, 0.0, yard_z(85.0)),
                Vec3::new(0.0, 0.0, los_z),
            ),
            OfficialRole::BackJudge => (
                Vec3::new(-FIELD_HALF_WIDTH_M - 1.2, 0.0, los_z),
                Vec3::new(0.0, 0.0, los_z),
            ),
        },
        _ => match role {
            OfficialRole::Referee => (
                Vec3::new(right_x * 4.8, 0.0, yard_z(los_yd - 12.0)),
                Vec3::new(0.0, 0.0, los_z),
            ),
            OfficialRole::Umpire => (
                Vec3::new(-right_x * 2.2, 0.0, yard_z(los_yd + 5.5)),
                Vec3::new(0.0, 0.0, los_z),
            ),
            OfficialRole::DownJudge => (
                Vec3::new(-FIELD_HALF_WIDTH_M - 1.35, 0.0, los_z),
                Vec3::new(0.0, 0.0, los_z),
            ),
            OfficialRole::LineJudge => (
                Vec3::new(FIELD_HALF_WIDTH_M + 1.35, 0.0, los_z),
                Vec3::new(0.0, 0.0, los_z),
            ),
            OfficialRole::FieldJudge => (
                Vec3::new(FIELD_HALF_WIDTH_M - 0.5, 0.0, yard_z((los_yd + 20.0).min(100.0))),
                Vec3::new(0.0, 0.0, los_z),
            ),
            OfficialRole::SideJudge => (
                Vec3::new(-(FIELD_HALF_WIDTH_M - 0.5), 0.0, yard_z((los_yd + 20.0).min(100.0))),
                Vec3::new(0.0, 0.0, los_z),
            ),
            OfficialRole::BackJudge => (
                Vec3::new(right_x * 1.5, 0.0, yard_z((los_yd + 22.0).min(104.0))),
                Vec3::new(0.0, 0.0, los_z),
            ),
        },
    }
}

fn position_crew_presnap(
    match_state: Res<MatchState>,
    mut officials: Query<(&mut Official, &mut Transform)>,
) {
    for (mut off, mut tf) in &mut officials {
        let (pos, look_target) = presnap_official_pose(off.role, &match_state.rules);
        tf.translation = pos;
        let to_look = Vec3::new(look_target.x - pos.x, 0.0, look_target.z - pos.z).normalize_or_zero();
        if to_look.length_squared() > 0.01 {
            off.facing_yaw = horizontal_dir_to_yaw(to_look);
            tf.rotation = Quat::from_rotation_y(off.facing_yaw);
        }
        off.speed = 0.0;
        off.active_signal = None;
        off.signal_timer = 0.0;
    }
}

/// Triggers authentic referee arm signals on Penalty Flags, Touchdowns, Field Goals, and Incompletions!
fn handle_official_signals(
    match_state: Res<MatchState>,
    mut flag_reader: MessageReader<PenaltyFlagThrownMessage>,
    mut dead_reader: MessageReader<PlayDeadMessage>,
    mut officials: Query<(&mut Official, &Transform)>,
) {
    for flag in flag_reader.read() {
        let foul_pos = Vec3::from_array(flag.0.world_pos);
        // Nearest official whips their yellow flag toward the foul spot!
        let nearest = officials
            .iter_mut()
            .min_by(|(_, a), (_, b)| {
                a.translation
                    .distance_squared(foul_pos)
                    .total_cmp(&b.translation.distance_squared(foul_pos))
            });
        if let Some((mut off, tf)) = nearest {
            off.active_signal = Some(RefAnimKind::ThrowFlag);
            off.signal_timer = 1.05;
            let dir = Vec3::new(foul_pos.x - tf.translation.x, 0.0, foul_pos.z - tf.translation.z)
                .normalize_or_zero();
            if dir.length_squared() > 0.01 {
                off.facing_yaw = horizontal_dir_to_yaw(dir);
            }
        }
    }

    for msg in dead_reader.read() {
        match msg.outcome {
            PlayOutcome::Touchdown
            | PlayOutcome::DefensiveTouchdown
            | PlayOutcome::KickReturnTouchdown
            | PlayOutcome::TwoPointGood
            | PlayOutcome::Safety
            | PlayOutcome::ReturnSafety => {
                // Deep & Head officials signal TOUCHDOWN (both arms straight up!)
                for (mut off, _) in &mut officials {
                    if matches!(
                        off.role,
                        OfficialRole::FieldJudge
                            | OfficialRole::SideJudge
                            | OfficialRole::BackJudge
                            | OfficialRole::Referee
                    ) {
                        off.active_signal = Some(RefAnimKind::SignalTouchdown);
                        off.signal_timer = 2.5;
                    }
                }
            }
            PlayOutcome::FieldGoalGood | PlayOutcome::ExtraPointGood => {
                // Both goalpost officials (FJ & SJ) + Referee raise both arms GOOD!
                for (mut off, _) in &mut officials {
                    if matches!(
                        off.role,
                        OfficialRole::FieldJudge | OfficialRole::SideJudge | OfficialRole::Referee
                    ) {
                        off.active_signal = Some(RefAnimKind::SignalTouchdown);
                        off.signal_timer = 2.5;
                    }
                }
            }
            PlayOutcome::IncompletePass
            | PlayOutcome::FieldGoalMissed
            | PlayOutcome::ExtraPointMissed => {
                let is_kick = matches!(
                    match_state.rules.snap_kind,
                    SnapKind::FieldGoal | SnapKind::ExtraPointKick
                );
                for (mut off, _) in &mut officials {
                    let should_wave = if is_kick {
                        matches!(off.role, OfficialRole::FieldJudge | OfficialRole::SideJudge)
                    } else {
                        matches!(
                            off.role,
                            OfficialRole::FieldJudge
                                | OfficialRole::SideJudge
                                | OfficialRole::BackJudge
                                | OfficialRole::DownJudge
                                | OfficialRole::LineJudge
                        )
                    };
                    if should_wave {
                        off.active_signal = Some(RefAnimKind::SignalIncomplete);
                        off.signal_timer = 2.2;
                    }
                }
            }
            _ => {}
        }
    }
}

/// Real-time 7-man crew mechanics: sideline judges sprint with the ball, deep judges protect the
/// goal line, and on-field refs (`R`, `U`, `BJ`) sidestep oncoming players so they never interfere!
fn update_officiating_crew_ai(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    match_state: Res<MatchState>,
    ball_q: Query<&Transform, (With<Football>, Without<Official>, Without<FootballPlayer>)>,
    players_q: Query<&Transform, (With<FootballPlayer>, Without<Official>, Without<Football>)>,
    mut officials: Query<(&mut Official, &mut Transform)>,
) {
    let dt = time.delta_secs();
    let cur_phase = *phase.get();
    let ball_pos = ball_q.single().map_or(Vec3::ZERO, |tf| tf.translation);
    let poss = match_state.rules.possession;
    let drive_z = drive_direction(poss);
    let los_z = offense_yard_to_z(match_state.rules.line_of_scrimmage_yd, poss);

    let player_positions: Vec<Vec3> = players_q.iter().map(|tf| tf.translation).collect();

    for (mut off, mut tf) in &mut officials {
        if off.signal_timer > 0.0 {
            off.signal_timer = (off.signal_timer - dt).max(0.0);
            if off.signal_timer <= 0.0 {
                off.active_signal = None;
            }
        }

        // During MatchSetup, PlayCall (huddle), or PreSnap, smoothly settle onto pre-snap marks
        if matches!(
            cur_phase,
            PlayPhase::MatchSetup | PlayPhase::SeasonHub | PlayPhase::PlayCall | PlayPhase::PreSnap
        ) {
            let (target, look_t) = presnap_official_pose(off.role, &match_state.rules);
            let to_t = Vec3::new(target.x - tf.translation.x, 0.0, target.z - tf.translation.z);
            let d = to_t.length();
            if d > 0.15 {
                let spd = (d * 3.0).clamp(1.5, 5.2);
                let step = to_t / d * (spd * dt).min(d);
                tf.translation += step;
                off.speed = spd;
                let yaw_t = horizontal_dir_to_yaw(to_t / d);
                off.facing_yaw += angle_diff(off.facing_yaw, yaw_t) * (dt * 9.0).min(1.0);
            } else {
                off.speed = 0.0;
                let to_look = Vec3::new(look_t.x - tf.translation.x, 0.0, look_t.z - tf.translation.z)
                    .normalize_or_zero();
                if to_look.length_squared() > 0.01 {
                    let yaw_t = horizontal_dir_to_yaw(to_look);
                    off.facing_yaw += angle_diff(off.facing_yaw, yaw_t) * (dt * 8.0).min(1.0);
                }
            }
            tf.rotation = Quat::from_rotation_y(off.facing_yaw);
            continue;
        }

        // LivePlay / PlayDead mechanics
        let clamp_z = |z: f32| z.clamp(-FIELD_HALF_LENGTH_M + 1.2, FIELD_HALF_LENGTH_M - 1.2);
        let target_pos = if matches!(
            match_state.rules.snap_kind,
            SnapKind::FieldGoal | SnapKind::ExtraPointKick
        ) {
            // Goalpost refs stay planted under uprights watching the kick!
            presnap_official_pose(off.role, &match_state.rules).0
        } else {
            match off.role {
                OfficialRole::DownJudge => Vec3::new(
                    -FIELD_HALF_WIDTH_M - 1.35,
                    0.0,
                    clamp_z(if cur_phase == PlayPhase::PlayDead {
                        ball_pos.z
                    } else {
                        ball_pos.z.clamp(los_z.min(ball_pos.z), los_z.max(ball_pos.z))
                    }),
                ),
                OfficialRole::LineJudge => Vec3::new(
                    FIELD_HALF_WIDTH_M + 1.35,
                    0.0,
                    clamp_z(ball_pos.z),
                ),
                OfficialRole::FieldJudge => {
                    let ahead_z = clamp_z(ball_pos.z + drive_z * 14.0);
                    Vec3::new(FIELD_HALF_WIDTH_M - 0.3, 0.0, ahead_z)
                }
                OfficialRole::SideJudge => {
                    let ahead_z = clamp_z(ball_pos.z + drive_z * 14.0);
                    Vec3::new(-(FIELD_HALF_WIDTH_M - 0.3), 0.0, ahead_z)
                }
                OfficialRole::BackJudge => {
                    let deep_z = clamp_z(ball_pos.z + drive_z * 18.0);
                    let target_x = (ball_pos.x * 0.35).clamp(-12.0, 12.0);
                    Vec3::new(target_x, 0.0, deep_z)
                }
                OfficialRole::Referee => {
                    // Trails safely behind the ball & offense
                    let trail_z = clamp_z(ball_pos.z - drive_z * 10.5);
                    let target_x = (ball_pos.x * 0.45 + offense_right_x(poss) * 4.5).clamp(-18.0, 18.0);
                    Vec3::new(target_x, 0.0, trail_z)
                }
                OfficialRole::Umpire => {
                    // Stays near middle of field while keeping clear of ball carrier
                    let mid_z = clamp_z(los_z * 0.35 + ball_pos.z * 0.65 + drive_z * 2.5);
                    let target_x = (ball_pos.x * 0.30 - offense_right_x(poss) * 3.5).clamp(-15.0, 15.0);
                    Vec3::new(target_x, 0.0, mid_z)
                }
            }
        };

        // Graceful player-avoidance sidestep for on-field officials
        let mut steer = Vec3::new(target_pos.x - tf.translation.x, 0.0, target_pos.z - tf.translation.z);
        if matches!(
            off.role,
            OfficialRole::Referee | OfficialRole::Umpire | OfficialRole::BackJudge
        ) {
            for &pp in &player_positions {
                let away = Vec3::new(tf.translation.x - pp.x, 0.0, tf.translation.z - pp.z);
                let dist = away.length();
                if dist < 3.4 && dist > 0.05 {
                    steer += (away / dist) * ((3.4 - dist) * 2.8);
                }
            }
        }

        // Hold planted while actively giving a TD / Incomplete / Flag signal
        if off.active_signal.is_some() {
            off.speed = 0.0;
            let to_ball = Vec3::new(ball_pos.x - tf.translation.x, 0.0, ball_pos.z - tf.translation.z)
                .normalize_or_zero();
            if to_ball.length_squared() > 0.01 && off.active_signal != Some(RefAnimKind::ThrowFlag) {
                let yaw_t = horizontal_dir_to_yaw(to_ball);
                off.facing_yaw += angle_diff(off.facing_yaw, yaw_t) * (dt * 10.0).min(1.0);
            }
            tf.rotation = Quat::from_rotation_y(off.facing_yaw);
            continue;
        }

        let dist = steer.length();
        if dist > 0.35 {
            let max_spd = if matches!(
                off.role,
                OfficialRole::DownJudge
                    | OfficialRole::LineJudge
                    | OfficialRole::FieldJudge
                    | OfficialRole::SideJudge
                    | OfficialRole::BackJudge
            ) {
                7.6
            } else {
                6.0
            };
            let spd = (dist * 1.75).clamp(1.8, max_spd);
            let dir = steer / dist;
            tf.translation += dir * (spd * dt).min(dist);
            tf.translation.y = 0.0;
            off.speed = spd;

            // Keep eyes turned toward the football when jogging slowly, face movement when sprinting!
            let look_dir = if spd > 5.0 {
                dir
            } else {
                Vec3::new(ball_pos.x - tf.translation.x, 0.0, ball_pos.z - tf.translation.z)
                    .normalize_or_zero()
            };
            if look_dir.length_squared() > 0.01 {
                let yaw_t = horizontal_dir_to_yaw(look_dir);
                off.facing_yaw += angle_diff(off.facing_yaw, yaw_t) * (dt * 9.0).min(1.0);
            }
        } else {
            off.speed = 0.0;
            let to_ball = Vec3::new(ball_pos.x - tf.translation.x, 0.0, ball_pos.z - tf.translation.z)
                .normalize_or_zero();
            if to_ball.length_squared() > 0.01 {
                let yaw_t = horizontal_dir_to_yaw(to_ball);
                off.facing_yaw += angle_diff(off.facing_yaw, yaw_t) * (dt * 9.0).min(1.0);
            }
        }
        tf.rotation = Quat::from_rotation_y(off.facing_yaw);
    }
}

fn drive_referee_animations(
    visuals: Res<RefereeVisualAssets>,
    officials: Query<&Official>,
    mut bindings: Query<(&mut RefereeAnimBinding, &mut AnimationPlayer, &mut AnimationTransitions)>,
) {
    if visuals.anim_nodes.is_empty() {
        return;
    }

    for (mut binding, mut ap, mut transitions) in &mut bindings {
        let Ok(off) = officials.get(binding.owner) else {
            continue;
        };

        let desired = if let Some(sig) = off.active_signal {
            sig
        } else if off.speed > 4.8 {
            RefAnimKind::Sprint
        } else if off.speed > 0.6 {
            RefAnimKind::Jog
        } else {
            RefAnimKind::Idle
        };

        if binding.current != Some(desired) {
            if let Some(&node_idx) = visuals.anim_nodes.get(&desired) {
                let blend_ms = if off.active_signal.is_some() { 70 } else { 140 };
                let active = transitions.play(&mut ap, node_idx, Duration::from_millis(blend_ms));
                if !matches!(
                    desired,
                    RefAnimKind::SignalTouchdown
                        | RefAnimKind::SignalIncomplete
                        | RefAnimKind::ThrowFlag
                ) {
                    active.repeat();
                }
                binding.current = Some(desired);
            }
        }

        if let Some(cur) = binding.current {
            if let Some(&node_idx) = visuals.anim_nodes.get(&cur) {
                if let Some(active) = ap.animation_mut(node_idx) {
                    let spd = match cur {
                        RefAnimKind::Jog => (off.speed / 3.8).clamp(0.7, 1.4),
                        RefAnimKind::Sprint => (off.speed / 6.5).clamp(0.85, 1.35),
                        _ => 1.0,
                    };
                    active.set_speed(spd);
                }
            }
        }
    }
}
