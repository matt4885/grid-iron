use avian3d::prelude::*;
use bevy::prelude::*;
use gridiron_core::TeamSide;

use crate::ball::{BallState, Football};
use crate::field::MatchState;
use crate::player::ragdoll::ActivateRagdollMessage;
use crate::player::{
    angle_diff, horizontal_dir_to_yaw, is_qb_pocket_mode, DiveKind, FootballPlayer,
    HuddleBreakTarget, PlayPhase, PlayerControlIntent,
};

/// Physics-driven locomotion in `FixedUpdate` using Avian3D `Forces`,
/// including low airborne `Catch` / `Tackle` / `Yardage` dive arcs that hand off cleanly
/// into articulated ragdolls so players physically hit & skid across the turf.
pub fn apply_player_locomotion(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    match_state: Option<Res<MatchState>>,
    ball_state: Option<Res<BallState>>,
    ball_q: Query<&Transform, (With<Football>, Without<FootballPlayer>)>,
    mut ragdoll_writer: MessageWriter<ActivateRagdollMessage>,
    mut query: Query<(
        Entity,
        &mut FootballPlayer,
        &mut PlayerControlIntent,
        &mut Transform,
        Forces,
        Option<&mut HuddleBreakTarget>,
    )>,
) {
    let dt = time.delta_secs();
    let cur_phase = *phase.get();
    let is_live = cur_phase == PlayPhase::LivePlay;
    let (possession, los_yd) = match_state
        .as_deref()
        .map(|ms| (ms.rules.possession, ms.rules.line_of_scrimmage_yd))
        .unwrap_or((TeamSide::Home, 25.0));
    let carrier_entity = ball_state.as_deref().and_then(|bs| match *bs {
        BallState::Held(e) => Some(e),
        _ => None,
    });
    let ball_pos = ball_q.single().map_or(Vec3::ZERO, |tf| tf.translation);

    // Snapshot upright player positions during PlayDead so entangled blockers naturally step back & relax!
    let dead_positions: Vec<(Entity, TeamSide, Vec3)> = if cur_phase == PlayPhase::PlayDead {
        query
            .iter()
            .filter(|(_, p, _, _, _, _)| !p.ragdoll_active && !p.knocked_down)
            .map(|(e, p, _, tf, _, _)| (e, p.team, tf.translation))
            .collect()
    } else {
        Vec::new()
    };

    for (entity, mut player, mut intent, mut tf, mut forces, break_target_opt) in &mut query {
        player.action_cooldown = (player.action_cooldown - dt).max(0.0);
        player.jump_timer = (player.jump_timer - dt).max(0.0);
        player.stagger_timer = (player.stagger_timer - dt).max(0.0);
        player.shed_timer = (player.shed_timer - dt).max(0.0);
        player.rush_move_timer = (player.rush_move_timer - dt).max(0.0);
        player.kick_anim_timer = (player.kick_anim_timer - dt).max(0.0);
        player.throw_release_timer = (player.throw_release_timer - dt).max(0.0);
        player.getup_timer = (player.getup_timer - dt).max(0.0);

        if matches!(
            cur_phase,
            PlayPhase::PlayCall | PlayPhase::PreSnap | PlayPhase::MatchSetup
        ) {
            player.dive_kind = None;
            player.dive_timer = 0.0;
            player.ai_throw_windup_timer = 0.0;
            player.ai_pending_throw_vel = None;
            if cur_phase == PlayPhase::PlayCall {
                forces.linear_velocity_mut().x *= 0.35;
                forces.linear_velocity_mut().z *= 0.35;
            } else if cur_phase == PlayPhase::PreSnap && !player.ragdoll_active {
                if let Some(mut bt) = break_target_opt {
                    if !bt.arrived {
                        bt.elapsed += dt;
                        let to_dest =
                            Vec3::new(bt.dest.x - tf.translation.x, 0.0, bt.dest.z - tf.translation.z);
                        let dist = to_dest.length();

                        if bt.user_controlled {
                            // Human player walks/jogs freely to their formation spot with WASD!
                            let move_in = Vec3::new(intent.move_dir.x, 0.0, intent.move_dir.z);
                            let move_mag = move_in.length().min(1.0);
                            if move_mag > 0.01 {
                                let walk_speed = if intent.sprint { 6.8 } else { 4.8 };
                                let dir = move_in / move_in.length();
                                let desired = dir * (walk_speed * move_mag);
                                let cur = forces.linear_velocity();
                                forces.linear_velocity_mut().x = cur.x * 0.45 + desired.x * 0.55;
                                forces.linear_velocity_mut().z = cur.z * 0.45 + desired.z * 0.55;
                                let yaw_t = horizontal_dir_to_yaw(dir);
                                let diff = angle_diff(player.facing_yaw, yaw_t);
                                player.facing_yaw += diff.clamp(-11.0 * dt, 11.0 * dt);
                                tf.rotation = Quat::from_rotation_y(player.facing_yaw);
                            } else {
                                forces.linear_velocity_mut().x *= 0.55;
                                forces.linear_velocity_mut().z *= 0.55;
                                let look = Vec3::new(intent.look_dir.x, 0.0, intent.look_dir.z)
                                    .normalize_or_zero();
                                if look.length_squared() > 0.01 {
                                    let yaw_t = horizontal_dir_to_yaw(look);
                                    let diff = angle_diff(player.facing_yaw, yaw_t);
                                    player.facing_yaw += diff.clamp(-9.0 * dt, 9.0 * dt);
                                    tf.rotation = Quat::from_rotation_y(player.facing_yaw);
                                }
                            }
                            if dist <= 0.85 {
                                bt.arrived = true;
                                intent.move_dir = Vec3::ZERO;
                                intent.sprint = false;
                                forces.linear_velocity_mut().x = 0.0;
                                forces.linear_velocity_mut().z = 0.0;
                            }
                        } else if bt.elapsed < bt.start_delay {
                            forces.linear_velocity_mut().x *= 0.5;
                            forces.linear_velocity_mut().z *= 0.5;
                            if dist > 0.1 {
                                let yaw_t = horizontal_dir_to_yaw(to_dest / dist);
                                let diff = angle_diff(player.facing_yaw, yaw_t);
                                player.facing_yaw += diff.clamp(-9.0 * dt, 9.0 * dt);
                                tf.rotation = Quat::from_rotation_y(player.facing_yaw);
                            }
                        } else if dist <= 0.22 {
                            tf.translation.x = bt.dest.x;
                            tf.translation.z = bt.dest.z;
                            forces.linear_velocity_mut().x = 0.0;
                            forces.linear_velocity_mut().z = 0.0;
                            let diff = angle_diff(player.facing_yaw, bt.final_yaw);
                            if diff.abs() <= 0.08 {
                                player.facing_yaw = bt.final_yaw;
                                bt.arrived = true;
                            } else {
                                player.facing_yaw += diff.clamp(-12.5 * dt, 12.5 * dt);
                            }
                            tf.rotation = Quat::from_rotation_y(player.facing_yaw);
                        } else {
                            let dir = to_dest / dist;
                            let ease_spd = bt.jog_speed * (dist / 1.15).clamp(0.42, 1.0);
                            let desired = dir * ease_spd;
                            let cur = forces.linear_velocity();
                            forces.linear_velocity_mut().x = cur.x * 0.45 + desired.x * 0.55;
                            forces.linear_velocity_mut().z = cur.z * 0.45 + desired.z * 0.55;
                            let yaw_t = horizontal_dir_to_yaw(dir);
                            let diff = angle_diff(player.facing_yaw, yaw_t);
                            player.facing_yaw += diff.clamp(-11.0 * dt, 11.0 * dt);
                            tf.rotation = Quat::from_rotation_y(player.facing_yaw);
                        }
                    } else {
                        forces.linear_velocity_mut().x *= 0.5;
                        forces.linear_velocity_mut().z *= 0.5;
                    }
                } else if player.team != possession {
                    let move_in = Vec3::new(intent.move_dir.x, 0.0, intent.move_dir.z);
                    let move_mag = move_in.length().min(1.0);
                    if move_mag > 0.01 {
                        let shift_speed = if intent.sprint { 6.8 } else { 4.8 };
                        let dir = move_in / move_in.length();
                        let desired = dir * (shift_speed * move_mag);
                        let cur = forces.linear_velocity();
                        forces.linear_velocity_mut().x = cur.x * 0.45 + desired.x * 0.55;
                        forces.linear_velocity_mut().z = cur.z * 0.45 + desired.z * 0.55;
                    } else {
                        forces.linear_velocity_mut().x *= 0.55;
                        forces.linear_velocity_mut().z *= 0.55;
                    }
                } else {
                    forces.linear_velocity_mut().x *= 0.55;
                    forces.linear_velocity_mut().z *= 0.55;
                }
            }
            intent.action_shove_or_tackle = false;
            intent.action_dive = false;
            intent.action_jump = false;
            intent.requested_dive_kind = None;
            continue;
        }

        if player.knocked_down || player.ragdoll_active {
            player.dive_kind = None;
            player.ai_throw_windup_timer = 0.0;
            player.ai_pending_throw_vel = None;
            intent.action_shove_or_tackle = false;
            intent.action_dive = false;
            intent.action_jump = false;
            intent.requested_dive_kind = None;
            continue;
        }

        // Active dive arc: runs in BOTH LivePlay AND PlayDead so players mid-dive when the
        // whistle blows never freeze hovering above the turf — they hand off immediately to
        // articulated ragdoll physics and drop onto the grass!
        if let Some(dk) = player.dive_kind {
            player.dive_timer += dt;
            let cur_v = forces.linear_velocity();
            let max_air_time = match dk {
                DiveKind::Catch => 0.22,
                DiveKind::Yardage => 0.16,
                DiveKind::Tackle => 0.14,
            };
            let handoff_now = !is_live
                || player.dive_timer >= max_air_time
                || (player.dive_timer >= 0.09 && cur_v.y <= -0.35);
            if handoff_now {
                player.dive_kind = None;
                ragdoll_writer.write(ActivateRagdollMessage {
                    player: entity,
                    initial_vel: Vec3::new(cur_v.x * 0.90, cur_v.y.min(-2.2), cur_v.z * 0.90),
                    impact: None,
                    touched_by_opponent: false, // Untouched dive! NFL Rule 7 allows GetUp if not touched!
                });
            }
            intent.action_shove_or_tackle = false;
            intent.action_dive = false;
            intent.action_jump = false;
            intent.requested_dive_kind = None;
            continue;
        }

        if !is_live {
            // PlayDead post-whistle relaxation: players release contact, gently step back if nose-to-nose
            // with an opponent, decelerate to a relaxed stance, and turn to look at the ball/play!
            let mut step_away = Vec3::ZERO;
            for &(other_e, other_team, other_pos) in &dead_positions {
                if other_e != entity && other_team != player.team {
                    let away = Vec3::new(tf.translation.x - other_pos.x, 0.0, tf.translation.z - other_pos.z);
                    let d = away.length();
                    if d < 1.55 && d > 0.05 {
                        step_away += (away / d) * ((1.55 - d) / 1.55);
                    }
                }
            }
            if step_away.length_squared() > 0.02 {
                let relax_vel = step_away.normalize() * 1.45;
                let cur = forces.linear_velocity();
                forces.linear_velocity_mut().x = cur.x * 0.72 + relax_vel.x * 0.28;
                forces.linear_velocity_mut().z = cur.z * 0.72 + relax_vel.z * 0.28;
            } else {
                forces.linear_velocity_mut().x *= 0.84;
                forces.linear_velocity_mut().z *= 0.84;
            }
            let to_ball = Vec3::new(ball_pos.x - tf.translation.x, 0.0, ball_pos.z - tf.translation.z)
                .normalize_or_zero();
            if to_ball.length_squared() > 0.01 {
                let target_yaw = horizontal_dir_to_yaw(to_ball);
                let diff = angle_diff(player.facing_yaw, target_yaw);
                player.facing_yaw += diff.clamp(-4.5 * dt, 4.5 * dt);
                tf.rotation = Quat::from_rotation_y(player.facing_yaw);
            }
            intent.action_shove_or_tackle = false;
            intent.action_dive = false;
            intent.action_jump = false;
            intent.requested_dive_kind = None;
            continue;
        }

        // Briefly planted while playing GetUp animation after recovering from an untouched dive or pancake
        if player.getup_timer > 0.0 {
            forces.linear_velocity_mut().x *= 0.78;
            forces.linear_velocity_mut().z *= 0.78;
            intent.action_dive = false;
            intent.action_jump = false;
            intent.requested_dive_kind = None;
            continue;
        }

        let move_in = Vec3::new(intent.move_dir.x, 0.0, intent.move_dir.z);
        let move_mag = move_in.length().min(1.0);
        let move_dir = if move_mag > 0.01 {
            move_in / move_in.length()
        } else {
            Vec3::ZERO
        };

        let is_sprinting = intent.sprint && move_mag > 0.35 && player.stamina > 0.05;
        if is_sprinting {
            player.stamina = (player.stamina - dt * 0.14).max(0.0);
        } else {
            player.stamina = (player.stamina + dt * 0.12).min(1.0);
        }

        let attrs = player.attributes;
        let cur_vel = forces.linear_velocity();
        let cur_horiz = Vec3::new(cur_vel.x, 0.0, cur_vel.z);
        let in_qb_pocket = is_qb_pocket_mode(
            &player,
            tf.translation.z,
            possession,
            los_yd,
            carrier_entity == Some(entity),
            is_sprinting,
            cur_horiz.length(),
        );

        let speed_mult = if is_sprinting {
            1.0
        } else if in_qb_pocket {
            0.58 // Crisp, controlled pocket climb/slide/dropback pace (Shift breaks into full scramble!)
        } else {
            0.74
        };
        let stance_mult = if intent.low_pad_stance { 0.72 } else { 1.0 };
        let stagger_mult = if player.stagger_timer > 0.0 { 0.55 } else { 1.0 };
        let target_speed = attrs.max_speed_mps * speed_mult * stance_mult * stagger_mult * move_mag;
        let desired_vel = move_dir * target_speed;

        let vel_err = desired_vel - cur_horiz;

        let agility_factor = (0.75 + (attrs.agility / 100.0) * 0.55)
            * if in_qb_pocket { 1.25 } else { 1.0 };
        let max_accel = attrs.acceleration_mps2 * agility_factor * stagger_mult;
        let response_time = if in_qb_pocket { 0.11 } else { 0.16 };
        let raw_accel = vel_err / response_time;
        let clamped_accel = raw_accel.clamp_length_max(max_accel);

        let mass = attrs.mass_kg;
        forces.apply_force(clamped_accel * mass);

        // Athletic vertical jump for high-point catches & pass bats (real Avian3D gravity arc!)
        let standing_center_y = 1.88 * player.build_scale.y * 0.5;
        let is_grounded = tf.translation.y <= standing_center_y + 0.14 && cur_vel.y.abs() < 1.35;
        if intent.action_jump && is_grounded && player.action_cooldown <= 0.0 {
            let jump_vy = (3.45 + (attrs.agility / 100.0) * 1.15).clamp(3.6, 4.65);
            let boost_up = (jump_vy - cur_vel.y.max(0.0)).max(2.6);
            forces.apply_linear_impulse(Vec3::Y * (boost_up * mass));
            player.jump_timer = 0.65;
            player.action_cooldown = 0.85;
            intent.action_dive = false;
        }
        intent.action_jump = false;

        // Launch low, athletic horizontal Dive (`Catch`, `Tackle`, or `Yardage`)!
        if intent.action_dive && player.action_cooldown <= 0.0 {
            let dive_dir = if move_mag > 0.1 {
                move_dir
            } else {
                Vec3::new(-player.facing_yaw.sin(), 0.0, -player.facing_yaw.cos())
            };
            let dk = intent.requested_dive_kind.unwrap_or(DiveKind::Tackle);
            let (boost, up_vel) = match dk {
                DiveKind::Catch => (4.2, 1.15),
                DiveKind::Tackle => (3.6, 0.45),
                DiveKind::Yardage => (3.4, 0.55),
            };
            let impulse = (dive_dir * boost + Vec3::Y * up_vel) * mass;
            forces.apply_linear_impulse(impulse);
            player.dive_kind = Some(dk);
            player.dive_timer = 0.0;
            player.action_cooldown = 1.65;
            player.facing_yaw = horizontal_dir_to_yaw(dive_dir);
            tf.rotation = Quat::from_rotation_y(player.facing_yaw);
        }
        intent.action_dive = false;
        intent.requested_dive_kind = None;

        let desired_face = if player.is_engaged_blocking && player.engaged_face_dir.length_squared() > 0.01 {
            player.engaged_face_dir.normalize_or_zero()
        } else if intent.look_dir.length_squared() > 0.01 {
            Vec3::new(intent.look_dir.x, 0.0, intent.look_dir.z).normalize_or_zero()
        } else if move_mag > 0.1 {
            move_dir
        } else {
            Vec3::ZERO
        };

        if desired_face.length_squared() > 0.01 {
            let target_yaw = horizontal_dir_to_yaw(desired_face);
            let turn_rate = (7.5 + (attrs.agility / 100.0) * 5.0) * dt;
            let diff = angle_diff(player.facing_yaw, target_yaw);
            player.facing_yaw += diff.clamp(-turn_rate, turn_rate);
            tf.rotation = Quat::from_rotation_y(player.facing_yaw);
        }
    }
}
