use avian3d::prelude::*;
use bevy::prelude::*;
use gridiron_core::{PlayAssignment, TeamSide};

use crate::audio::AudioEngine;
use crate::ball::{BallState, Football};
use crate::field::MatchState;
use crate::kicking::KickMeterState;
use crate::player::ragdoll::ActivateRagdollMessage;
use crate::player::{
    angle_diff, horizontal_dir_to_yaw, is_qb_pocket_mode, DiveKind, FootballPlayer,
    HuddleBreakTarget, PlayPhase, PlayerControlIntent, SkillMoveKind, TrenchActionKind,
};

/// Updates sprint stamina with true 0% depletion, brief regen delay, and exhaustion hysteresis
/// so the stamina bar cleanly reaches 0% instead of oscillating/sticking at 5%.
pub fn update_player_stamina(
    stamina: &mut f32,
    exhausted: &mut bool,
    regen_delay: &mut f32,
    wants_sprint: bool,
    dt: f32,
) -> bool {
    const EXHAUST_RECOVERY_THRESHOLD: f32 = 0.22;
    const SPRINT_DRAIN_PER_SEC: f32 = 0.16;
    const REGEN_IDLE_PER_SEC: f32 = 0.22;
    const REGEN_HOLDING_SPRINT_PER_SEC: f32 = 0.08;

    let is_sprinting = wants_sprint && !*exhausted && *stamina > 0.0;
    if is_sprinting {
        *stamina = (*stamina - dt * SPRINT_DRAIN_PER_SEC).max(0.0);
        *regen_delay = 0.50;
        if *stamina <= 0.0 {
            *stamina = 0.0;
            *exhausted = true;
            *regen_delay = 0.85;
        }
    } else if *regen_delay > 0.0 {
        *regen_delay = (*regen_delay - dt).max(0.0);
    } else {
        let rate = if wants_sprint {
            REGEN_HOLDING_SPRINT_PER_SEC
        } else {
            REGEN_IDLE_PER_SEC
        };
        *stamina = (*stamina + dt * rate).min(1.0);
        if *exhausted && *stamina >= EXHAUST_RECOVERY_THRESHOLD {
            *exhausted = false;
        }
    }
    is_sprinting
}

/// Computes authentic NFL horizontal locomotion acceleration (m/s^2) using a biomechanical
/// horizontal force-velocity profile:
/// - Forward acceleration follows `a(v) = A_0 * (1 - v / v_target)`, matching NFL Next Gen Stats
///   1-second burst speeds (~8.8–10.5 mph for WRs) and 2.5–3.2s buildup to top speed in pads.
/// - Eccentric cleat braking and agility-scaled lateral cut traction give crisp stops and authentic
///   momentum through sharp route breaks.
/// - Backpedaling and lateral strafing run at realistic fractions of forward sprint velocity.
pub fn compute_locomotion_accel(
    cur_horiz: Vec3,
    move_dir: Vec3,
    move_mag: f32,
    facing_dir: Vec3,
    attrs: &gridiron_core::PlayerAttributes,
    is_sprinting: bool,
    in_qb_pocket: bool,
    low_pad_stance: bool,
    staggered: bool,
    is_pass_pro_kickslide: bool,
    dt: f32,
) -> Vec3 {
    const CAPSULE_LINEAR_DAMPING: f32 = 0.05;
    let step_dt = dt.max(1.0 / 120.0);
    let stagger_mult = if staggered { 0.55 } else { 1.0 };
    let agility_norm = (attrs.agility / 100.0).clamp(0.40, 1.0);
    let base_a0 = attrs.acceleration_mps2
        * stagger_mult
        * if low_pad_stance { 0.88 } else { 1.0 }
        * if in_qb_pocket { 1.30 } else { 1.0 };

    if move_mag <= 0.01 || move_dir.length_squared() <= 1e-4 {
        let max_brake = base_a0 * (1.25 + 0.35 * agility_norm);
        return (-cur_horiz / step_dt).clamp_length_max(max_brake);
    }

    let speed_mult = if is_sprinting {
        1.0
    } else if in_qb_pocket {
        0.58 // Crisp, controlled pocket climb/slide/dropback pace (Shift breaks into full scramble!)
    } else {
        0.74
    };
    let stance_mult = if low_pad_stance { 0.72 } else { 1.0 };
    let dir_mult = if in_qb_pocket {
        1.0
    } else {
        let align = move_dir.dot(facing_dir).clamp(-1.0, 1.0);
        let back_floor = if is_pass_pro_kickslide { 0.78 } else { 0.68 };
        if align >= 0.30 {
            1.0
        } else if align >= -0.45 {
            let u = (align + 0.45) / 0.75;
            back_floor + (1.0 - back_floor) * u
        } else {
            back_floor
        }
    };

    let target_speed = attrs.max_speed_mps * speed_mult * stance_mult * stagger_mult * dir_mult * move_mag;

    let v_along = cur_horiz.dot(move_dir);
    let v_perp = cur_horiz - move_dir * v_along;
    let perp_speed = v_perp.length();

    // Lateral traction kills perpendicular drift during cuts/turns (scaled by player Agility).
    let cut_traction = base_a0 * (1.05 + 0.45 * agility_norm);
    let a_perp = (-v_perp / step_dt).clamp_length_max(cut_traction);

    // Longitudinal acceleration: eccentric braking if reversing, curved NFL drive-phase force-velocity
    // profile `(1 - v/v_target)^1.45` for an explosive initial spark that tapers smoothly into top speed.
    let a_along = if v_along < 0.0 {
        let reverse_brake = base_a0 * (1.20 + 0.35 * agility_norm);
        ((target_speed - v_along) / step_dt).min(reverse_brake)
    } else if v_along < target_speed {
        let frac = (v_along / target_speed.max(0.5)).clamp(0.0, 1.0);
        // Cleat friction-circle sharing: heavy lateral plant briefly reduces forward drive.
        let cut_share = 1.0 - (perp_speed / 8.0).clamp(0.0, 0.38);
        let fv_accel = base_a0 * (1.0 - frac).powf(1.45) * cut_share + CAPSULE_LINEAR_DAMPING * v_along;
        let needed = (target_speed - v_along) / step_dt + CAPSULE_LINEAR_DAMPING * v_along;
        fv_accel.min(needed)
    } else {
        let decel = base_a0 * 1.15;
        ((target_speed - v_along) / step_dt).max(-decel)
    };

    move_dir * a_along + a_perp
}

/// Physics-driven locomotion in `FixedUpdate` using Avian3D `Forces`,
/// including low airborne `Catch` / `Tackle` / `Yardage` dive arcs that hand off cleanly
/// into articulated ragdolls so players physically hit & skid across the turf.
pub fn apply_player_locomotion(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    match_state: Option<Res<MatchState>>,
    ball_state: Option<Res<BallState>>,
    kick_meter: Option<Res<KickMeterState>>,
    ball_q: Query<&Transform, (With<Football>, Without<FootballPlayer>)>,
    mut audio: Option<ResMut<AudioEngine>>,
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
    let pending_kick_kind = kick_meter
        .as_deref()
        .and_then(|km| km.pending_kick.as_ref().map(|pk| pk.kind));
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
        player.trench_impact_timer = (player.trench_impact_timer - dt).max(0.0);
        if player.trench_action_timer > 0.0 {
            player.trench_action_timer = (player.trench_action_timer - dt).max(0.0);
            if player.trench_action_timer <= 0.0
                && matches!(
                    player.trench_action,
                    TrenchActionKind::OlPassPunch
                        | TrenchActionKind::DlSwimLeft
                        | TrenchActionKind::DlSwimRight
                        | TrenchActionKind::DlRipLeft
                        | TrenchActionKind::DlRipRight
                        | TrenchActionKind::DlSpinMove
                        | TrenchActionKind::Staggered
                )
            {
                player.trench_action = TrenchActionKind::None;
            }
        }
        player.kick_anim_timer = (player.kick_anim_timer - dt).max(0.0);
        player.throw_release_timer = (player.throw_release_timer - dt).max(0.0);
        player.getup_timer = (player.getup_timer - dt).max(0.0);
        player.evasion_window = (player.evasion_window - dt).max(0.0);
        player.handoff_grace_timer = (player.handoff_grace_timer - dt).max(0.0);
        if player.skill_move_timer > 0.0 {
            player.skill_move_timer = (player.skill_move_timer - dt).max(0.0);
            if player.skill_move_timer <= 0.0 {
                // If finishing a QB slide, drop cleanly onto turf as down-by-contact (fumble-proof!)
                if player.qb_slide_active {
                    player.qb_slide_active = false;
                    player.knocked_down = true;
                    player.touched_by_opponent_for_down = true;
                }
                player.active_skill_move = None;
            }
        }

        if matches!(
            cur_phase,
            PlayPhase::PlayCall | PlayPhase::PreSnap | PlayPhase::MatchSetup | PlayPhase::SeasonHub
        ) {
            player.stamina = (player.stamina + dt * 0.35).min(1.0);
            if player.stamina >= 0.22 {
                player.stamina_exhausted = false;
            }
            player.stamina_regen_delay = 0.0;
            player.dive_kind = None;
            player.dive_timer = 0.0;
            player.active_skill_move = None;
            player.skill_move_timer = 0.0;
            player.evasion_window = 0.0;
            player.handoff_grace_timer = 0.0;
            player.qb_slide_active = false;
            player.trench_action = TrenchActionKind::None;
            player.trench_action_timer = 0.0;
            player.trench_engage_time = 0.0;
            player.trench_leverage = 0.0;
            player.trench_impact_timer = 0.0;
            player.trench_partner = None;
            player.snap_reaction_timer = 0.0;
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
                } else if player.team == possession
                    && pending_kick_kind.is_some_and(|kk| {
                        matches!(player.assignment, PlayAssignment::Kicker { .. })
                            || (kk == crate::kicking::KickKind::Kickoff
                                && matches!(player.assignment, PlayAssignment::KickCoverage { .. }))
                    })
                {
                    // Kicker (and kickoff coverage wall) are executing their live pre-impact run-up approach!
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

        // During a live FG/PAT/Punt snap-hold-kick operation, `advance_pending_kick_approach`
        // directly drives the Kicker's angled run-up and keeps the Holder planted on the spot
        // while the OL pass-blocks and Defense rushes off the snap!
        if pending_kick_kind.is_some() && player.team == possession {
            if matches!(player.assignment, PlayAssignment::Kicker { .. }) {
                intent.action_dive = false;
                intent.action_jump = false;
                intent.requested_dive_kind = None;
                continue;
            }
            if matches!(player.assignment, PlayAssignment::Holder) {
                forces.linear_velocity_mut().x *= 0.25;
                forces.linear_velocity_mut().z *= 0.25;
                intent.action_dive = false;
                intent.action_jump = false;
                intent.requested_dive_kind = None;
                continue;
            }
        }

        let move_in = Vec3::new(intent.move_dir.x, 0.0, intent.move_dir.z);
        let move_mag = move_in.length().min(1.0);
        let move_dir = if move_mag > 0.01 {
            move_in / move_in.length()
        } else {
            Vec3::ZERO
        };

        let wants_sprint = intent.sprint && move_mag > 0.35;
        let is_sprinting = {
            let p = &mut *player;
            update_player_stamina(
                &mut p.stamina,
                &mut p.stamina_exhausted,
                &mut p.stamina_regen_delay,
                wants_sprint,
                dt,
            )
        };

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

        let facing_dir = Vec3::new(-player.facing_yaw.sin(), 0.0, -player.facing_yaw.cos());
        let is_pass_pro_kickslide =
            matches!(player.assignment, PlayAssignment::PassBlock { .. });
        let clamped_accel = compute_locomotion_accel(
            cur_horiz,
            move_dir,
            move_mag,
            facing_dir,
            &attrs,
            is_sprinting,
            in_qb_pocket,
            intent.low_pad_stance,
            player.stagger_timer > 0.0,
            is_pass_pro_kickslide,
            dt,
        );

        let mass = attrs.mass_kg;
        forces.apply_force(clamped_accel * mass);

        // Execute Ball-Carrier, Open-Field Defender & Trench Pass-Rush Skill Moves!
        if let Some(sk) = intent.requested_skill_move.take() {
            if player.action_cooldown <= 0.0 && !player.knocked_down && !player.ragdoll_active {
                if let Some(ref mut aud) = audio {
                    aud.play_skill_whoosh();
                }
                let fwd_dir = if move_mag > 0.1 {
                    move_dir
                } else {
                    Vec3::new(-player.facing_yaw.sin(), 0.0, -player.facing_yaw.cos())
                };
                let right_dir = Vec3::new(-fwd_dir.z, 0.0, fwd_dir.x).normalize_or_zero();
                let agi_scale = (0.85 + attrs.agility / 260.0).clamp(0.85, 1.25);

                match sk {
                    SkillMoveKind::JukeLeft | SkillMoveKind::JukeRight => {
                        if player.stamina >= 0.10 {
                            let side = if sk == SkillMoveKind::JukeLeft {
                                -right_dir
                            } else {
                                right_dir
                            };
                            let burst = (side * 3.5 + fwd_dir * 0.9) * agi_scale;
                            forces.apply_linear_impulse(burst * mass);
                            player.stamina = (player.stamina - 0.14).max(0.0);
                            player.stamina_regen_delay = player.stamina_regen_delay.max(0.55);
                            if player.stamina <= 0.0 {
                                player.stamina_exhausted = true;
                                player.stamina_regen_delay = 0.85;
                            }
                            player.active_skill_move = Some(sk);
                            player.skill_move_duration = 0.34;
                            player.skill_move_timer = 0.34;
                            player.skill_move_dir = side;
                            player.evasion_window = 0.34;
                            player.action_cooldown = 0.52;
                        }
                    }
                    SkillMoveKind::Spin => {
                        if player.stamina >= 0.12 {
                            let burst = (fwd_dir * 2.4 + right_dir * 1.7) * agi_scale;
                            forces.apply_linear_impulse(burst * mass);
                            player.stamina = (player.stamina - 0.18).max(0.0);
                            player.stamina_regen_delay = player.stamina_regen_delay.max(0.55);
                            if player.stamina <= 0.0 {
                                player.stamina_exhausted = true;
                                player.stamina_regen_delay = 0.85;
                            }
                            player.active_skill_move = Some(sk);
                            player.skill_move_duration = 0.42;
                            player.skill_move_timer = 0.42;
                            player.skill_move_dir = fwd_dir;
                            player.evasion_window = 0.38;
                            player.action_cooldown = 0.65;
                            // Spin breaks single-tackler wraps!
                            if player.wrapped_by.len() == 1 {
                                player.wrapped_by.clear();
                                player.wrap_timer = 0.0;
                            }
                        }
                    }
                    SkillMoveKind::StiffArm | SkillMoveKind::Truck => {
                        if player.stamina >= 0.10 {
                            let burst = fwd_dir * (if sk == SkillMoveKind::Truck { 2.2 } else { 1.1 });
                            forces.apply_linear_impulse(burst * mass);
                            player.stamina = (player.stamina - 0.14).max(0.0);
                            player.stamina_regen_delay = player.stamina_regen_delay.max(0.55);
                            if player.stamina <= 0.0 {
                                player.stamina_exhausted = true;
                                player.stamina_regen_delay = 0.85;
                            }
                            player.active_skill_move = Some(sk);
                            player.skill_move_duration = 0.40;
                            player.skill_move_timer = 0.40;
                            player.skill_move_dir = fwd_dir;
                            player.action_cooldown = 0.58;
                        }
                    }
                    SkillMoveKind::QbSlide => {
                        // NFL Rule 7-2-1(d): Feet-first QB slide declares down immediately & protects from fumbles/hits!
                        forces.apply_linear_impulse(fwd_dir * (2.5 * mass));
                        player.active_skill_move = Some(sk);
                        player.skill_move_duration = 0.36;
                        player.skill_move_timer = 0.36;
                        player.skill_move_dir = fwd_dir;
                        player.qb_slide_active = true;
                        player.touched_by_opponent_for_down = true;
                        player.action_cooldown = 1.20;
                        // Freeze forward progress at the slide initiation spot!
                        let cur_yd = gridiron_core::z_to_offense_yard(tf.translation.z, possession);
                        player.best_forward_yard = Some(cur_yd);
                    }
                    SkillMoveKind::HitStick => {
                        if player.stamina >= 0.12 {
                            forces.apply_linear_impulse(fwd_dir * (3.0 * mass));
                            player.stamina = (player.stamina - 0.16).max(0.0);
                            player.stamina_regen_delay = player.stamina_regen_delay.max(0.55);
                            if player.stamina <= 0.0 {
                                player.stamina_exhausted = true;
                                player.stamina_regen_delay = 0.85;
                            }
                            player.active_skill_move = Some(sk);
                            player.skill_move_duration = 0.30;
                            player.skill_move_timer = 0.30;
                            player.skill_move_dir = fwd_dir;
                            player.action_cooldown = 0.78;
                        }
                    }
                    SkillMoveKind::StripAttempt => {
                        player.active_skill_move = Some(sk);
                        player.skill_move_duration = 0.35;
                        player.skill_move_timer = 0.35;
                        player.skill_move_dir = fwd_dir;
                        player.action_cooldown = 0.65;
                    }
                    SkillMoveKind::PassRushSwimLeft
                    | SkillMoveKind::PassRushSwimRight
                    | SkillMoveKind::PassRushBull
                    | SkillMoveKind::PassRushRipLeft
                    | SkillMoveKind::PassRushRipRight
                    | SkillMoveKind::PassRushSpin => {
                        if player.stamina >= 0.08 {
                            player.stamina = (player.stamina - 0.10).max(0.0);
                            player.stamina_regen_delay = player.stamina_regen_delay.max(0.55);
                            if player.stamina <= 0.0 {
                                player.stamina_exhausted = true;
                                player.stamina_regen_delay = 0.85;
                            }
                            player.active_skill_move = Some(sk);
                            let dur = match sk {
                                SkillMoveKind::PassRushSpin => 0.50,
                                SkillMoveKind::PassRushRipLeft | SkillMoveKind::PassRushRipRight => 0.48,
                                SkillMoveKind::PassRushSwimLeft | SkillMoveKind::PassRushSwimRight => 0.48,
                                _ => 0.44,
                            };
                            player.skill_move_duration = dur;
                            player.skill_move_timer = dur;
                            player.skill_move_dir = match sk {
                                SkillMoveKind::PassRushSwimLeft | SkillMoveKind::PassRushRipLeft => -right_dir,
                                SkillMoveKind::PassRushSwimRight | SkillMoveKind::PassRushRipRight => right_dir,
                                _ => fwd_dir,
                            };
                            player.trench_action = match sk {
                                SkillMoveKind::PassRushSwimLeft => TrenchActionKind::DlSwimLeft,
                                SkillMoveKind::PassRushSwimRight => TrenchActionKind::DlSwimRight,
                                SkillMoveKind::PassRushRipLeft => TrenchActionKind::DlRipLeft,
                                SkillMoveKind::PassRushRipRight => TrenchActionKind::DlRipRight,
                                SkillMoveKind::PassRushSpin => TrenchActionKind::DlSpinMove,
                                _ => TrenchActionKind::DlBullRush,
                            };
                            player.trench_action_timer = dur;
                            player.action_cooldown = 0.68;
                        }
                    }
                }
            }
        }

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
                DiveKind::Catch => (3.3, 1.15),
                DiveKind::Tackle => (2.8, 0.45),
                DiveKind::Yardage => (2.6, 0.55),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamina_drains_cleanly_to_zero_without_5_percent_oscillation() {
        let mut stamina = 1.0_f32;
        let mut exhausted = false;
        let mut delay = 0.0_f32;
        let dt = 1.0 / 60.0;

        // Hold sprint continuously until empty
        let mut hit_zero = false;
        for _ in 0..420 {
            let sprinting = update_player_stamina(&mut stamina, &mut exhausted, &mut delay, true, dt);
            if stamina <= 0.0 {
                hit_zero = true;
                assert!(exhausted, "Hitting 0% stamina must set exhausted flag");
                assert!(!sprinting || delay > 0.0);
                break;
            }
        }
        assert!(hit_zero, "Continuous sprinting must drain stamina all the way to 0.0, got {stamina}");
        assert_eq!(stamina, 0.0);

        // Immediately after hitting 0%, stamina stays pinned at 0.0 during regen delay and sprint stays locked!
        for _ in 0..30 {
            let sprinting = update_player_stamina(&mut stamina, &mut exhausted, &mut delay, true, dt);
            assert!(!sprinting, "Exhausted player must not oscillate back into sprint");
            assert_eq!(stamina, 0.0, "Stamina must remain at 0.0 during post-exhaustion delay");
        }

        // Release sprint and recover smoothly above hysteresis threshold
        for _ in 0..180 {
            let sprinting = update_player_stamina(&mut stamina, &mut exhausted, &mut delay, false, dt);
            assert!(!sprinting);
        }
        assert!(!exhausted, "Releasing sprint must clear exhaustion once recovered");
        assert!(stamina > 0.5, "Stamina must regenerate cleanly after releasing sprint, got {stamina}");
    }

    #[test]
    fn nfl_wr_force_velocity_matches_ngs_one_second_burst_and_buildup() {
        let wr = gridiron_core::Position::Wr.default_attributes();
        let dt = 1.0 / 60.0;
        let dir = Vec3::Z;
        let mut vel = Vec3::ZERO;
        let uncoil_secs = 0.12_f32;
        let mut speed_at_1s = 0.0_f32;
        let mut speed_at_3s = 0.0_f32;

        for step in 1..=210 {
            let t = step as f32 * dt;
            if t > uncoil_secs {
                let acc = compute_locomotion_accel(
                    vel, dir, 1.0, dir, &wr, true, false, false, false, false, dt,
                );
                vel += (acc - vel * 0.05) * dt;
            }
            if step == 60 {
                speed_at_1s = vel.length();
            }
            if step == 180 {
                speed_at_3s = vel.length();
            }
        }

        // Crisp athletic first-step drive phase (~5.0-6.0 m/s = 11-13 mph at 1.0s, vs old 18-19 mph!),
        // tapering smoothly toward peak speed over ~3s.
        assert!(
            (4.4..=6.0).contains(&speed_at_1s),
            "WR 1.0s post-snap burst should have a crisp drive spark (~4.4-6.0 m/s), got {speed_at_1s:.2} m/s ({:.1} mph)",
            speed_at_1s * 2.23694
        );
        // Builds smoothly toward peak speed over ~3s instead of instant arcade snap.
        assert!(
            speed_at_3s > wr.max_speed_mps * 0.78 && speed_at_3s <= wr.max_speed_mps + 0.05,
            "WR should reach >78% top speed by 3.0s, got {speed_at_3s:.2} / {:.2} m/s",
            wr.max_speed_mps
        );
    }

    #[test]
    fn nfl_edge_rusher_getoff_matches_ngs_los_crossing_time() {
        let de = gridiron_core::Position::De.default_attributes();
        let dt = 1.0 / 60.0;
        let dir = Vec3::NEG_Z;
        let mut vel = Vec3::ZERO;
        let mut dist = 0.0_f32;
        let react_secs = 0.13_f32;
        let los_dist_m = 0.9 * gridiron_core::YARDS_TO_METERS; // 0.9 yd alignment
        let mut cross_time = None;

        for step in 1..=120 {
            let t = step as f32 * dt;
            if t > react_secs {
                let acc = compute_locomotion_accel(
                    vel, dir, 1.0, dir, &de, true, false, false, false, false, dt,
                );
                vel += (acc - vel * 0.05) * dt;
                dist += vel.length() * dt;
                if dist >= los_dist_m {
                    cross_time = Some(t);
                    break;
                }
            }
        }

        let t_cross = cross_time.expect("DE must cross LOS within 2.0s");
        // NFL Next Gen Stats pass-rush get-off: elite ~0.62-0.73s, average ~0.75-0.85s.
        assert!(
            (0.55..=0.82).contains(&t_cross),
            "DE LOS get-off should have a crisp athletic spark (0.55-0.82s), got {t_cross:.3}s"
        );
    }

    #[test]
    fn db_backpedal_is_slower_than_forward_sprint_and_cuts_brake_lateral_drift() {
        let cb = gridiron_core::Position::Cb.default_attributes();
        let dt = 1.0 / 60.0;

        // Backpedaling (moving -Z while facing +Z) should stay capped at ~68% of forward sprint speed.
        let mut bp_vel = Vec3::ZERO;
        for _ in 0..240 {
            let acc = compute_locomotion_accel(
                bp_vel, Vec3::NEG_Z, 1.0, Vec3::Z, &cb, true, false, false, false, false, dt,
            );
            bp_vel += (acc - bp_vel * 0.05) * dt;
        }
        let ratio = bp_vel.length() / cb.max_speed_mps;
        assert!(
            (0.64..=0.72).contains(&ratio),
            "DB backpedal speed should be ~68% of forward sprint, got {:.2}%",
            ratio * 100.0
        );

        // Hard 90-degree cut from 7 m/s along +Z to +X must shed lateral Z drift and burst into X.
        let mut cut_vel = Vec3::new(0.0, 0.0, 7.0);
        for _ in 0..30 {
            let acc = compute_locomotion_accel(
                cut_vel, Vec3::X, 1.0, Vec3::X, &cb, true, false, false, false, false, dt,
            );
            cut_vel += (acc - cut_vel * 0.05) * dt;
        }
        assert!(
            cut_vel.z < 2.5 && cut_vel.x > 1.5,
            "90-degree route break at 0.5s must shed most Z momentum and drive into X, got {cut_vel:?}"
        );
        for _ in 0..21 {
            let acc = compute_locomotion_accel(
                cut_vel, Vec3::X, 1.0, Vec3::X, &cb, true, false, false, false, false, dt,
            );
            cut_vel += (acc - cut_vel * 0.05) * dt;
        }
        assert!(
            cut_vel.z < 0.25 && cut_vel.x > 3.0,
            "90-degree route break by 0.85s must cleanly finish planting and accelerate into X, got {cut_vel:?}"
        );
    }
}
