use avian3d::prelude::*;
use bevy::prelude::*;
use gridiron_core::*;
use rand::Rng;

use crate::ball::GameLayer;
use crate::field::MatchState;
use crate::gamepad::GamepadFrameState;
use crate::player::PlayPhase;

pub struct OfficiatingPlugin;

impl Plugin for OfficiatingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<OfficiatingState>()
            .add_message::<OfficiatingEventMessage>()
            .add_message::<PenaltyFlagThrownMessage>()
            .add_systems(OnEnter(PlayPhase::PlayCall), cleanup_penalty_flags_on_presnap)
            .add_systems(OnEnter(PlayPhase::PreSnap), cleanup_penalty_flags_on_presnap)
            .add_systems(
                Update,
                (
                    process_officiating_events,
                    spawn_3d_penalty_flags,
                    handle_pending_penalty_decision,
                )
                    .chain(),
            );
    }
}

#[derive(Message, Debug, Clone)]
pub struct OfficiatingEventMessage(pub PlayEvent);

#[derive(Message, Debug, Clone)]
pub struct PenaltyFlagThrownMessage(pub PenaltyFlag);

#[derive(Component)]
pub struct PenaltyFlagVisual;

#[derive(Debug, Clone)]
pub struct PendingPenaltyDecision {
    pub raw_outcome: PlayOutcome,
    pub primary_flag: PenaltyFlag,
    #[allow(dead_code)]
    pub offended_team: TeamSide,
    pub recommended_accept: bool,
    pub timeout_secs: f32,
}

#[derive(Resource, Default)]
pub struct OfficiatingState {
    pub ledger: PlayLedger,
    pub pending_decision: Option<PendingPenaltyDecision>,
}

impl OfficiatingState {
    pub fn reset_for_snap(&mut self, rules: &GameRulesState) {
        self.ledger.reset_for_snap(rules);
        self.pending_decision = None;
    }
}

fn cleanup_penalty_flags_on_presnap(
    mut commands: Commands,
    flags: Query<Entity, With<PenaltyFlagVisual>>,
) {
    for e in &flags {
        commands.entity(e).despawn();
    }
}

fn process_officiating_events(
    match_state: Res<MatchState>,
    mut officiating: ResMut<OfficiatingState>,
    mut reader: MessageReader<OfficiatingEventMessage>,
    mut flag_writer: MessageWriter<PenaltyFlagThrownMessage>,
) {
    let cfg = &match_state.rules.config.rulebook;
    for ev in reader.read() {
        let thrown = officiating.ledger.observe(cfg, ev.0.clone());
        for flag in thrown {
            flag_writer.write(PenaltyFlagThrownMessage(flag));
        }
    }
}

/// Physically tosses a bright yellow weighted penalty flag from the nearest Official's hand
/// on a realistic parabolic arc toward the foul spot!
fn spawn_3d_penalty_flags(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut reader: MessageReader<PenaltyFlagThrownMessage>,
    officials: Query<&Transform, With<crate::officials::Official>>,
) {
    let mut flag_mat: Option<Handle<StandardMaterial>> = None;
    let mut core_mesh: Option<Handle<Mesh>> = None;
    let mut tail_mesh: Option<Handle<Mesh>> = None;

    for msg in reader.read() {
        let mat = flag_mat
            .get_or_insert_with(|| {
                materials.add(StandardMaterial {
                    base_color: Color::srgb(1.0, 0.86, 0.04),
                    emissive: LinearRgba::new(0.45, 0.35, 0.0, 1.0),
                    perceptual_roughness: 0.55,
                    ..default()
                })
            })
            .clone();
        let c_mesh = core_mesh
            .get_or_insert_with(|| meshes.add(Sphere::new(0.09)))
            .clone();
        let t_mesh = tail_mesh
            .get_or_insert_with(|| meshes.add(Cuboid::new(0.16, 0.36, 0.04)))
            .clone();

        let foul_pos = Vec3::from_array(msg.0.world_pos);
        let mut rng = rand::rng();

        // Launch directly from the nearest Official's raised hand toward the foul spot!
        let (spawn_pos, toss_vel) = if let Some(ref_tf) = officials.iter().min_by(|a, b| {
            a.translation
                .distance_squared(foul_pos)
                .total_cmp(&b.translation.distance_squared(foul_pos))
        }) {
            let start = ref_tf.translation + Vec3::Y * 1.65;
            let to_foul = Vec3::new(foul_pos.x - start.x, 0.0, foul_pos.z - start.z);
            let dist = to_foul.length().min(18.0);
            let flight_t = (0.75 + dist * 0.04).clamp(0.75, 1.45);
            let horiz_vel = if dist > 0.2 {
                to_foul.normalize() * (dist / flight_t)
            } else {
                Vec3::new(rng.random_range(-1.5..1.5), 0.0, rng.random_range(-1.5..1.5))
            };
            let vy = (0.5 * 9.81 * flight_t - start.y / flight_t).clamp(4.8, 7.6);
            (start, Vec3::new(horiz_vel.x, vy, horiz_vel.z))
        } else {
            (
                Vec3::new(foul_pos.x, foul_pos.y.max(1.2) + 0.8, foul_pos.z),
                Vec3::new(
                    rng.random_range(-2.2..2.2),
                    rng.random_range(4.8..6.4),
                    rng.random_range(-2.2..2.2),
                ),
            )
        };

        commands.spawn((
            PenaltyFlagVisual,
            RigidBody::Dynamic,
            Collider::sphere(0.10),
            CollisionLayers::new(GameLayer::Prop, [GameLayer::World]),
            Mass(0.30),
            LinearVelocity(toss_vel),
            AngularVelocity(Vec3::new(8.0, 12.0, 6.0)),
            Friction::new(0.95),
            Restitution::new(0.12),
            LinearDamping(0.8),
            Transform::from_translation(spawn_pos),
            Visibility::default(),
            children![
                (
                    Mesh3d(c_mesh),
                    MeshMaterial3d(mat.clone()),
                    Transform::IDENTITY,
                ),
                (
                    Mesh3d(t_mesh),
                    MeshMaterial3d(mat),
                    Transform::from_xyz(0.0, 0.20, 0.0),
                ),
            ],
        ));
    }
}

/// Lets the user choose `[1] ACCEPT` or `[2] DECLINE` when the opponent is flagged on a live play,
/// with a 6-second auto-resolve to the recommended choice so Coach Watch / AFK never stalls.
fn handle_pending_penalty_decision(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    gp: Res<GamepadFrameState>,
    phase: Res<State<PlayPhase>>,
    mut match_state: ResMut<MatchState>,
    mut officiating: ResMut<OfficiatingState>,
) {
    if *phase.get() != PlayPhase::PlayDead {
        return;
    }

    let Some(ref mut pending) = officiating.pending_decision else {
        return;
    };

    pending.timeout_secs -= time.delta_secs();
    let choice = if keys.just_pressed(KeyCode::Digit1) || gp.south_just_pressed {
        Some(true)
    } else if keys.just_pressed(KeyCode::Digit2) || gp.east_just_pressed {
        Some(false)
    } else if pending.timeout_secs <= 0.0 {
        Some(pending.recommended_accept)
    } else {
        None
    };

    if let Some(accept) = choice {
        let pending = officiating.pending_decision.take().unwrap();
        let penalty_against = pending.primary_flag.against;
        let penalty_yards = pending.primary_flag.kind.yards();
        let flags = vec![pending.primary_flag];
        let res = apply_penalty_decision(
            &mut match_state.rules,
            pending.raw_outcome,
            &flags,
            accept,
        );
        if accept {
            match_state
                .stats
                .record_penalty(penalty_against, penalty_yards);
        } else if let Some(scorer) = res.scoring_team {
            let quarter = match_state.rules.clock.quarter;
            match_state
                .stats
                .record_points(scorer, quarter, res.scored_points);
        }
        let q_ev = match_state.rules.check_quarter_expiration_after_play();
        let raw_hl = match q_ev {
            ClockEvent::HalftimeReached => format!("{} — HALFTIME!", res.headline),
            ClockEvent::OvertimeStarted(p) => {
                if p <= 1 {
                    format!("{} — OVERTIME!", res.headline)
                } else {
                    format!("{} — {p}OT!", res.headline)
                }
            }
            ClockEvent::GameEnded => format!("{} — FINAL!", res.headline),
            ClockEvent::QuarterEnded(q) => format!("{} — END OF Q{q}!", res.headline),
            _ => res.headline,
        };
        match_state.last_headline = match_state.format_headline(raw_hl);
        match_state.play_dead_timer = 2.4;
    }
}
