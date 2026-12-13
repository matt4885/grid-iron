use avian3d::prelude::*;
use bevy::prelude::*;
use gridiron_core::*;
use rand::Rng;

use crate::field::{MatchState, TurfGround};
use crate::kicking::{KickBallMessage, KickKind, WindState};
use crate::officiating::OfficiatingEventMessage;
use crate::play::{LivePlayStatTracker, PlayClock, StatPlayerRef};
use crate::player::ragdoll::RagdollPart;
use crate::player::{
    is_qb_pocket_mode, ControlState, DiveKind, FootballPlayer, PlayPhase, PlayerControlIntent,
    RagdollBoneMap, TurnoverGainKind,
};

/// Collision layers separating world geometry, upright player capsules, ragdoll limbs,
/// the football, and non-blocking props (like penalty flags).
#[derive(PhysicsLayer, Default, Clone, Copy, Debug)]
pub enum GameLayer {
    #[default]
    World,
    Player,
    Ragdoll,
    Ball,
    Prop,
}

pub struct BallPlugin;

impl Plugin for BallPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<BallState>()
            .init_resource::<BallFlightTracker>()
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
            .add_systems(
                Update,
                draw_throw_arc_preview.run_if(in_state(crate::replay::GamePauseState::Running)),
            );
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
        /// Seconds elapsed since the kick first touched the turf.
        bounce_time: f32,
        /// Consecutive seconds the bounced kick has remained nearly motionless on the turf.
        rest_time: f32,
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

#[derive(Debug, Clone)]
struct CatchBlend {
    start_pos: Vec3,
    start_rot: Quat,
    elapsed: f32,
    duration: f32,
}

/// Tracks previous-tick ball position for swept bone-accurate collision checks,
/// per-entity touch cooldowns (preventing ping-pong hot-potato between players),
/// deflection count, and brief smooth absorption when a catch lands in a player's hands.
#[derive(Resource, Default)]
pub struct BallFlightTracker {
    pub prev_pos: Option<Vec3>,
    /// Per-entity remaining touch cooldown (seconds) so Player B touching the ball
    /// never erases Player A's cooldown.
    pub touch_cooldowns: Vec<(Entity, f32)>,
    /// Number of tips, swats, or body ricochets on this flight.
    pub tip_count: u8,
    catch_blend: Option<CatchBlend>,
}

impl BallFlightTracker {
    pub fn reset_for_flight(&mut self, launch_pos: Vec3) {
        self.prev_pos = Some(launch_pos);
        self.touch_cooldowns.clear();
        self.tip_count = 0;
        self.catch_blend = None;
    }

    pub fn clear(&mut self) {
        self.prev_pos = None;
        self.touch_cooldowns.clear();
        self.tip_count = 0;
        self.catch_blend = None;
    }

    pub fn tick_cooldowns(&mut self, dt: f32) {
        for (_, rem) in &mut self.touch_cooldowns {
            *rem = (*rem - dt).max(0.0);
        }
        self.touch_cooldowns.retain(|(_, rem)| *rem > 0.0);
    }

    pub fn is_on_cooldown(&self, entity: Entity) -> bool {
        self.touch_cooldowns
            .iter()
            .any(|(e, rem)| *e == entity && *rem > 0.0)
    }

    pub fn record_touch(&mut self, entity: Entity, cooldown: f32) {
        if let Some((_, rem)) = self
            .touch_cooldowns
            .iter_mut()
            .find(|(e, _)| *e == entity)
        {
            *rem = rem.max(cooldown);
        } else {
            self.touch_cooldowns.push((entity, cooldown));
        }
        self.tip_count = self.tip_count.saturating_add(1);
    }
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
const BALL_EFFECTIVE_RADIUS: f32 = 0.095;

fn spawn_football(mut commands: Commands, asset_server: Res<AssetServer>) {
    let football_scene =
        asset_server.load(GltfAssetLabel::Scene(0).from_asset("models/football.glb"));

    commands.spawn((
        Football,
        RigidBody::Kinematic,
        // Regulation prolate football capsule (~0.28m nose-to-tail along local Z, 0.17m diameter)
        Collider::capsule_endpoints(0.085, Vec3::new(0.0, 0.0, -0.055), Vec3::new(0.0, 0.0, 0.055)),
        CollisionLayers::new(GameLayer::Ball, [GameLayer::World, GameLayer::Ragdoll]),
        Sensor,
        Mass(0.42),
        AngularInertia::new(Vec3::new(0.0045, 0.0045, 0.0022)),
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
    mut stat_tracker: ResMut<LivePlayStatTracker>,
    mut ball_state: ResMut<BallState>,
    mut flight_tracker: ResMut<BallFlightTracker>,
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
        // Trigger Kick animation on the kicking team's kicker/punter if not already mid-strike!
        for (mut p, _) in &mut players {
            if p.team == match_state.rules.possession
                && matches!(p.assignment, PlayAssignment::Kicker { .. })
                && p.kick_anim_timer <= 0.05
            {
                p.kick_anim_timer = 0.65;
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
        flight_tracker.clear();
        *ball_state = BallState::KickInFlight {
            kicking_team: match_state.rules.possession,
            kind: msg.kind,
            flight_time: 0.0,
            bounced: false,
            bounce_time: 0.0,
            rest_time: 0.0,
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
                from_p.handoff_grace_timer = 0.85;
            }
            if let Ok((mut to_p, to_tf)) = players.get_mut(msg.to) {
                to_p.handoff_grace_timer = 0.85;
                let (pos, rot) = carrier_hand_position(
                    to_tf,
                    &to_p,
                    &bone_globals,
                    BallCarryMode::RunningCarry,
                );
                ball_tf.translation = pos;
                ball_tf.rotation = rot;
                flight_tracker.clear();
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
        let min_release_y = thrower_tf.translation.y + 0.86;
        let raw_launch = thrower_p
            .right_hand_bone
            .and_then(|he| bone_globals.get(he).ok())
            .map(|hgtf| hgtf.translation() + launch_dir * 0.20 + Vec3::Y * 0.08)
            .unwrap_or_else(|| thrower_tf.translation + Vec3::Y * 0.90 + launch_dir * 0.42);
        let launch_pos = Vec3::new(raw_launch.x, raw_launch.y.max(min_release_y), raw_launch.z);

        ball_tf.translation = launch_pos;
        if msg.velocity.length_squared() > 0.1 {
            ball_tf.look_to(msg.velocity.normalize(), Vec3::Y);
        }
        // Solid dynamic body immediately in flight! (Collides with World & Ragdoll in Avian3D,
        // and uses exact swept bone-capsule physics against upright players.)
        commands
            .entity(ball_e)
            .insert(RigidBody::Dynamic)
            .remove::<Sensor>();
        lin_vel.0 = msg.velocity;
        ang_vel.0 = Vec3::ZERO;
        flight_tracker.reset_for_flight(launch_pos);

        if is_forward && thrower_team == possession && !stat_tracker.pass_was_forward {
            stat_tracker.passer = Some(StatPlayerRef::from_player(&thrower_p));
            stat_tracker.pass_was_forward = true;
        }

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
    kick_meter: Option<Res<crate::kicking::KickMeterState>>,
    mut ball_state: ResMut<BallState>,
    mut flight_tracker: ResMut<BallFlightTracker>,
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
        || ball_tf.translation.y <= 0.13;

    flight_tracker.tick_cooldowns(dt);

    match ball_state.clone() {
        BallState::OnTeePreSnap => {
            flight_tracker.clear();
            if *rb != RigidBody::Kinematic {
                commands.entity(ball_e).insert((RigidBody::Kinematic, Sensor));
            }
            *forces.linear_velocity_mut() = Vec3::ZERO;
            let los_z = offense_yard_to_z(
                match_state.rules.line_of_scrimmage_yd,
                match_state.rules.possession,
            );
            if let Some(approach) = kick_meter
                .as_deref()
                .and_then(|km| km.pending_kick.as_ref())
            {
                let (pos, rot) = crate::kicking::compute_kick_approach_ball_pose(approach, los_z);
                ball_tf.translation = pos;
                ball_tf.rotation = rot;
            } else if matches!(match_state.rules.snap_kind, SnapKind::Kickoff { .. }) {
                // Seated upright inside the 3D kickoff tee at the kickoff yard line!
                ball_tf.translation = Vec3::new(0.0, 0.195, los_z);
                ball_tf.rotation = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2 * 0.88);
            } else {
                // Scrimmage, Field Goal, Extra Point & Punt: ball rests on the Line of Scrimmage
                // right under the Center / Long Snapper until snapped!
                ball_tf.translation = Vec3::new(0.0, 0.14, los_z);
                ball_tf.rotation = Quat::IDENTITY;
            }
        }
        BallState::Snapped { target_qb, elapsed } => {
            if *rb != RigidBody::Kinematic {
                commands.entity(ball_e).insert((RigidBody::Kinematic, Sensor));
            }
            let next_t = elapsed + dt;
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
                // Authentic NFL snap flight time (~0.14s under center, ~0.32–0.36s shotgun)
                let snap_dist = Vec2::new(end.x - start.x, end.z - start.z).length();
                let snap_duration = (snap_dist / 14.0).clamp(0.14, 0.36);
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
                if let Some(ref mut blend) = flight_tracker.catch_blend {
                    blend.elapsed += dt;
                    let u = (blend.elapsed / blend.duration).clamp(0.0, 1.0);
                    let ease = 1.0 - (1.0 - u) * (1.0 - u);
                    ball_tf.translation = blend.start_pos.lerp(pos, ease);
                    ball_tf.rotation = blend.start_rot.slerp(rot, ease);
                    if u >= 1.0 {
                        flight_tracker.catch_blend = None;
                    }
                } else {
                    ball_tf.translation = pos;
                    ball_tf.rotation = rot;
                }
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
                && next_ft > 0.12
                && (hit_turf || is_out_of_bounds(ball_tf.translation.x, ball_tf.translation.z))
            {
                commands.entity(ball_e).remove::<Sensor>();
                flight_tracker.clear();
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
            mut bounce_time,
            mut rest_time,
        } => {
            let next_ft = flight_time + dt;
            let v = forces.linear_velocity();
            let rel_air = v - wind.velocity;
            let speed = rel_air.length();
            if speed > 0.4 {
                let drag_force = -rel_air * speed * (BALL_DRAG_COEFF * 0.85) * 0.42;
                forces.apply_force(drag_force);
            }
            if !bounced {
                ball_tf.rotate_local_x(dt * 12.0);
            }

            // Re-enable solid collision on FG/PAT once safely clear of the Holder & line so it can DOINK off uprights!
            if matches!(kind, KickKind::FieldGoal | KickKind::ExtraPoint)
                && flight_time <= 0.30
                && next_ft > 0.30
            {
                commands.entity(ball_e).remove::<Sensor>();
            }

            if next_ft > 0.25 && hit_turf && !bounced {
                bounced = true;
                bounce_time = 0.0;
                rest_time = 0.0;
                // Remove Sensor on turf hit so kicked ball physically bounces & rolls across grass!
                commands.entity(ball_e).remove::<Sensor>();
                // Give realistic lively football bounce upward if it was Sensor when touching y<=0.16
                let cur_v = forces.linear_velocity();
                if cur_v.y < 0.0 {
                    *forces.linear_velocity_mut() =
                        Vec3::new(cur_v.x * 0.62, (-cur_v.y * 0.46).max(2.2), cur_v.z * 0.62);
                }
            } else if bounced {
                bounce_time += dt;
                let cur_v = forces.linear_velocity();
                let horiz_spd = Vec2::new(cur_v.x, cur_v.z).length();
                if hit_turf {
                    // Natural turf rolling drag so a bounced punt rolls ~6-14 yds then slows to a stop
                    let roll_damp = (1.0 - dt * 1.15).clamp(0.0, 1.0);
                    forces.linear_velocity_mut().x = cur_v.x * roll_damp;
                    forces.linear_velocity_mut().z = cur_v.z * roll_damp;
                }
                if hit_turf && horiz_spd < 0.48 && cur_v.y.abs() < 0.65 {
                    rest_time += dt;
                } else {
                    rest_time = 0.0;
                }
            }

            *ball_state = BallState::KickInFlight {
                kicking_team,
                kind,
                flight_time: next_ft,
                bounced,
                bounce_time,
                rest_time,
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
            flight_tracker.clear();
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

/// Exact closest points between two 3D line segments `[a0, a1]` and `[b0, b1]`.
/// Returns `(t_on_a, point_on_a, point_on_b, distance)`.
/// Handles degenerate point segments (`a0 == a1` or `b0 == b1`) and parallel segments cleanly.
pub fn closest_points_segments(a0: Vec3, a1: Vec3, b0: Vec3, b1: Vec3) -> (f32, Vec3, Vec3, f32) {
    let d1 = a1 - a0;
    let d2 = b1 - b0;
    let r = a0 - b0;
    let a = d1.dot(d1);
    let e = d2.dot(d2);
    let f = d2.dot(r);

    let (s, t) = if a <= 1e-8 && e <= 1e-8 {
        (0.0, 0.0)
    } else if a <= 1e-8 {
        (0.0, (f / e).clamp(0.0, 1.0))
    } else {
        let c = d1.dot(r);
        if e <= 1e-8 {
            ((-c / a).clamp(0.0, 1.0), 0.0)
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let mut s = if denom.abs() > 1e-8 {
                ((b * f - c * e) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut t = (b * s + f) / e;
            if t < 0.0 {
                t = 0.0;
                s = (-c / a).clamp(0.0, 1.0);
            } else if t > 1.0 {
                t = 1.0;
                s = ((b - c) / a).clamp(0.0, 1.0);
            }
            (s, t)
        }
    };

    let c1 = a0 + d1 * s;
    let c2 = b0 + d2 * t;
    (s, c1, c2, c1.distance(c2))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassContactKind {
    /// Clean two-hand catch pocket directly in front of a facing, unblocked player.
    HandsCatchPocket,
    /// Outstretched forearm / high-point fingertip reach (defender swat zone or tough WR snag).
    ForearmOrOutstretched,
    /// Direct physical body collision (helmet, chest/back torso, or legs) — always ricochets!
    BodyPart,
}

#[derive(Debug, Clone, Copy)]
pub struct PassContact {
    pub kind: PassContactKind,
    /// Normalized swept time of impact along `[seg_a, seg_b]` in `[0, 1]`.
    pub toi: f32,
    /// World-space ball position at closest impact.
    pub hit_point: Vec3,
    /// Outward surface normal pointing from the player part toward the ball.
    pub normal: Vec3,
    /// Horizontal dot product between player facing forward and direction to ball.
    pub facing_dot: f32,
}

/// Live 3D skeleton capsule geometry for an upright player, populated from glTF bones
/// (with an anatomical fallback when running headless tests without loaded scenes).
#[derive(Debug, Clone, Copy)]
pub struct PlayerBodyGeometry {
    pub hips: Vec3,
    pub chest: Vec3,
    pub head: Vec3,
    pub elbow_l: Vec3,
    pub palm_l: Vec3,
    pub elbow_r: Vec3,
    pub palm_r: Vec3,
    pub foot_l: Vec3,
    pub foot_r: Vec3,
    pub torso_radius: f32,
    pub head_radius: f32,
    pub leg_radius: f32,
    pub facing_fwd: Vec3,
    pub shoulder_reach: f32,
    pub feet_y: f32,
}

impl PlayerBodyGeometry {
    pub fn from_player(
        tf: &Transform,
        player: &FootballPlayer,
        bone_map: &RagdollBoneMap,
        bone_globals: &Query<&GlobalTransform, (Without<Football>, Without<FootballPlayer>)>,
    ) -> Self {
        let sy = player.build_scale.y;
        let center_y = 1.88 * sy * 0.5;
        let feet_y = (tf.translation.y - center_y).max(0.0);
        let fwd = Vec3::new(-player.facing_yaw.sin(), 0.0, -player.facing_yaw.cos())
            .normalize_or_zero();
        let right = Vec3::new(player.facing_yaw.cos(), 0.0, -player.facing_yaw.sin())
            .normalize_or_zero();
        let base = Vec3::new(tf.translation.x, feet_y, tf.translation.z);

        let bone_pos = |opt: Option<Entity>, fallback: Vec3| -> Vec3 {
            opt.and_then(|e| bone_globals.get(e).ok())
                .map(|gtf| gtf.translation())
                .unwrap_or(fallback)
        };
        let palm_pos = |opt: Option<Entity>, fallback: Vec3| -> Vec3 {
            opt.and_then(|e| bone_globals.get(e).ok())
                .map(|gtf| gtf.translation() + (gtf.rotation() * Vec3::Y) * 0.055)
                .unwrap_or(fallback)
        };

        let crouch_drop = if player.is_engaged_blocking { 0.18 * sy } else { 0.0 };
        let hips = bone_pos(bone_map.hips, base + Vec3::Y * (0.96 * sy - crouch_drop * 0.5));
        let chest = bone_pos(
            bone_map.chest,
            base + Vec3::Y * (1.40 * sy - crouch_drop * 0.85) + fwd * (crouch_drop * 0.5),
        );
        let head = bone_pos(
            bone_map.head,
            base + Vec3::Y * (1.74 * sy - crouch_drop) + fwd * (crouch_drop * 0.7),
        );

        let arm_reach_fwd = if player.dive_kind == Some(DiveKind::Catch) {
            0.55 * sy
        } else {
            0.34 * sy
        };
        let elbow_l = bone_pos(
            player.left_elbow_bone.or(bone_map.lower_arm_l),
            chest - right * (0.24 * player.build_scale.x) + fwd * (0.14 * sy),
        );
        let palm_l = palm_pos(
            player.left_hand_bone,
            chest - right * (0.18 * player.build_scale.x) + fwd * arm_reach_fwd + Vec3::Y * (0.08 * sy),
        );
        let elbow_r = bone_pos(
            player.right_elbow_bone.or(bone_map.lower_arm_r),
            chest + right * (0.24 * player.build_scale.x) + fwd * (0.14 * sy),
        );
        let palm_r = palm_pos(
            player.right_hand_bone,
            chest + right * (0.18 * player.build_scale.x) + fwd * arm_reach_fwd + Vec3::Y * (0.08 * sy),
        );

        let foot_l = bone_pos(
            bone_map.lower_leg_l,
            base - right * 0.14 + Vec3::Y * 0.12,
        );
        let foot_r = bone_pos(
            bone_map.lower_leg_r,
            base + right * 0.14 + Vec3::Y * 0.12,
        );

        Self {
            hips,
            chest,
            head,
            elbow_l,
            palm_l,
            elbow_r,
            palm_r,
            foot_l,
            foot_r,
            torso_radius: (player.attributes.shoulder_width_m * 0.36).clamp(0.18, 0.27),
            head_radius: 0.135,
            leg_radius: 0.095,
            facing_fwd: fwd,
            shoulder_reach: (0.72 * sy).clamp(0.64, 0.84),
            feet_y,
        }
    }
}

/// Computes the earliest surface-entry point along `[seg_a, seg_b]` for a capsule `[b0, b1]`
/// with combined radius `hit_r`. Returns `Some((toi_entry, entry_ball_pt, body_pt, outward_normal))`.
fn swept_capsule_entry(
    seg_a: Vec3,
    seg_b: Vec3,
    b0: Vec3,
    b1: Vec3,
    hit_r: f32,
) -> Option<(f32, Vec3, Vec3, Vec3)> {
    let (t_closest, pt_a, pt_b, dist) = closest_points_segments(seg_a, seg_b, b0, b1);
    if dist > hit_r {
        return None;
    }
    let seg_vec = seg_b - seg_a;
    let seg_len = seg_vec.length();
    let t_entry = if seg_len > 1e-5 {
        let penetration_half_chord = (hit_r * hit_r - dist * dist).max(0.0).sqrt();
        (t_closest - penetration_half_chord / seg_len).clamp(0.0, 1.0)
    } else {
        t_closest
    };
    let entry_pt = seg_a + seg_vec * t_entry;
    // Closest point on the capsule axis `[b0, b1]` to the true surface entry point
    let (_, _, axis_pt, _) = closest_points_segments(entry_pt, entry_pt, b0, b1);
    let mut normal = (entry_pt - axis_pt).normalize_or_zero();
    if normal.length_squared() < 0.01 {
        normal = (pt_a - pt_b).normalize_or_zero();
    }
    if normal.length_squared() < 0.01 && seg_len > 1e-5 {
        normal = -seg_vec / seg_len;
    }
    if normal.length_squared() < 0.01 {
        normal = Vec3::Y;
    }
    Some((t_entry, entry_pt, axis_pt, normal))
}

/// Evaluates exact swept contact along `[seg_a, seg_b]` against a player's 3D skeleton
/// (hands, forearms, active reach cone, torso, helmet, and legs).
///
/// - Engaged blockers and back-turned players NEVER get hand/reach catches or swats —
///   only true physical hits on their body parts deflect the ball.
/// - Standing vertical reach naturally caps at shoulder + arm length (~2.3m), requiring
///   a real physics jump to reach higher passes.
pub fn evaluate_swept_pass_contact(
    seg_a: Vec3,
    seg_b: Vec3,
    geom: &PlayerBodyGeometry,
    can_use_hands: bool,
    is_user: bool,
    is_diving_catch: bool,
) -> Option<PassContact> {
    let mut best_hand: Option<PassContact> = None;
    let mut best_body: Option<PassContact> = None;

    let consider_hand = |slot: &mut Option<PassContact>, cand: PassContact| {
        if let Some(prev) = *slot {
            // Within the same player on one swept tick, a clean two-hand catch pocket always
            // takes priority over grazing the outer reach boundary on the way into their hands!
            if cand.kind == PassContactKind::HandsCatchPocket
                && prev.kind != PassContactKind::HandsCatchPocket
            {
                *slot = Some(cand);
            } else if cand.kind == prev.kind && cand.toi < prev.toi {
                *slot = Some(cand);
            }
        } else {
            *slot = Some(cand);
        }
    };

    let consider_body = |slot: &mut Option<PassContact>, cand: PassContact| {
        if let Some(prev) = *slot {
            if cand.toi < prev.toi {
                *slot = Some(cand);
            }
        } else {
            *slot = Some(cand);
        }
    };

    let incoming_from_dir = {
        let back = Vec3::new(seg_a.x - seg_b.x, 0.0, seg_a.z - seg_b.z);
        back.normalize_or_zero()
    };

    let compute_facing_dot = |pt: Vec3| -> f32 {
        let horiz = Vec3::new(pt.x - geom.chest.x, 0.0, pt.z - geom.chest.z);
        if horiz.length_squared() < 0.04 {
            // Directly on player's vertical centerline: check whether the ball arrived from in front
            if incoming_from_dir.length_squared() > 0.01 {
                incoming_from_dir.dot(geom.facing_fwd)
            } else {
                1.0
            }
        } else {
            horiz.normalize_or_zero().dot(geom.facing_fwd)
        }
    };

    // --- 1. HANDS, FOREARMS & ANATOMICAL REACH (only if free, eligible, and seeing the ball) ---
    if can_use_hands {
        // 1A. Direct bone contact with the two-hand palm pocket `[palm_l, palm_r]`
        let pocket_r = if is_diving_catch {
            0.34
        } else if is_user {
            0.30
        } else {
            0.26
        };
        if let Some((toi, pt_ball, _, _)) =
            swept_capsule_entry(seg_a, seg_b, geom.palm_l, geom.palm_r, pocket_r)
        {
            let fdot = compute_facing_dot(pt_ball);
            if fdot >= 0.15 || is_diving_catch {
                let normal = (pt_ball - geom.chest).normalize_or_zero();
                let normal = if normal.length_squared() > 0.01 {
                    normal
                } else {
                    geom.facing_fwd
                };
                consider_hand(
                    &mut best_hand,
                    PassContact {
                        kind: PassContactKind::HandsCatchPocket,
                        toi,
                        hit_point: pt_ball,
                        normal,
                        facing_dot: fdot,
                    },
                );
            }
        }

        // 1B. Direct bone contact with left/right forearm capsules `[elbow, palm]`
        let forearm_r = 0.19;
        for (elbow, palm) in [(geom.elbow_l, geom.palm_l), (geom.elbow_r, geom.palm_r)] {
            if let Some((toi, pt_ball, _, normal)) =
                swept_capsule_entry(seg_a, seg_b, elbow, palm, forearm_r)
            {
                let fdot = compute_facing_dot(pt_ball);
                if fdot >= 0.15 || is_diving_catch {
                    consider_hand(
                        &mut best_hand,
                        PassContact {
                            kind: PassContactKind::ForearmOrOutstretched,
                            toi,
                            hit_point: pt_ball,
                            normal,
                            facing_dot: fdot,
                        },
                    );
                }
            }
        }

        // 1C. Anatomical forward/upward arm reach from shoulders (for balls in the player's
        // forward sight cone within genuine human arm length — zero reach behind the back
        // and zero standing reach above ~2.30m!).
        let shoulders = geom.chest + Vec3::Y * 0.14;
        let max_reach_y = shoulders.y + geom.shoulder_reach + 0.06;
        let min_reach_y = geom.feet_y + 0.24;
        let max_arm_reach = if is_diving_catch {
            geom.shoulder_reach + 0.26
        } else if is_user {
            geom.shoulder_reach + 0.14
        } else {
            geom.shoulder_reach + 0.10
        };

        if let Some((toi, pt_ball, _, normal)) =
            swept_capsule_entry(seg_a, seg_b, shoulders, shoulders, max_arm_reach)
        {
            // If the pass is heading directly into the player's two-hand palm catch pocket
            // within the next few physics ticks, do NOT prematurely snipe it as an outstretched
            // fingertip contact on the outer reach shell — let it arrive cleanly in their hands!
            let pocket_center = (geom.palm_l + geom.palm_r) * 0.5;
            let seg_vec = seg_b - seg_a;
            let seg_len_sq = seg_vec.length_squared();
            let heading_into_palm_pocket = if seg_len_sq > 1e-6 {
                let t_ray = (pocket_center - seg_a).dot(seg_vec) / seg_len_sq;
                if t_ray > 1.0 && t_ray <= 4.5 {
                    let ray_pt = seg_a + seg_vec * t_ray;
                    ray_pt.distance(pocket_center) <= pocket_r + 0.08
                } else {
                    false
                }
            } else {
                false
            };

            if !heading_into_palm_pocket {
                // Evaluate clean-pocket eligibility at the closest approach along `[seg_a, seg_b]`
                // rather than the outer 0.82m sphere entry point so chest-high passes aren't
                // misclassified as outstretched fingertip reaches!
                let (_, pt_closest, _, _) =
                    closest_points_segments(seg_a, seg_b, shoulders, shoulders);
                let fdot = compute_facing_dot(pt_closest);
                if pt_closest.y >= min_reach_y
                    && pt_closest.y <= max_reach_y
                    && (fdot >= 0.25 || (is_diving_catch && fdot >= 0.0))
                {
                    let horiz_dist =
                        Vec2::new(pt_closest.x - geom.chest.x, pt_closest.z - geom.chest.z).length();
                    let clean_horiz = if is_diving_catch {
                        0.76
                    } else if is_user {
                        0.64
                    } else {
                        0.56
                    };
                    let is_clean_pocket = fdot >= 0.45
                        && horiz_dist <= clean_horiz
                        && pt_closest.y >= geom.chest.y - 0.34
                        && pt_closest.y <= geom.head.y + 0.22;
                    consider_hand(
                        &mut best_hand,
                        PassContact {
                            kind: if is_clean_pocket {
                                PassContactKind::HandsCatchPocket
                            } else {
                                PassContactKind::ForearmOrOutstretched
                            },
                            toi,
                            hit_point: if is_clean_pocket { pt_closest } else { pt_ball },
                            normal,
                            facing_dot: fdot,
                        },
                    );
                }
            }
        }
    }

    // --- 2. SOLID BODY COLLISIONS (Torso, Helmet, Legs — ALWAYS physical, even back-turned or blocked!) ---
    let body_segments = [
        (geom.hips, geom.chest, geom.torso_radius + BALL_EFFECTIVE_RADIUS),
        (geom.head, geom.head, geom.head_radius + BALL_EFFECTIVE_RADIUS),
        (geom.hips, geom.foot_l, geom.leg_radius + BALL_EFFECTIVE_RADIUS),
        (geom.hips, geom.foot_r, geom.leg_radius + BALL_EFFECTIVE_RADIUS),
    ];

    for (b0, b1, hit_r) in body_segments {
        if let Some((toi, pt_ball, _, normal)) = swept_capsule_entry(seg_a, seg_b, b0, b1, hit_r) {
            consider_body(
                &mut best_body,
                PassContact {
                    kind: PassContactKind::BodyPart,
                    toi,
                    hit_point: pt_ball,
                    normal,
                    facing_dot: compute_facing_dot(pt_ball),
                },
            );
        }
    }

    // Hands win if they intercept the ball before (or right as) it reaches the torso!
    match (best_hand, best_body) {
        (Some(h), Some(b)) => {
            if h.toi <= b.toi + 0.08 {
                Some(h)
            } else {
                Some(b)
            }
        }
        (Some(h), None) => Some(h),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

/// True rigid-body collision response for a football striking a player's helmet, pads, back, or legs.
/// Returns `(new_linear_velocity, new_angular_velocity)`.
pub fn resolve_body_ricochet(
    ball_vel: Vec3,
    player_vel: Vec3,
    normal: Vec3,
    restitution: f32,
) -> (Vec3, Vec3) {
    let n = normal.normalize_or_zero();
    if n.length_squared() < 0.01 {
        return (ball_vel * 0.5, Vec3::new(10.0, 6.0, 12.0));
    }
    let v_rel = ball_vel - player_vel;
    let vn = v_rel.dot(n);
    let v_rel_out = if vn < 0.0 {
        let v_norm = n * vn;
        let v_tang = v_rel - v_norm;
        // Reflect normal component with restitution and damp tangential component via pad friction
        v_tang * 0.72 - v_norm * restitution
    } else {
        // Grazing push outward if ball was already separating slightly
        v_rel * 0.78 + n * 1.8
    };
    let out_vel = (v_rel_out + player_vel).clamp_length_max(18.0);
    let spin_axis = n.cross(v_rel).normalize_or_zero();
    let spin_mag = (v_rel.length() * 1.15).clamp(10.0, 26.0);
    let ang_vel = if spin_axis.length_squared() > 0.01 {
        spin_axis * spin_mag
    } else {
        Vec3::new(12.0, 5.0, 9.0)
    };
    (out_vel, ang_vel)
}

/// Directional physics impulse for a hand/forearm swat or fingertip drop/tip.
/// Returns `(new_linear_velocity, new_angular_velocity)`.
pub fn resolve_swat_or_tip(
    ball_vel: Vec3,
    player_vel: Vec3,
    normal: Vec3,
    is_deliberate_swat: bool,
    vertical_bias: f32,
) -> (Vec3, Vec3) {
    let n = normal.normalize_or_zero();
    let n = if n.length_squared() > 0.01 { n } else { Vec3::Y };
    let v_rel = ball_vel - player_vel;

    let out_vel = if is_deliberate_swat {
        // Active defender pass breakup: reflect primarily off the horizontal hand plane so a fast
        // horizontal pass hitting the upper reach hemisphere doesn't convert into a massive upward
        // pop-up when the defender is swatting the ball down to the turf.
        let max_ny = if vertical_bias < 0.0 { 0.0 } else { 0.15 };
        let swat_n = Vec3::new(n.x, n.y.clamp(-0.35, max_ny), n.z).normalize_or_zero();
        let swat_n = if swat_n.length_squared() > 0.01 { swat_n } else { n };
        let swat_vn = v_rel.dot(swat_n);
        let reflected = if swat_vn < 0.0 {
            v_rel - swat_n * (1.35 * swat_vn)
        } else {
            v_rel * 0.55
        };
        let batted = reflected * 0.35 + swat_n * 4.8 + Vec3::Y * vertical_bias + player_vel * 0.25;
        let spd = batted.length().clamp(4.2, 12.5);
        batted.normalize_or_zero() * spd
    } else {
        // Fingertip tip / dropped catch: deflects off hands without an artificial upward trampoline
        let max_ny = if vertical_bias < 0.0 { 0.0 } else { 0.20 };
        let tip_n = Vec3::new(n.x, n.y.clamp(-0.35, max_ny), n.z).normalize_or_zero();
        let tip_n = if tip_n.length_squared() > 0.01 { tip_n } else { n };
        let nudged = ball_vel * 0.42 + tip_n * 2.0 + Vec3::Y * vertical_bias + player_vel * 0.15;
        let spd = nudged.length().clamp(3.2, 12.0);
        nudged.normalize_or_zero() * spd
    };

    let spin_axis = n.cross(ball_vel).normalize_or_zero();
    let spin_mag = (v_rel.length() * 1.25).clamp(12.0, 28.0);
    let ang_vel = if spin_axis.length_squared() > 0.01 {
        spin_axis * spin_mag
    } else {
        Vec3::new(14.0, 7.0, 10.0)
    };
    (out_vel, ang_vel)
}

/// Handles forward-pass catches/deflections, kickoff/punt fielding, and live fumble recoveries!
fn check_catches_kicks_and_fumbles(
    mut commands: Commands,
    phase: Res<State<PlayPhase>>,
    match_state: Res<MatchState>,
    mut stat_tracker: ResMut<LivePlayStatTracker>,
    mut ball_state: ResMut<BallState>,
    mut flight_tracker: ResMut<BallFlightTracker>,
    mut st_live: ResMut<crate::kicking::SpecialTeamsLiveState>,
    mut control: ResMut<ControlState>,
    mut play_dead_writer: MessageWriter<PlayDeadMessage>,
    mut off_writer: MessageWriter<OfficiatingEventMessage>,
    mut ball_query: Query<
        (
            Entity,
            &mut Transform,
            &mut LinearVelocity,
            &mut AngularVelocity,
            &CollidingEntities,
        ),
        With<Football>,
    >,
    mut players: Query<
        (
            Entity,
            &mut FootballPlayer,
            &RagdollBoneMap,
            &Transform,
            &LinearVelocity,
        ),
        Without<Football>,
    >,
    bone_globals: Query<&GlobalTransform, (Without<Football>, Without<FootballPlayer>)>,
    ragdoll_parts: Query<&RagdollPart, (Without<Football>, Without<FootballPlayer>)>,
) {
    if *phase.get() != PlayPhase::LivePlay {
        return;
    }

    let Ok((ball_e, mut ball_tf, mut ball_vel, mut ball_ang_vel, ball_colliding)) =
        ball_query.single_mut()
    else {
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
                .filter(|(_, p, _, _, _)| !p.knocked_down)
                .map(|(e, p, _, tf, _)| {
                    (e, p.team, tf.translation.z, tf.translation.distance(ball_pos))
                })
                .filter(|(_, _, _, d)| *d < 1.30)
                .min_by(|a, b| a.3.total_cmp(&b.3))
                .map(|(e, t, z, _)| (e, t, z))
            {
                commands.entity(ball_e).insert((RigidBody::Kinematic, Sensor));
                ball_vel.0 = Vec3::ZERO;
                ball_ang_vel.0 = Vec3::ZERO;
                flight_tracker.clear();
                *ball_state = BallState::Held(rec_e);
                if let Ok((_, mut rp, _, _, _)) = players.get_mut(rec_e) {
                    rp.turnover_gain_kind = TurnoverGainKind::FumbleRecovery;
                    if rec_team != possession {
                        let own_yd = 100.0 - z_to_offense_yard(rec_z, possession);
                        rp.possession_gain_own_yard = Some(own_yd);
                        rp.exited_own_endzone = own_yd > 0.0;
                    }
                }
                if control.auto_switch_to_receiver && control.controls_team(rec_team) {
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
        ..
    } = *ball_state
    {
        if flight_time < 0.35 {
            return;
        }
        let receiving_team = kicking_team.opponent();

        // Check receiving team player fielding the kick (either cleanly in the air OR scooping up a bouncing/rolling punt!)
        let pickup_reach = if bounced { 1.65 } else { 1.85 };
        if let Some((ret_e, ret_z)) = players
            .iter()
            .filter(|(_, p, _, _, _)| p.team == receiving_team && !p.knocked_down)
            .map(|(e, _, _, tf, _)| {
                let ref_pt = if bounced {
                    Vec3::new(tf.translation.x, tf.translation.y * 0.55, tf.translation.z)
                } else {
                    tf.translation + Vec3::Y * 0.3
                };
                (e, tf.translation.z, ref_pt.distance(ball_pos))
            })
            .filter(|(_, _, d)| *d < pickup_reach)
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(e, z, _)| (e, z))
        {
            commands.entity(ball_e).insert((RigidBody::Kinematic, Sensor));
            ball_vel.0 = Vec3::ZERO;
            ball_ang_vel.0 = Vec3::ZERO;
            flight_tracker.clear();
            *ball_state = BallState::Held(ret_e);
            let own_yd = 100.0 - z_to_offense_yard(ret_z, possession);
            if let Ok((_, mut rp, _, _, _)) = players.get_mut(ret_e) {
                rp.possession_gain_own_yard = Some(own_yd);
                rp.exited_own_endzone = own_yd > 0.0;
                rp.turnover_gain_kind = TurnoverGainKind::None;
            }

            if kind == KickKind::Kickoff && st_live.is_onside_kick {
                st_live.touched_by_receiving = true;
                let off_yd = z_to_offense_yard(ball_pos.z, kicking_team);
                *ball_state = BallState::HeldAfterWhistle(ret_e);
                play_dead_writer.write(PlayDeadMessage {
                    outcome: PlayOutcome::OnsideKickRecovered {
                        recovering_team: receiving_team,
                        offense_yard: off_yd,
                        touched_by_receiving: true,
                    },
                });
                return;
            }

            if !bounced && st_live.fair_catch_signaled {
                *ball_state = BallState::HeldAfterWhistle(ret_e);
                play_dead_writer.write(PlayDeadMessage {
                    outcome: PlayOutcome::FairCatchAt {
                        receiving_offense_yard: own_yd.clamp(1.0, 99.0),
                    },
                });
                return;
            }

            // Hand control to the returner only if Auto-Switch is enabled and user controls the receiving team
            if control.auto_switch_to_receiver && control.controls_team(receiving_team) {
                control.controlled = Some(ret_e);
            }
            return;
        }

        // Onside Kick recovery by Kicking Team (NFL 10-yard rule enforced by rules.rs!)
        if kind == KickKind::Kickoff && st_live.is_onside_kick && (bounced || flight_time > 0.70) {
            if let Some((rec_e, _)) = players
                .iter()
                .filter(|(_, p, _, _, _)| p.team == kicking_team && !p.knocked_down)
                .map(|(e, _, _, tf, _)| {
                    let ref_pt = Vec3::new(tf.translation.x, tf.translation.y * 0.55, tf.translation.z);
                    (e, ref_pt.distance(ball_pos))
                })
                .filter(|(_, d)| *d < 1.55)
                .min_by(|a, b| a.1.total_cmp(&b.1))
            {
                let off_yd = z_to_offense_yard(ball_pos.z, kicking_team);
                commands.entity(ball_e).insert((RigidBody::Kinematic, Sensor));
                ball_vel.0 = Vec3::ZERO;
                ball_ang_vel.0 = Vec3::ZERO;
                flight_tracker.clear();
                *ball_state = BallState::HeldAfterWhistle(rec_e);
                play_dead_writer.write(PlayDeadMessage {
                    outcome: PlayOutcome::OnsideKickRecovered {
                        recovering_team: kicking_team,
                        offense_yard: off_yd,
                        touched_by_receiving: st_live.touched_by_receiving,
                    },
                });
                return;
            }
        }

        // Kicking team downing / stopping a bounced rolling punt right at the spot!
        if kind == KickKind::Punt && bounced && ball_pos.y < 1.95 {
            if players.iter().any(|(_, p, _, tf, _)| {
                let ref_pt = Vec3::new(tf.translation.x, tf.translation.y * 0.55, tf.translation.z);
                p.team == kicking_team && !p.knocked_down && ref_pt.distance(ball_pos) < 1.45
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

    // --- C. FORWARD PASS & BACKWARD LATERAL PHYSICS CONTACT / CATCHES / SWATS ---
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

    let seg_a = flight_tracker.prev_pos.unwrap_or(ball_pos);
    let seg_b = ball_pos;

    // 1. Check Avian3D solid collision with any fallen RagdollPart (already physically bounced by Avian!)
    for &col_e in ball_colliding.iter() {
        if let Ok(rag_part) = ragdoll_parts.get(col_e) {
            let owner = rag_part.owner;
            if (owner == thrower && flight_time < 0.45)
                || flight_tracker.is_on_cooldown(owner)
            {
                continue;
            }
            if let Ok((_, p, _, _, _)) = players.get(owner) {
                let next_impetus = if is_backward_lateral
                    && p.team != thrower_team
                    && !is_in_own_endzone(ball_pos.z, possession)
                {
                    p.team
                } else {
                    impetus_team
                };
                flight_tracker.record_touch(owner, 0.35);
                flight_tracker.prev_pos = Some(ball_pos);
                off_writer.write(OfficiatingEventMessage(PlayEvent::PassTipped));
                *ball_state = BallState::InFlight {
                    thrower,
                    thrower_team,
                    impetus_team: next_impetus,
                    flight_time,
                    tipped: true,
                    is_backward_lateral,
                };
                return;
            }
        }
    }

    // 2. Swept bone-accurate collision against every upright / diving player on the field!
    struct ContactCandidate {
        entity: Entity,
        team: TeamSide,
        catching: f32,
        player_z: f32,
        player_vel: Vec3,
        is_diving_catch: bool,
        contact: PassContact,
    }

    let mut earliest: Option<ContactCandidate> = None;

    for (e, p, bone_map, tf, p_vel) in &players {
        if e == thrower && flight_time < 0.45 {
            continue;
        }
        if flight_tracker.is_on_cooldown(e) {
            continue;
        }

        let recent_diving_catch =
            p.ragdoll_active && !p.touched_by_opponent_for_down && p.fall_timer < 0.25;
        // Fully ragdolled players (past the brief diving-catch handoff) collide physically via Avian RagdollPart!
        if p.ragdoll_active && !recent_diving_catch {
            continue;
        }

        // Fast broadphase AABB reject before building bone capsules
        let mid_seg = (seg_a + seg_b) * 0.5;
        let half_seg_len = (seg_b - seg_a).length() * 0.5;
        if tf.translation.distance(mid_seg) > 2.4 + half_seg_len {
            continue;
        }

        let is_user = control.controlled == Some(e) && !control.ai_takes_over_controlled;
        let is_diving_catch = p.dive_kind == Some(DiveKind::Catch) || recent_diving_catch;
        let eligible_to_catch = is_backward_lateral
            || p.team != thrower_team
            || p.position.is_eligible_receiver();
        let can_use_hands =
            eligible_to_catch && !p.is_engaged_blocking && (!p.knocked_down || recent_diving_catch);

        let geom = PlayerBodyGeometry::from_player(tf, p, bone_map, &bone_globals);
        let Some(contact) =
            evaluate_swept_pass_contact(seg_a, seg_b, &geom, can_use_hands, is_user, is_diving_catch)
        else {
            continue;
        };

        let cand = ContactCandidate {
            entity: e,
            team: p.team,
            catching: p.attributes.catching,
            player_z: tf.translation.z,
            player_vel: p_vel.0,
            is_diving_catch,
            contact,
        };

        if let Some(ref best) = earliest {
            let earlier = cand.contact.toi + 1e-3 < best.contact.toi;
            let tie_prefers_hands = (cand.contact.toi - best.contact.toi).abs() <= 1e-3
                && cand.contact.kind != PassContactKind::BodyPart
                && best.contact.kind == PassContactKind::BodyPart;
            if earlier || tie_prefers_hands {
                earliest = Some(cand);
            }
        } else {
            earliest = Some(cand);
        }
    }

    let Some(hit) = earliest else {
        flight_tracker.prev_pos = Some(ball_pos);
        return;
    };

    let next_impetus_on_deflect = if is_backward_lateral
        && hit.team != thrower_team
        && !is_in_own_endzone(hit.contact.hit_point.z, possession)
    {
        hit.team
    } else {
        impetus_team
    };

    // --- 3A. DIRECT BODY PART HIT (Helmet / Pads / Back / Legs) -> True Rigid-Body Ricochet! ---
    if hit.contact.kind == PassContactKind::BodyPart {
        let already_tipped = flight_tracker.tip_count >= 1;
        let restitution = if already_tipped { 0.18 } else { 0.44 };
        let (mut out_vel, out_ang) =
            resolve_body_ricochet(ball_vel.0, hit.player_vel, hit.contact.normal, restitution);
        if already_tipped {
            // Once already deflected, body contact damps the ball downward to the turf instead of pinballing!
            out_vel.x *= 0.45;
            out_vel.z *= 0.45;
            out_vel.y = out_vel.y.min(-2.2);
        }
        let push_pos = hit.contact.hit_point + hit.contact.normal * 0.06;
        ball_tf.translation = push_pos;
        ball_vel.0 = out_vel;
        ball_ang_vel.0 = out_ang;
        flight_tracker.record_touch(hit.entity, 0.35);
        flight_tracker.prev_pos = Some(push_pos);
        off_writer.write(OfficiatingEventMessage(PlayEvent::PassTipped));
        *ball_state = BallState::InFlight {
            thrower,
            thrower_team,
            impetus_team: next_impetus_on_deflect,
            flight_time,
            tipped: true,
            is_backward_lateral,
        };
        return;
    }

    // --- 3B. HANDS / FOREARM CONTACT -> Catch vs. Deliberate Defender Swat vs. Fingertip Tip ---
    let mut nearby_opponents = 0_usize;
    for (e, p, _, tf, _) in &players {
        if e != hit.entity
            && p.team != hit.team
            && !p.knocked_down
            && tf.translation.distance(hit.contact.hit_point) < 1.05
        {
            nearby_opponents += 1;
        }
    }

    let rel_speed = (ball_vel.0 - hit.player_vel).length();
    let is_defender = hit.team != thrower_team;
    // Defenders only attempt an interception when the ball enters their clean front catch pocket
    // AND they have DB/LB hands; otherwise (outstretched arm, high bat, or DL hands) they swat it!
    let defender_swat_only = is_defender
        && (hit.contact.kind != PassContactKind::HandsCatchPocket
            || hit.contact.facing_dot < 0.50
            || hit.catching < 55.0
            || rel_speed > 27.0);

    let mut rng = rand::rng();
    let caught = if defender_swat_only {
        false
    } else {
        let skill = (hit.catching / 100.0).clamp(0.20, 1.0);
        let base_skill = if is_defender {
            0.28 + skill * 0.50
        } else {
            0.68 + skill * 0.30
        };
        let zone_factor = match hit.contact.kind {
            PassContactKind::HandsCatchPocket => {
                if hit.is_diving_catch {
                    0.84
                } else {
                    1.0
                }
            }
            PassContactKind::ForearmOrOutstretched => {
                if hit.is_diving_catch {
                    0.70
                } else {
                    0.65
                }
            }
            PassContactKind::BodyPart => 0.0,
        };
        let speed_factor = (1.0 - (rel_speed - 22.0).max(0.0) * 0.02).clamp(0.78, 1.0);
        let contest_factor = if nearby_opponents > 0 { 0.78 } else { 1.0 };
        let tipped_factor = if tipped { 0.80 } else { 1.0 };
        let prob =
            (base_skill * zone_factor * speed_factor * contest_factor * tipped_factor).clamp(0.10, 0.97);
        rng.random::<f32>() < prob
    };

    if caught {
        commands.entity(ball_e).insert((RigidBody::Kinematic, Sensor));
        ball_vel.0 = Vec3::ZERO;
        ball_ang_vel.0 = Vec3::ZERO;
        flight_tracker.clear();
        flight_tracker.catch_blend = Some(CatchBlend {
            start_pos: hit.contact.hit_point,
            start_rot: ball_tf.rotation,
            elapsed: 0.0,
            duration: 0.08,
        });
        *ball_state = BallState::Held(hit.entity);

        if hit.team != possession {
            let own_yd = 100.0 - z_to_offense_yard(hit.player_z, possession);
            if let Ok((_, mut cp, _, _, _)) = players.get_mut(hit.entity) {
                cp.possession_gain_own_yard = Some(own_yd);
                cp.exited_own_endzone = own_yd > 0.0;
                cp.turnover_gain_kind = if is_backward_lateral {
                    TurnoverGainKind::FumbleRecovery
                } else {
                    TurnoverGainKind::Interception
                };
                stat_tracker.last_def_carrier = Some(StatPlayerRef::from_player(&cp));
                if !is_backward_lateral {
                    stat_tracker.pass_intercepted = true;
                }
            }
        } else if !is_backward_lateral {
            if let Ok((_, cp, _, _, _)) = players.get(hit.entity) {
                stat_tracker.receiver = Some(StatPlayerRef::from_player(cp));
                stat_tracker.pass_completed = true;
            }
        }
        off_writer.write(OfficiatingEventMessage(PlayEvent::PassEnded));

        if control.auto_switch_to_receiver && control.controls_team(hit.team) {
            control.controlled = Some(hit.entity);
        }
    } else {
        // Prevent hot-potato multi-bobbles:
        // - On the first tip (tip_count == 0), most swats/drops knock the ball downward to the turf,
        //   with an occasional (~20-25%) slight upward pop for a realistic single tip-drill.
        // - On any subsequent touch (tip_count >= 1), ALWAYS knock the ball firmly downward to the
        //   turf so it never juggles repeatedly between players!
        let prior_tips = flight_tracker.tip_count;
        let is_deliberate_swat = is_defender;
        let (out_vel, out_ang) = if prior_tips >= 2 {
            // Already deflected twice: let it drop cleanly straight down to the grass (no re-bounce!)
            let drop_vel = Vec3::new(ball_vel.0.x * 0.25, ball_vel.0.y.min(-4.2), ball_vel.0.z * 0.25);
            (drop_vel, Vec3::new(10.0, 5.0, 8.0))
        } else {
            let vertical_bias = if prior_tips >= 1 {
                // Second deflection always drives straight down toward the turf
                rng.random_range(-4.8..-2.8)
            } else if is_deliberate_swat {
                // Defenders bat passes DOWN to the turf ~82% of the time; ~18% glancing upward tip!
                if rng.random::<f32>() < 0.18 {
                    rng.random_range(0.6..1.8)
                } else {
                    rng.random_range(-3.8..-1.6)
                }
            } else {
                // Dropped passes mostly drop off the hands (~75%); ~25% pop up briefly for a tip-drill
                if rng.random::<f32>() < 0.25 {
                    rng.random_range(1.0..2.2)
                } else {
                    rng.random_range(-2.6..-0.8)
                }
            };
            let (mut v, w) = resolve_swat_or_tip(
                ball_vel.0,
                hit.player_vel,
                hit.contact.normal,
                is_deliberate_swat,
                vertical_bias,
            );
            if prior_tips >= 1 {
                v.x *= 0.45;
                v.z *= 0.45;
                v.y = v.y.min(-3.4);
            }
            (v, w)
        };
        let push_pos = hit.contact.hit_point + hit.contact.normal * 0.05;
        ball_tf.translation = push_pos;
        ball_vel.0 = out_vel;
        ball_ang_vel.0 = out_ang;
        flight_tracker.record_touch(hit.entity, 0.48);
        flight_tracker.prev_pos = Some(push_pos);
        off_writer.write(OfficiatingEventMessage(PlayEvent::PassTipped));
        *ball_state = BallState::InFlight {
            thrower,
            thrower_team,
            impetus_team: next_impetus_on_deflect,
            flight_time,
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
            let outcome = if carrier_p.turnover_gain_kind == TurnoverGainKind::FumbleRecovery {
                PlayOutcome::FumbleRecoveredAt {
                    recovering_team: carrier_p.team,
                    offense_yard,
                }
            } else {
                PlayOutcome::OutOfBoundsAt { offense_yard }
            };
            play_dead_writer.write(PlayDeadMessage { outcome });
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
                outcome: if is_kick_return && carrier_p.turnover_gain_kind == TurnoverGainKind::None {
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
            } else if is_kick_return && carrier_p.turnover_gain_kind == TurnoverGainKind::None {
                PlayOutcome::KickReturnDownAt {
                    receiving_offense_yard: carrier_own_yd.clamp(1.0, 99.0),
                }
            } else if carrier_p.turnover_gain_kind == TurnoverGainKind::FumbleRecovery {
                PlayOutcome::FumbleRecoveredAt {
                    recovering_team: carrier_p.team,
                    offense_yard,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn standing_player_geom(pos_xz: Vec2, feet_y: f32, facing_fwd: Vec3) -> PlayerBodyGeometry {
        let fwd = Vec3::new(facing_fwd.x, 0.0, facing_fwd.z).normalize();
        let right = Vec3::new(-fwd.z, 0.0, fwd.x);
        let base = Vec3::new(pos_xz.x, feet_y, pos_xz.y);
        let hips = base + Vec3::Y * 0.96;
        let chest = base + Vec3::Y * 1.40;
        let head = base + Vec3::Y * 1.74;
        PlayerBodyGeometry {
            hips,
            chest,
            head,
            elbow_l: chest - right * 0.24 + fwd * 0.14,
            palm_l: chest - right * 0.18 + fwd * 0.36 + Vec3::Y * 0.08,
            elbow_r: chest + right * 0.24 + fwd * 0.14,
            palm_r: chest + right * 0.18 + fwd * 0.36 + Vec3::Y * 0.08,
            foot_l: base - right * 0.14 + Vec3::Y * 0.12,
            foot_r: base + right * 0.14 + Vec3::Y * 0.12,
            torso_radius: 0.21,
            head_radius: 0.135,
            leg_radius: 0.095,
            facing_fwd: fwd,
            shoulder_reach: 0.72,
            feet_y,
        }
    }

    #[test]
    fn pass_wide_or_high_over_standing_defender_is_untouched() {
        let defender = standing_player_geom(Vec2::ZERO, 0.0, Vec3::NEG_Z);

        // 1.25m to the right of defender — previously swatted inside the 1.55m bubble, now clean!
        let wide = evaluate_swept_pass_contact(
            Vec3::new(1.25, 1.5, -2.0),
            Vec3::new(1.25, 1.5, 2.0),
            &defender,
            true,
            false,
            false,
        );
        assert!(wide.is_none(), "Pass 1.25m wide must not be magically swatted");

        // 2.65m high over a flat-footed defender — above genuine ~2.30m standing reach!
        let high = evaluate_swept_pass_contact(
            Vec3::new(0.0, 2.65, -2.0),
            Vec3::new(0.0, 2.65, 2.0),
            &defender,
            true,
            false,
            false,
        );
        assert!(high.is_none(), "Pass 2.65m overhead must clear a flat-footed defender");
    }

    #[test]
    fn jumping_defender_reaches_high_pass_that_cleared_standing() {
        // Same defender after a 0.75m physical jump impulse!
        let jumping_def = standing_player_geom(Vec2::ZERO, 0.75, Vec3::NEG_Z);
        let hit = evaluate_swept_pass_contact(
            Vec3::new(0.0, 2.65, -2.0),
            Vec3::new(0.0, 2.65, 2.0),
            &jumping_def,
            true,
            false,
            false,
        )
        .expect("Jumping defender should reach a 2.65m pass");
        assert_ne!(hit.kind, PassContactKind::BodyPart);
    }

    #[test]
    fn back_turned_defender_cannot_hand_catch_behind_back_but_solid_back_still_ricochets() {
        // Defender facing +Z while pass travels past behind them at -Z
        let defender = standing_player_geom(Vec2::ZERO, 0.0, Vec3::Z);

        // Ball passing 0.55m behind their back -> completely untouched!
        let behind_miss = evaluate_swept_pass_contact(
            Vec3::new(-1.0, 1.45, -0.55),
            Vec3::new(1.0, 1.45, -0.55),
            &defender,
            true,
            false,
            false,
        );
        assert!(
            behind_miss.is_none(),
            "Back-turned defender must not swat a ball 0.55m behind their back"
        );

        // Ball flying directly into their back/torso -> physical BodyPart ricochet!
        let back_hit = evaluate_swept_pass_contact(
            Vec3::new(0.0, 1.35, -1.5),
            Vec3::new(0.0, 1.35, 0.0),
            &defender,
            true,
            false,
            false,
        )
        .expect("Ball hitting defender's back should register a physical body hit");
        assert_eq!(back_hit.kind, PassContactKind::BodyPart);
        assert!(back_hit.normal.z < -0.5, "Ricochet normal should point back toward -Z");

        let (out_vel, out_ang) =
            resolve_body_ricochet(Vec3::new(0.0, 0.0, 22.0), Vec3::ZERO, back_hit.normal, 0.48);
        assert!(out_vel.z < 0.0, "Ball hitting solid back must physically bounce back");
        assert!(out_ang.length() >= 10.0, "Body ricochet must impart tumble spin");
    }

    #[test]
    fn engaged_blocker_cannot_use_hands_only_physical_body_deflects() {
        let lineman = standing_player_geom(Vec2::ZERO, 0.0, Vec3::NEG_Z);

        // Ball passing 0.55m in front of an engaged blocker (can_use_hands = false) -> untouched!
        let clear = evaluate_swept_pass_contact(
            Vec3::new(-1.0, 1.50, -0.55),
            Vec3::new(1.0, 1.50, -0.55),
            &lineman,
            false,
            false,
            false,
        );
        assert!(clear.is_none(), "Engaged blocker must not magically grab/swat with hands");

        // Ball hitting their helmet -> physical BodyPart ricochet!
        let helmet_hit = evaluate_swept_pass_contact(
            Vec3::new(0.0, 1.74, -1.0),
            Vec3::new(0.0, 1.74, 1.0),
            &lineman,
            false,
            false,
            false,
        )
        .expect("Ball striking helmet must register BodyPart contact");
        assert_eq!(helmet_hit.kind, PassContactKind::BodyPart);
    }

    #[test]
    fn swept_segment_catches_fast_pass_through_facing_receivers_hands() {
        let wr = standing_player_geom(Vec2::ZERO, 0.0, Vec3::NEG_Z);

        // 28 m/s pass travels ~0.44m in one 64Hz tick, starting well before hands and ending past chest
        let hit = evaluate_swept_pass_contact(
            Vec3::new(0.0, 1.48, -0.90),
            Vec3::new(0.0, 1.48, 0.10),
            &wr,
            true,
            false,
            false,
        )
        .expect("Swept pass through facing receiver's hands must connect without tunneling");
        assert_eq!(
            hit.kind,
            PassContactKind::HandsCatchPocket,
            "Hands in front of chest must intercept before the torso capsule"
        );
    }

    #[test]
    fn over_the_shoulder_pass_dropping_into_front_hands_is_caught() {
        // WR running downfield toward +Z while deep pass drops over their shoulder into front hands
        let wr = standing_player_geom(Vec2::ZERO, 0.0, Vec3::Z);
        let hit = evaluate_swept_pass_contact(
            Vec3::new(0.0, 2.05, 0.10),
            Vec3::new(0.0, 1.48, 0.42),
            &wr,
            true,
            false,
            false,
        )
        .expect("Over-the-shoulder pass dropping into WR's front hands must be catchable");
        assert_ne!(hit.kind, PassContactKind::BodyPart);
    }

    #[test]
    fn deliberate_swat_deflects_along_contact_normal_with_spin() {
        let incoming = Vec3::new(0.0, -1.0, 20.0);
        let normal = Vec3::new(1.0, 0.2, -0.3).normalize();
        let (out_v, out_w) = resolve_swat_or_tip(incoming, Vec3::ZERO, normal, true, 0.0);
        assert!(
            out_v.x > 2.5,
            "Swat from left-side hand normal (+X) should bat the ball outward toward +X, got {:?}",
            out_v
        );
        assert!(out_w.length() >= 12.0, "Swat must impart realistic end-over-end spin");
    }

    #[test]
    fn approaching_chest_pass_waits_for_clean_hands_pocket_across_64hz_ticks() {
        let wr = standing_player_geom(Vec2::ZERO, 0.0, Vec3::NEG_Z);
        // Simulate a 22 m/s pass moving +0.34m/tick along +Z straight into the facing WR's hands
        let mut z = -1.50_f32;
        let step = 0.34_f32;
        let mut first_hit: Option<PassContact> = None;
        for _ in 0..8 {
            let next_z = z + step;
            if let Some(hit) = evaluate_swept_pass_contact(
                Vec3::new(0.0, 1.48, z),
                Vec3::new(0.0, 1.48, next_z),
                &wr,
                true,
                false,
                false,
            ) {
                first_hit = Some(hit);
                break;
            }
            z = next_z;
        }
        let hit = first_hit.expect("Chest-high pass must connect with the receiver");
        assert_eq!(
            hit.kind,
            PassContactKind::HandsCatchPocket,
            "Outer shoulder reach must NOT prematurely snipe an incoming chest pass as ForearmOrOutstretched"
        );
    }

    #[test]
    fn ball_flight_tracker_keeps_per_entity_cooldowns_to_prevent_ping_pong() {
        let mut world = World::new();
        let wr = world.spawn_empty().id();
        let db = world.spawn_empty().id();

        let mut tracker = BallFlightTracker::default();
        tracker.reset_for_flight(Vec3::ZERO);

        tracker.record_touch(wr, 0.48);
        assert!(tracker.is_on_cooldown(wr));
        assert!(!tracker.is_on_cooldown(db));
        assert_eq!(tracker.tip_count, 1);

        // Second player touching the ball 1 tick later must NOT clear the first player's cooldown!
        tracker.tick_cooldowns(1.0 / 64.0);
        tracker.record_touch(db, 0.48);
        assert!(
            tracker.is_on_cooldown(wr),
            "Player B touching the ball must not erase Player A's touch cooldown"
        );
        assert!(tracker.is_on_cooldown(db));
        assert_eq!(tracker.tip_count, 2);

        // After cooldown expires, both clear cleanly
        tracker.tick_cooldowns(0.50);
        assert!(!tracker.is_on_cooldown(wr));
        assert!(!tracker.is_on_cooldown(db));
    }

    #[test]
    fn downward_swat_and_drop_drive_ball_toward_turf_instead_of_floating() {
        let incoming = Vec3::new(0.0, -0.5, 18.0);
        let normal = Vec3::new(0.2, 0.4, -0.9).normalize();

        let (swat_v, _) = resolve_swat_or_tip(incoming, Vec3::ZERO, normal, true, -3.0);
        assert!(
            swat_v.y < -1.0,
            "Downward defender swat should drive the ball toward the grass, got {:?}",
            swat_v
        );

        let (drop_v, _) = resolve_swat_or_tip(incoming, Vec3::ZERO, normal, false, -2.0);
        assert!(
            drop_v.y < -0.5,
            "Standard dropped pass should fall off hands toward turf without an upward trampoline, got {:?}",
            drop_v
        );
    }
}
