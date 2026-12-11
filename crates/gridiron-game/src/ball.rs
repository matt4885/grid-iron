use avian3d::prelude::*;
use bevy::prelude::*;
use gridiron_core::*;
use rand::Rng;

use crate::field::{MatchState, TurfGround};
use crate::kicking::{KickBallMessage, KickKind, WindState};
use crate::officiating::OfficiatingEventMessage;
use crate::play::PlayClock;
use crate::player::{
    is_qb_pocket_mode, ControlState, FootballPlayer, PlayPhase, PlayerControlIntent,
};

pub struct BallPlugin;

impl Plugin for BallPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<BallState>()
            .init_resource::<ThrowChargeState>()
            .add_message::<ThrowBallMessage>()
            .add_message::<HandoffMessage>()
            .add_message::<PlayDeadMessage>()
            .add_systems(Startup, spawn_football)
            .add_systems(
                FixedUpdate,
                (
                    handle_throw_handoff_and_kick_messages,
                    update_ball_physics_and_state,
                    check_catches_kicks_and_fumbles,
                    check_scoring_and_bounds,
                )
                    .chain(),
            )
            .add_systems(Update, draw_throw_arc_preview);
    }
}

#[derive(Component)]
pub struct Football;

#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub enum BallState {
    #[default]
    OnTeePreSnap,
    Snapped {
        target_qb: Entity,
        elapsed: f32,
    },
    Held(Entity),
    /// Keeps ball tucked naturally in the tackled/scoring player's arm after whistle!
    HeldAfterWhistle(Entity),
    InFlight {
        thrower: Entity,
        thrower_team: TeamSide,
        /// Team whose pass/deflection provided the impetus for end-zone safety/touchback rules (NFL Rule 3-17-1).
        impetus_team: TeamSide,
        flight_time: f32,
        tipped: bool,
        is_backward_lateral: bool,
    },
    KickInFlight {
        kicking_team: TeamSide,
        kind: KickKind,
        flight_time: f32,
        bounced: bool,
    },
    LooseFumble {
        last_team: TeamSide,
        /// Team responsible for the impetus sending the loose ball across a goal line (NFL Rule 3-17-1 / 8-7-3).
        impetus_team: TeamSide,
        loose_time: f32,
        needs_launch: bool,
    },
    /// Free-rolling dead ball (incompletion, missed kick, etc.) — obeys real gravity & bounces!
    Dead,
}

#[derive(Resource, Default)]
pub struct ThrowChargeState {
    pub charging: bool,
    pub charge: f32,
    pub aim_dir: Vec3,
    pub launch_origin: Vec3,
}

#[derive(Message, Debug, Clone)]
pub struct ThrowBallMessage {
    pub thrower: Entity,
    pub velocity: Vec3,
}

#[derive(Message, Debug, Clone)]
pub struct HandoffMessage {
    pub from: Entity,
    pub to: Entity,
}

#[derive(Message, Debug, Clone)]
pub struct PlayDeadMessage {
    pub outcome: PlayOutcome,
}

const BALL_DRAG_COEFF: f32 = 0.014;
const BALL_GRAVITY: f32 = 9.81;

fn spawn_football(mut commands: Commands, asset_server: Res<AssetServer>) {
    let football_scene =
        asset_server.load(GltfAssetLabel::Scene(0).from_asset("models/football.glb"));

    commands.spawn((
        Football,
        RigidBody::Kinematic,
        Collider::sphere(0.12),
        Sensor,
        Mass(0.42),
        SweptCcd::default(),
        Restitution::new(0.46),
        Friction::new(0.55),
        CollidingEntities::default(),
        CollisionEventsEnabled,
        Transform::from_xyz(0.0, 0.14, 0.0),
        Visibility::default(),
        children![(
            WorldAssetRoot(football_scene),
            Transform::IDENTITY,
        )],
    ));
}

/// How the ball carrier is currently holding the football on their animated skeleton.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BallCarryMode {
    /// Raised cocked throwing hand (`ThrowWindup`).
    ThrowWindup,
    /// Tom Brady high-and-tight two-handed chest/numbers pocket carriage.
    QbPocketTwoHand,
    /// Single-arm forearm cradle while running/scrambling (`BallCarry`).
    RunningCarry,
    /// Relaxed standing hold.
    StandingIdle,
}

/// Computes the football's world position & orientation directly from the carrier's animated
/// `Hand.R`, `Hand.L`, and `LowerArm.R` glTF bones so the ball sits cleanly:
/// - cupped between BOTH gloved palms at chest/numbers height in QB pocket mode,
/// - nestled inside the raised throwing hand during `ThrowWindup`,
/// - or cradled snugly along the right forearm when running/scrambling!
pub fn carrier_hand_position(
    tf: &Transform,
    player: &FootballPlayer,
    bone_globals: &Query<&GlobalTransform, (Without<Football>, Without<FootballPlayer>)>,
    mode: BallCarryMode,
) -> (Vec3, Quat) {
    if let (Some(hand_r_e), Some(elbow_r_e)) = (player.right_hand_bone, player.right_elbow_bone) {
        if let (Ok(hand_r_gtf), Ok(elbow_r_gtf)) =
            (bone_globals.get(hand_r_e), bone_globals.get(elbow_r_e))
        {
            let hand_r_pos = hand_r_gtf.translation();
            let elbow_r_pos = elbow_r_gtf.translation();
            let forearm_dir = (hand_r_pos - elbow_r_pos).normalize_or_zero();
            let palm_r = hand_r_pos + (hand_r_gtf.rotation() * Vec3::Y) * 0.052;
            let inward = -(tf.rotation * Vec3::X);
            let player_fwd = tf.rotation * Vec3::NEG_Z;

            match mode {
                BallCarryMode::ThrowWindup => {
                    // Held cleanly inside the raised throwing palm beside the helmet ear, nose up-downfield!
                    let pos = palm_r + forearm_dir * 0.03 + inward * 0.015;
                    let rot = tf.rotation * Quat::from_rotation_x(0.24);
                    return (pos, rot);
                }
                BallCarryMode::QbPocketTwoHand => {
                    // Tom Brady two-hand high-and-tight chest/numbers carriage between Hand.R and Hand.L!
                    if let Some(hand_l_e) = player.left_hand_bone {
                        if let Ok(hand_l_gtf) = bone_globals.get(hand_l_e) {
                            let palm_l =
                                hand_l_gtf.translation() + (hand_l_gtf.rotation() * Vec3::Y) * 0.052;
                            let pos = palm_r.lerp(palm_l, 0.48);
                            let across = (palm_l - palm_r).normalize_or_zero();
                            let nose_dir = (across + player_fwd * 0.35 + Vec3::Y * 0.25)
                                .normalize_or_zero();
                            let rot = if nose_dir.length_squared() > 0.01 {
                                Transform::IDENTITY.looking_to(nose_dir, Vec3::Y).rotation
                            } else {
                                tf.rotation * Quat::from_euler(EulerRot::YXZ, 0.45, 0.28, 0.0)
                            };
                            return (pos, rot);
                        }
                    }
                    // Fallback if Hand.L not yet resolved
                    let pos = palm_r + inward * 0.09 + Vec3::Y * 0.02;
                    let rot = tf.rotation * Quat::from_euler(EulerRot::YXZ, 0.55, 0.28, 0.0);
                    return (pos, rot);
                }
                BallCarryMode::RunningCarry if forearm_dir.length_squared() > 0.1 => {
                    // Cradled along the right forearm with the front tip tucked into the gloved palm!
                    let pos = hand_r_pos - forearm_dir * 0.06 + inward * 0.055;
                    let rot = Transform::IDENTITY.looking_to(forearm_dir, Vec3::Y).rotation;
                    return (pos, rot);
                }
                _ => {
                    // Standing/idle: held naturally in front of right hip/palm
                    let pos = hand_r_pos + forearm_dir * 0.05 + inward * 0.04;
                    let rot = tf.rotation * Quat::from_euler(EulerRot::YXZ, 0.25, 0.2, 0.15);
                    return (pos, rot);
                }
            }
        }
    }

    // Fallback before glTF skeleton spawns
    let local_offset = match mode {
        BallCarryMode::ThrowWindup => Vec3::new(0.28, 0.56, 0.10),
        BallCarryMode::QbPocketTwoHand => Vec3::new(0.11, 0.26, -0.32),
        _ => Vec3::new(0.21, 0.18, -0.22),
    };
    let world_pos = tf.translation + tf.rotation * local_offset;
    (world_pos, tf.rotation)
}

/// Compute throw launch velocity from charge (`0..1`), aim direction, and player attributes.
pub fn compute_throw_velocity(
    aim_dir: Vec3,
    charge: f32,
    attrs: &PlayerAttributes,
    carrier_vel: Vec3,
) -> Vec3 {
    let min_speed = 13.5;
    let max_speed = 29.0 * (0.80 + 0.25 * (attrs.throw_power / 100.0));
    let speed = min_speed + (max_speed - min_speed) * charge.clamp(0.0, 1.0);

    let move_speed = Vec2::new(carrier_vel.x, carrier_vel.z).length();
    let max_spread_rad =
        ((100.0 - attrs.throw_accuracy) * 0.0012 + move_speed * 0.003).clamp(0.005, 0.08);
    let mut rng = rand::rng();
    let yaw_err = rng.random_range(-max_spread_rad..max_spread_rad);
    let pitch_err = rng.random_range(-max_spread_rad * 0.6..max_spread_rad * 0.6);
    let jitter = Quat::from_euler(EulerRot::YXZ, yaw_err, pitch_err, 0.0);

    let dir = (jitter * aim_dir.normalize_or_zero()).normalize_or_zero();
    dir * speed + Vec3::new(carrier_vel.x, 0.0, carrier_vel.z) * 0.18
}

fn handle_throw_handoff_and_kick_messages(
    mut commands: Commands,
    phase: Res<State<PlayPhase>>,
    match_state: Res<MatchState>,
    play_clock: Res<PlayClock>,
    mut ball_state: ResMut<BallState>,
    mut throw_reader: MessageReader<ThrowBallMessage>,
    mut handoff_reader: MessageReader<HandoffMessage>,
    mut kick_reader: MessageReader<KickBallMessage>,
    mut off_writer: MessageWriter<OfficiatingEventMessage>,
    mut ball_query: Query<
        (Entity, &mut Transform, &mut LinearVelocity, &mut AngularVelocity),
        With<Football>,
    >,
    mut players: Query<(&mut FootballPlayer, &Transform), Without<Football>>,
    bone_globals: Query<&GlobalTransform, (Without<Football>, Without<FootballPlayer>)>,
) {
    let Ok((ball_e, mut ball_tf, mut lin_vel, mut ang_vel)) = ball_query.single_mut() else {
        return;
    };

    // Kick messages can arrive on the exact frame PreSnap -> LivePlay transitions
    for msg in kick_reader.read() {
        // Trigger Kick animation on the kicking team's kicker/punter!
        for (mut p, _) in &mut players {
            if p.team == match_state.rules.possession
                && matches!(p.assignment, PlayAssignment::Kicker { .. })
            {
                p.kick_anim_timer = 0.72;
            }
        }
        ball_tf.translation = msg.launch_pos;
        if msg.velocity.length_squared() > 0.1 {
            ball_tf.look_to(msg.velocity.normalize(), Vec3::Y);
        }
        // All kicks start as Sensor briefly so the football never clips the Holder's or Kicker's
        // capsule on launch. FG/PAT kicks switch to solid dynamic after 0.30s so they can still
        // physically clang ("DOINK!") off the uprights or crossbar!
        commands
            .entity(ball_e)
            .insert((RigidBody::Dynamic, Sensor));
        lin_vel.0 = msg.velocity;
        ang_vel.0 = Vec3::new(14.0, 0.0, 0.0); // End-over-end kick tumble!
        *ball_state = BallState::KickInFlight {
            kicking_team: match_state.rules.possession,
            kind: msg.kind,
            flight_time: 0.0,
            bounced: false,
        };
    }

    if *phase.get() != PlayPhase::LivePlay {
        throw_reader.clear();
        handoff_reader.clear();
        return;
    }

    for msg in handoff_reader.read() {
        if *ball_state == BallState::Held(msg.from) {
            if let Ok((mut from_p, _)) = players.get_mut(msg.from) {
                from_p.has_thrown_or_handed_off = true;
            }
            if let Ok((to_p, to_tf)) = players.get(msg.to) {
                let (pos, rot) = carrier_hand_position(
                    to_tf,
                    to_p,
                    &bone_globals,
                    BallCarryMode::RunningCarry,
                );
                ball_tf.translation = pos;
                ball_tf.rotation = rot;
                *ball_state = BallState::Held(msg.to);
            }
        }
    }

    for msg in throw_reader.read() {
        if *ball_state != BallState::Held(msg.thrower) {
            continue;
        }
        // Measure deepest ineligible offensive lineman past LOS at the moment of release
        let possession = match_state.rules.possession;
        let los_yd = match_state.rules.line_of_scrimmage_yd;
        let ol_max_yard_past_los = players
            .iter()
            .filter(|(p, _)| p.team == possession && p.position.is_offensive_line())
            .map(|(_, tf)| z_to_offense_yard(tf.translation.z, possession) - los_yd)
            .fold(0.0_f32, f32::max);

        let Ok((mut thrower_p, thrower_tf)) = players.get_mut(msg.thrower) else {
            continue;
        };
        let thrower_team = thrower_p.team;
        let from_offense_yard = z_to_offense_yard(thrower_tf.translation.z, possession);
        let is_forward = msg.velocity.z * drive_direction(thrower_team) > 0.25;

        thrower_p.has_thrown_or_handed_off = true;
        thrower_p.throw_release_timer = 0.60;
        thrower_p.ai_throw_windup_timer = 0.0;
        thrower_p.ai_pending_throw_vel = None;
        let launch_dir = msg.velocity.normalize_or_zero();
        let launch_pos = thrower_p
            .right_hand_bone
            .and_then(|he| bone_globals.get(he).ok())
            .map(|hgtf| hgtf.translation() + launch_dir * 0.18 + Vec3::Y * 0.05)
            .unwrap_or_else(|| thrower_tf.translation + Vec3::Y * 0.62 + launch_dir * 0.42);

        ball_tf.translation = launch_pos;
        if msg.velocity.length_squared() > 0.1 {
            ball_tf.look_to(msg.velocity.normalize(), Vec3::Y);
        }
        commands
            .entity(ball_e)
            .insert((RigidBody::Dynamic, Sensor));
        lin_vel.0 = msg.velocity;
        ang_vel.0 = Vec3::ZERO;

        off_writer.write(OfficiatingEventMessage(PlayEvent::PassThrown {
            thrower_team,
            from_offense_yard,
            is_forward,
            play_time: play_clock.live_elapsed,
            world_pos: launch_pos.to_array(),
            ol_max_yard_past_los,
        }));

        *ball_state = BallState::InFlight {
            thrower: msg.thrower,
            thrower_team,
            impetus_team: thrower_team,
            flight_time: 0.0,
            tipped: false,
            is_backward_lateral: !is_forward,
        };
    }
}

fn update_ball_physics_and_state(
    mut commands: Commands,
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    match_state: Res<MatchState>,
    wind: Res<WindState>,
    throw_charge: Res<ThrowChargeState>,
    mut ball_state: ResMut<BallState>,
    mut play_dead_writer: MessageWriter<PlayDeadMessage>,
    mut off_writer: MessageWriter<OfficiatingEventMessage>,
    mut ball_query: Query<
        (
            Entity,
            &RigidBody,
            &mut Transform,
            &CollidingEntities,
            Forces,
        ),
        With<Football>,
    >,
    players: Query<
        (&FootballPlayer, &PlayerControlIntent, &Transform, &LinearVelocity),
        Without<Football>,
    >,
    bone_globals: Query<&GlobalTransform, (Without<Football>, Without<FootballPlayer>)>,
    turf: Query<Entity, With<TurfGround>>,
) {
    let dt = time.delta_secs();
    let Ok((ball_e, rb, mut ball_tf, colliding, mut forces)) = ball_query.single_mut() else {
        return;
    };

    let turf_entity = turf.single().ok();
    let hit_turf = turf_entity.is_some_and(|te| colliding.contains(&te))
        || ball_tf.translation.y <= 0.16;

    match ball_state.clone() {
        BallState::OnTeePreSnap => {
            if *rb != RigidBody::Kinematic {
                commands.entity(ball_e).insert((RigidBody::Kinematic, Sensor));
            }
            *forces.linear_velocity_mut() = Vec3::ZERO;
            let spot_back = match match_state.rules.snap_kind {
                SnapKind::FieldGoal | SnapKind::ExtraPointKick => 7.0,
                _ => 0.0,
            };
            let los_z = offense_yard_to_z(
                match_state.rules.line_of_scrimmage_yd - spot_back,
                match_state.rules.possession,
            );
            ball_tf.translation = Vec3::new(0.0, 0.16, los_z);
            ball_tf.rotation = if matches!(match_state.rules.snap_kind, SnapKind::Kickoff { .. } | SnapKind::FieldGoal | SnapKind::ExtraPointKick) {
                Quat::from_rotation_x(std::f32::consts::FRAC_PI_2 * 0.85) // Standing upright on tee/hold!
            } else {
                Quat::IDENTITY
            };
        }
        BallState::Snapped { target_qb, elapsed } => {
            if *rb != RigidBody::Kinematic {
                commands.entity(ball_e).insert((RigidBody::Kinematic, Sensor));
            }
            let next_t = elapsed + dt;
            let snap_duration = 0.24;
            if let Ok((qb_p, _, qb_tf, _)) = players.get(target_qb) {
                let start = Vec3::new(
                    0.0,
                    0.25,
                    offense_yard_to_z(
                        match_state.rules.line_of_scrimmage_yd,
                        match_state.rules.possession,
                    ),
                );
                let (end, _) = carrier_hand_position(
                    qb_tf,
                    qb_p,
                    &bone_globals,
                    BallCarryMode::QbPocketTwoHand,
                );
                let u = (next_t / snap_duration).clamp(0.0, 1.0);
                let arc_y = (u * std::f32::consts::PI).sin() * 0.45;
                ball_tf.translation = start.lerp(end, u) + Vec3::Y * arc_y;
                ball_tf.rotate_local_z(dt * 18.0);
                if u >= 1.0 {
                    *ball_state = BallState::Held(target_qb);
                } else {
                    *ball_state = BallState::Snapped {
                        target_qb,
                        elapsed: next_t,
                    };
                }
            }
        }
        BallState::Held(carrier_e) | BallState::HeldAfterWhistle(carrier_e) => {
            if *rb != RigidBody::Kinematic {
                commands.entity(ball_e).insert((RigidBody::Kinematic, Sensor));
            }
            *forces.linear_velocity_mut() = Vec3::ZERO;
            let live_held = matches!(*ball_state, BallState::Held(_));
            if let Ok((p, intent, tf, vel)) = players.get(carrier_e) {
                let horiz_speed = Vec2::new(vel.x, vel.z).length();
                let winding_up =
                    live_held && (throw_charge.charging || p.ai_throw_windup_timer > 0.0);
                let in_qb_pocket = live_held
                    && is_qb_pocket_mode(
                        p,
                        tf.translation.z,
                        match_state.rules.possession,
                        match_state.rules.line_of_scrimmage_yd,
                        true,
                        intent.sprint,
                        horiz_speed,
                    );
                let carry_mode = if winding_up {
                    BallCarryMode::ThrowWindup
                } else if in_qb_pocket {
                    BallCarryMode::QbPocketTwoHand
                } else if horiz_speed > 0.7 {
                    BallCarryMode::RunningCarry
                } else {
                    BallCarryMode::StandingIdle
                };
                let (pos, rot) = carrier_hand_position(tf, p, &bone_globals, carry_mode);
                ball_tf.translation = pos;
                ball_tf.rotation = rot;
                if live_held && *phase.get() == PlayPhase::LivePlay {
                    off_writer.write(OfficiatingEventMessage(PlayEvent::BallPositionSample {
                        offense_yard: z_to_offense_yard(tf.translation.z, match_state.rules.possession),
                        carrier_team: p.team,
                    }));
                }
            }
        }
        BallState::InFlight {
            thrower,
            thrower_team,
            impetus_team,
            flight_time,
            tipped,
            is_backward_lateral,
        } => {
            let next_ft = flight_time + dt;
            let v = forces.linear_velocity();
            let rel_air = v - wind.velocity;
            let speed = rel_air.length();

            if speed > 0.5 {
                let drag_force = -rel_air * speed * BALL_DRAG_COEFF * 0.42;
                forces.apply_force(drag_force);

                if !tipped && v.length() > 0.5 {
                    let look_rot = Transform::IDENTITY.looking_to(v.normalize(), Vec3::Y).rotation;
                    let spiral = Quat::from_rotation_z(next_ft * 34.0);
                    ball_tf.rotation = look_rot * spiral;
                }
            }

            if *phase.get() == PlayPhase::LivePlay
                && next_ft > 0.15
                && (hit_turf || is_out_of_bounds(ball_tf.translation.x, ball_tf.translation.z))
            {
                commands.entity(ball_e).remove::<Sensor>();
                off_writer.write(OfficiatingEventMessage(PlayEvent::PassEnded));

                if is_backward_lateral {
                    if is_out_of_bounds(ball_tf.translation.x, ball_tf.translation.z) {
                        let off_yd = z_to_offense_yard(ball_tf.translation.z, match_state.rules.possession);
                        *ball_state = BallState::Dead;
                        play_dead_writer.write(PlayDeadMessage {
                            outcome: PlayOutcome::FumbleOutOfBounds {
                                last_team: thrower_team,
                                impetus_team,
                                offense_yard: off_yd,
                            },
                        });
                    } else {
                        // Dropped backward lateral is a LIVE FUMBLE!
                        let cur_v = forces.linear_velocity();
                        *forces.linear_velocity_mut() = Vec3::new(cur_v.x * 0.45, (-cur_v.y * 0.42).max(1.8), cur_v.z * 0.45);
                        *ball_state = BallState::LooseFumble {
                            last_team: thrower_team,
                            impetus_team,
                            loose_time: 0.0,
                            needs_launch: false,
                        };
                    }
                } else {
                    *ball_state = BallState::Dead;
                    play_dead_writer.write(PlayDeadMessage {
                        outcome: PlayOutcome::IncompletePass,
                    });
                }
                return;
            }

            *ball_state = BallState::InFlight {
                thrower,
                thrower_team,
                impetus_team,
                flight_time: next_ft,
                tipped,
                is_backward_lateral,
            };
        }
        BallState::KickInFlight {
            kicking_team,
            kind,
            flight_time,
            mut bounced,
        } => {
            let next_ft = flight_time + dt;
            let v = forces.linear_velocity();
            let rel_air = v - wind.velocity;
            let speed = rel_air.length();
            if speed > 0.4 {
                let drag_force = -rel_air * speed * (BALL_DRAG_COEFF * 0.85) * 0.42;
                forces.apply_force(drag_force);
            }
            ball_tf.rotate_local_x(dt * 12.0);

            // Re-enable solid collision on FG/PAT once safely clear of the Holder & line so it can DOINK off uprights!
            if matches!(kind, KickKind::FieldGoal | KickKind::ExtraPoint)
                && flight_time <= 0.30
                && next_ft > 0.30
            {
                commands.entity(ball_e).remove::<Sensor>();
            }

            if next_ft > 0.25 && hit_turf && !bounced {
                bounced = true;
                // Remove Sensor on turf hit so kicked ball physically bounces & rolls across grass!
                commands.entity(ball_e).remove::<Sensor>();
                // Give realistic lively football bounce upward if it was Sensor when touching y<=0.16
                let cur_v = forces.linear_velocity();
                if cur_v.y < 0.0 {
                    *forces.linear_velocity_mut() = Vec3::new(cur_v.x * 0.65, (-cur_v.y * 0.48).max(2.5), cur_v.z * 0.65);
                }
            }

            *ball_state = BallState::KickInFlight {
                kicking_team,
                kind,
                flight_time: next_ft,
                bounced,
            };
        }
        BallState::LooseFumble {
            last_team,
            impetus_team,
            loose_time,
            needs_launch,
        } => {
            if needs_launch {
                commands
                    .entity(ball_e)
                    .insert(RigidBody::Dynamic)
                    .remove::<Sensor>();
                let mut rng = rand::rng();
                let pop_vel = Vec3::new(
                    rng.random_range(-3.5..3.5),
                    rng.random_range(3.2..5.5),
                    rng.random_range(-3.5..3.5),
                );
                *forces.linear_velocity_mut() = pop_vel;
                *forces.angular_velocity_mut() = Vec3::new(10.0, 7.0, 12.0);
            }
            let next_lt = loose_time + dt;
            if *phase.get() == PlayPhase::LivePlay
                && next_lt > 0.04
                && is_out_of_bounds(ball_tf.translation.x, ball_tf.translation.z)
            {
                let off_yd = z_to_offense_yard(ball_tf.translation.z, match_state.rules.possession);
                *ball_state = BallState::Dead;
                play_dead_writer.write(PlayDeadMessage {
                    outcome: PlayOutcome::FumbleOutOfBounds {
                        last_team,
                        impetus_team,
                        offense_yard: off_yd,
                    },
                });
                return;
            }
            *ball_state = BallState::LooseFumble {
                last_team,
                impetus_team,
                loose_time: next_lt,
                needs_launch: false,
            };
        }
        BallState::Dead => {
            // Ensure dead ball is always dynamic & solid so it drops to turf and rolls naturally (NEVER floats!)
            if *rb != RigidBody::Dynamic {
                commands
                    .entity(ball_e)
                    .insert(RigidBody::Dynamic)
                    .remove::<Sensor>();
            }
        }
    }
}

/// Handles forward-pass catches/deflections, kickoff/punt fielding, and live fumble recoveries!
fn check_catches_kicks_and_fumbles(
    mut commands: Commands,
    phase: Res<State<PlayPhase>>,
    match_state: Res<MatchState>,
    mut ball_state: ResMut<BallState>,
    mut control: ResMut<ControlState>,
    mut play_dead_writer: MessageWriter<PlayDeadMessage>,
    mut off_writer: MessageWriter<OfficiatingEventMessage>,
    mut ball_query: Query<(Entity, &Transform, &mut LinearVelocity), With<Football>>,
    mut players: Query<(Entity, &mut FootballPlayer, &Transform), Without<Football>>,
) {
    if *phase.get() != PlayPhase::LivePlay {
        return;
    }

    let Ok((ball_e, ball_tf, mut ball_vel)) = ball_query.single_mut() else {
        return;
    };
    let ball_pos = ball_tf.translation;
    let possession = match_state.rules.possession;

    // --- A. LOOSE FUMBLE RECOVERY ---
    if let BallState::LooseFumble {
        loose_time,
        needs_launch: false,
        ..
    } = *ball_state
    {
        if loose_time > 0.38 {
            if let Some((rec_e, rec_team, rec_z)) = players
                .iter()
                .filter(|(_, p, _)| !p.knocked_down)
                .map(|(e, p, tf)| (e, p.team, tf.translation.z, tf.translation.distance(ball_pos)))
                .filter(|(_, _, _, d)| *d < 1.30)
                .min_by(|a, b| a.3.total_cmp(&b.3))
                .map(|(e, t, z, _)| (e, t, z))
            {
                commands.entity(ball_e).insert((RigidBody::Kinematic, Sensor));
                ball_vel.0 = Vec3::ZERO;
                *ball_state = BallState::Held(rec_e);
                if rec_team != possession {
                    let own_yd = 100.0 - z_to_offense_yard(rec_z, possession);
                    if let Ok((_, mut rp, _)) = players.get_mut(rec_e) {
                        rp.possession_gain_own_yard = Some(own_yd);
                        rp.exited_own_endzone = own_yd > 0.0;
                    }
                }
                if control.auto_switch_to_receiver
                    && !control.ai_takes_over_controlled
                    && rec_team == possession
                {
                    control.controlled = Some(rec_e);
                }
            }
        }
        return;
    }

    // --- B. KICKOFF & PUNT FIELDING ---
    if let BallState::KickInFlight {
        kicking_team,
        kind: kind @ (KickKind::Kickoff | KickKind::Punt),
        flight_time,
        bounced,
    } = *ball_state
    {
        if flight_time < 0.35 {
            return;
        }
        let receiving_team = kicking_team.opponent();

        // Check receiving team player fielding the kick
        if let Some((ret_e, ret_z)) = players
            .iter()
            .filter(|(_, p, _)| p.team == receiving_team && !p.knocked_down)
            .map(|(e, _, tf)| (e, tf.translation.z, (tf.translation + Vec3::Y * 0.3).distance(ball_pos)))
            .filter(|(_, _, d)| *d < 1.85)
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(e, z, _)| (e, z))
        {
            commands.entity(ball_e).insert((RigidBody::Kinematic, Sensor));
            ball_vel.0 = Vec3::ZERO;
            *ball_state = BallState::Held(ret_e);
            let own_yd = 100.0 - z_to_offense_yard(ret_z, possession);
            if let Ok((_, mut rp, _)) = players.get_mut(ret_e) {
                rp.possession_gain_own_yard = Some(own_yd);
                rp.exited_own_endzone = own_yd > 0.0;
            }

            // Hand control to the returner only if Auto-Switch is enabled
            if control.auto_switch_to_receiver && !control.ai_takes_over_controlled {
                let user_on_receiving = control
                    .controlled
                    .and_then(|ce| players.get(ce).ok())
                    .is_some_and(|(_, p, _)| p.team == receiving_team);
                if user_on_receiving {
                    control.controlled = Some(ret_e);
                }
            }
            return;
        }

        // Kicking team downing a bounced punt
        if kind == KickKind::Punt && bounced {
            if players.iter().any(|(_, p, tf)| {
                p.team == kicking_team && !p.knocked_down && tf.translation.distance(ball_pos) < 1.25
            }) {
                let off_yd = z_to_offense_yard(ball_pos.z, kicking_team);
                *ball_state = BallState::Dead;
                if off_yd >= 100.0 {
                    play_dead_writer.write(PlayDeadMessage {
                        outcome: PlayOutcome::Touchback,
                    });
                } else {
                    play_dead_writer.write(PlayDeadMessage {
                        outcome: PlayOutcome::KickReturnDownAt {
                            receiving_offense_yard: (100.0 - off_yd).clamp(1.0, 99.0),
                        },
                    });
                }
            }
        }
        return;
    }

    // --- C. FORWARD PASS & BACKWARD LATERAL CATCHES / DEFLECTIONS ---
    let BallState::InFlight {
        thrower,
        thrower_team,
        impetus_team,
        flight_time,
        tipped,
        is_backward_lateral,
    } = *ball_state
    else {
        return;
    };

    if flight_time < 0.14 {
        return;
    }

    let mut best_candidate: Option<(Entity, TeamSide, f32, f32, f32)> = None;
    let mut nearby_opponents = 0_usize;

    for (e, p, tf) in &players {
        let recent_diving_catch =
            p.ragdoll_active && !p.touched_by_opponent_for_down && p.fall_timer < 0.25;
        if (p.knocked_down && !recent_diving_catch) || (e == thrower && flight_time < 0.45) {
            continue;
        }
        // Any teammate (including OL!) can catch a backward lateral; forward passes require eligible receiver
        if !is_backward_lateral && p.team == thrower_team && !p.position.is_eligible_receiver() {
            continue;
        }

        let chest_pos = tf.translation + Vec3::Y * 0.35;
        let to_ball = ball_pos - chest_pos;
        let dist = to_ball.length();
        let passing_closest = to_ball.dot(ball_vel.0) >= 0.0;
        let is_user = control.controlled == Some(e) && !control.ai_takes_over_controlled;
        let is_diving_catch = p.dive_kind == Some(crate::player::DiveKind::Catch)
            || (p.ragdoll_active && !p.touched_by_opponent_for_down && p.fall_timer < 0.25);
        let max_reach = if is_diving_catch {
            2.10
        } else if is_user {
            1.75
        } else {
            1.55
        };

        if dist < 0.85 || (is_diving_catch && dist < 1.90) || (dist < max_reach && passing_closest) {
            if let Some((_, _, _, _, best_d)) = best_candidate {
                if dist < best_d {
                    best_candidate = Some((e, p.team, p.attributes.catching, tf.translation.z, dist));
                }
            } else {
                best_candidate = Some((e, p.team, p.attributes.catching, tf.translation.z, dist));
            }
        }
    }

    let Some((catcher_e, catcher_team, catcher_rating, catcher_z, catch_dist)) = best_candidate else {
        return;
    };

    for (e, p, tf) in &players {
        if e != catcher_e && p.team != catcher_team && !p.knocked_down {
            if tf.translation.distance(ball_pos) < 1.65 {
                nearby_opponents += 1;
            }
        }
    }

    let ball_speed = ball_vel.0.length();
    let reach_factor = if catch_dist <= 0.95 {
        1.0
    } else {
        (1.0 - (catch_dist - 0.95) * 0.35).clamp(0.65, 1.0)
    };
    let speed_factor = (1.0 - (ball_speed - 24.0).max(0.0) * 0.015).clamp(0.82, 1.0);
    let rating_factor = (0.55 + (catcher_rating / 100.0) * 0.47).min(0.98);
    let base_prob = rating_factor
        * reach_factor
        * speed_factor
        * if nearby_opponents > 0 { 0.68 } else { 1.0 }
        * if tipped { 0.72 } else { 1.0 };

    let mut rng = rand::rng();
    if rng.random::<f32>() < base_prob.clamp(0.25, 0.97) {
        commands.entity(ball_e).insert((RigidBody::Kinematic, Sensor));
        ball_vel.0 = Vec3::ZERO;
        *ball_state = BallState::Held(catcher_e);
        if catcher_team != possession {
            let own_yd = 100.0 - z_to_offense_yard(catcher_z, possession);
            if let Ok((_, mut cp, _)) = players.get_mut(catcher_e) {
                cp.possession_gain_own_yard = Some(own_yd);
                cp.exited_own_endzone = own_yd > 0.0;
            }
        }
        off_writer.write(OfficiatingEventMessage(PlayEvent::PassEnded));

        if control.auto_switch_to_receiver
            && !control.ai_takes_over_controlled
            && control.controlled == Some(thrower)
            && catcher_team == thrower_team
        {
            control.controlled = Some(catcher_e);
        }
    } else {
        let deflect_dir = Vec3::new(
            rng.random_range(-0.65..0.65),
            rng.random_range(0.45..0.95),
            rng.random_range(-0.65..0.65),
        )
        .normalize();
        ball_vel.0 = deflect_dir * (ball_speed * 0.42).clamp(4.5, 10.0);
        // NFL Rule 3-17-1: A defensive deflection of a backward pass in the field of play supplies new impetus!
        let next_impetus = if is_backward_lateral
            && catcher_team != thrower_team
            && !is_in_own_endzone(ball_pos.z, possession)
        {
            catcher_team
        } else {
            impetus_team
        };
        off_writer.write(OfficiatingEventMessage(PlayEvent::PassTipped));
        *ball_state = BallState::InFlight {
            thrower,
            thrower_team,
            impetus_team: next_impetus,
            flight_time: 0.0,
            tipped: true,
            is_backward_lateral,
        };
    }
}

/// Detect touchdowns, return touchdowns, safeties, and out-of-bounds for a live ball carrier.
fn check_scoring_and_bounds(
    phase: Res<State<PlayPhase>>,
    match_state: Res<MatchState>,
    mut ball_state: ResMut<BallState>,
    mut play_dead_writer: MessageWriter<PlayDeadMessage>,
    mut players: Query<(&mut FootballPlayer, &Transform)>,
) {
    if *phase.get() != PlayPhase::LivePlay {
        return;
    }

    let BallState::Held(carrier_e) = *ball_state else {
        return;
    };

    let Ok((mut carrier_p, carrier_tf)) = players.get_mut(carrier_e) else {
        return;
    };

    let pos = carrier_tf.translation;
    let possession = match_state.rules.possession;
    let offense_yard = z_to_offense_yard(pos.z, possession);
    let is_kick_return = matches!(
        match_state.rules.snap_kind,
        SnapKind::Kickoff { .. } | SnapKind::Punt
    );

    if carrier_p.team == possession {
        if is_in_opponent_endzone(pos.z, possession) {
            *ball_state = BallState::HeldAfterWhistle(carrier_e);
            play_dead_writer.write(PlayDeadMessage {
                outcome: PlayOutcome::Touchdown,
            });
            return;
        }
        if is_out_of_bounds(pos.x, pos.z) {
            *ball_state = BallState::HeldAfterWhistle(carrier_e);
            play_dead_writer.write(PlayDeadMessage {
                outcome: PlayOutcome::OutOfBoundsAt { offense_yard },
            });
        }
    } else {
        let carrier_own_yd = 100.0 - offense_yard;
        if carrier_own_yd > 0.5 {
            carrier_p.exited_own_endzone = true;
        }
        // Defense / Return team carrying the ball toward kicking/offense team's end zone
        if is_in_own_endzone(pos.z, possession) {
            *ball_state = BallState::HeldAfterWhistle(carrier_e);
            play_dead_writer.write(PlayDeadMessage {
                outcome: if is_kick_return {
                    PlayOutcome::KickReturnTouchdown
                } else {
                    PlayOutcome::DefensiveTouchdown
                },
            });
            return;
        }
        if is_out_of_bounds(pos.x, pos.z) {
            *ball_state = BallState::HeldAfterWhistle(carrier_e);
            let outcome = if carrier_own_yd <= 0.0 {
                classify_return_endzone_down(
                    carrier_p.possession_gain_own_yard,
                    carrier_p.exited_own_endzone,
                    is_kick_return,
                )
            } else if is_kick_return {
                PlayOutcome::KickReturnDownAt {
                    receiving_offense_yard: carrier_own_yd.clamp(1.0, 99.0),
                }
            } else {
                PlayOutcome::InterceptionAt { offense_yard }
            };
            play_dead_writer.write(PlayDeadMessage { outcome });
        }
    }
}

/// Draw a subtle 3D ballistic trajectory arc while user holds LMB to charge a throw.
fn draw_throw_arc_preview(
    mut gizmos: Gizmos,
    charge_state: Res<ThrowChargeState>,
    ball_state: Res<BallState>,
    players: Query<(&FootballPlayer, &LinearVelocity)>,
) {
    if !charge_state.charging {
        return;
    }
    let BallState::Held(carrier_e) = *ball_state else {
        return;
    };
    let Ok((p, vel)) = players.get(carrier_e) else {
        return;
    };

    let min_speed = 13.5;
    let max_speed = 29.0 * (0.80 + 0.25 * (p.attributes.throw_power / 100.0));
    let speed = min_speed + (max_speed - min_speed) * charge_state.charge.clamp(0.0, 1.0);
    let launch_vel = charge_state.aim_dir.normalize_or_zero() * speed
        + Vec3::new(vel.x, 0.0, vel.z) * 0.18;

    let pts = sample_ballistic_arc(
        charge_state.launch_origin.to_array(),
        launch_vel.to_array(),
        BALL_GRAVITY,
        BALL_DRAG_COEFF,
        24,
        0.06,
    );

    let arc_color = Color::srgb(0.25, 0.92, 1.0);
    for pair in pts.windows(2) {
        let a = Vec3::from_array(pair[0]);
        let b = Vec3::from_array(pair[1]);
        gizmos.line(a, b, arc_color);
    }

    if let Some(last) = pts.last() {
        let land = Vec3::new(last[0], 0.06, last[2]);
        gizmos.circle(
            Isometry3d::new(land, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)),
            0.55,
            Color::srgb(1.0, 0.85, 0.2),
        );
    }
}
