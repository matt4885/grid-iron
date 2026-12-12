use avian3d::prelude::*;
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions};
use gridiron_core::{Position, *};

use crate::ball::{
    compute_throw_velocity, BallState, Football, HandoffMessage, ThrowBallMessage, ThrowChargeState,
};
use crate::camera::{CameraMode, CameraRig};
use crate::field::{DefensiveStCall, MatchState};
use crate::officiating::OfficiatingState;
use crate::play::{
    CpuCoordinatorState, HuddleBreakState, PreferredControlSlot, ResetFormationMessage,
    SkipHuddleBreakMessage, SnapBallMessage,
};
use crate::player::{
    ControlState, FootballPlayer, HuddleBreakTarget, PlayPhase, PlayerControlIntent,
};

pub struct InputPlugin;

impl Plugin for InputPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                handle_cursor_lock_and_look,
                handle_play_and_camera_hotkeys,
                handle_player_movement_and_actions,
            )
                .chain()
                .run_if(not(in_state(PlayPhase::MatchSetup)))
                .run_if(not(in_state(PlayPhase::PlayCall))),
        )
        .add_systems(OnEnter(PlayPhase::MatchSetup), unlock_cursor_on_setup)
        .add_systems(OnEnter(PlayPhase::PlayCall), unlock_cursor_on_setup);
    }
}

fn unlock_cursor_on_setup(mut cursor_options: Single<&mut CursorOptions>) {
    cursor_options.visible = true;
    cursor_options.grab_mode = CursorGrabMode::None;
}

fn handle_cursor_lock_and_look(
    time: Res<Time>,
    mut cursor_options: Single<&mut CursorOptions>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse_motion: Res<AccumulatedMouseMotion>,
    mouse_scroll: Res<AccumulatedMouseScroll>,
    match_state: Res<MatchState>,
    mut rig: ResMut<CameraRig>,
) {
    let menu_snap = matches!(
        match_state.rules.snap_kind,
        SnapKind::ExtraPointChoice | SnapKind::Halftime | SnapKind::GameOver
    );

    if keys.just_pressed(KeyCode::Escape) || rig.mode == CameraMode::CoachCam || menu_snap {
        cursor_options.visible = true;
        cursor_options.grab_mode = CursorGrabMode::None;
    } else if mouse_buttons.just_pressed(MouseButton::Left)
        || mouse_buttons.just_pressed(MouseButton::Right)
    {
        if rig.mode != CameraMode::CoachCam {
            cursor_options.visible = false;
            cursor_options.grab_mode = CursorGrabMode::Locked;
        }
    }

    rig.aim_zoom = mouse_buttons.pressed(MouseButton::Right);

    let can_look = cursor_options.grab_mode != CursorGrabMode::None
        || mouse_buttons.pressed(MouseButton::Right);
    if rig.mode != CameraMode::CoachCam && can_look && mouse_motion.delta != Vec2::ZERO {
        let sens = if rig.aim_zoom { 0.0018 } else { 0.0026 };
        rig.yaw -= mouse_motion.delta.x * sens;
        let (min_p, max_p) = match rig.mode {
            CameraMode::FirstPerson => (-0.75, 0.92),
            _ => (-0.52, 0.72),
        };
        rig.pitch = (rig.pitch - mouse_motion.delta.y * sens).clamp(min_p, max_p);
    }

    if rig.mode == CameraMode::CoachCam {
        if mouse_scroll.delta.y.abs() > 0.01 {
            rig.coach_zoom = (rig.coach_zoom - mouse_scroll.delta.y * 0.08).clamp(0.55, 2.0);
        }
        let dt = time.delta_secs();
        let pan_speed = 18.0 * rig.coach_zoom;
        let mut pan = Vec3::ZERO;
        if keys.pressed(KeyCode::KeyW) {
            pan.z += 1.0;
        }
        if keys.pressed(KeyCode::KeyS) {
            pan.z -= 1.0;
        }
        if keys.pressed(KeyCode::KeyA) {
            pan.x += 1.0;
        }
        if keys.pressed(KeyCode::KeyD) {
            pan.x -= 1.0;
        }
        if pan != Vec3::ZERO {
            rig.coach_pan += pan.normalize() * pan_speed * dt;
            rig.coach_pan.x = rig.coach_pan.x.clamp(-25.0, 25.0);
            rig.coach_pan.z = rig.coach_pan.z.clamp(-35.0, 35.0);
        }
    }
}

fn handle_play_and_camera_hotkeys(
    keys: Res<ButtonInput<KeyCode>>,
    phase: Res<State<PlayPhase>>,
    mut next_phase: ResMut<NextState<PlayPhase>>,
    mut match_state: ResMut<MatchState>,
    mut rig: ResMut<CameraRig>,
    mut control: ResMut<ControlState>,
    mut preferred: ResMut<PreferredControlSlot>,
    mut cpu_coord: ResMut<CpuCoordinatorState>,
    huddle_break: Res<HuddleBreakState>,
    ball_state: Res<BallState>,
    mut snap_writer: MessageWriter<SnapBallMessage>,
    mut skip_huddle_writer: MessageWriter<SkipHuddleBreakMessage>,
    mut reset_writer: MessageWriter<ResetFormationMessage>,
    ball_q: Query<&Transform, (With<Football>, Without<FootballPlayer>)>,
    players: Query<(Entity, &FootballPlayer, &Transform)>,
) {
    // C: Cycle Camera Mode (3rd Person -> 1st Person -> Coach Cam)
    if keys.just_pressed(KeyCode::KeyC) {
        rig.mode = rig.mode.next();
        rig.initialized = false;
        control.ai_takes_over_controlled = rig.mode == CameraMode::CoachCam;
    }

    // V: Toggle manual control vs full 22-AI watch in any camera
    if keys.just_pressed(KeyCode::KeyV) {
        control.ai_takes_over_controlled = !control.ai_takes_over_controlled;
    }

    // G: Toggle pre-snap 3D Play Art overlay
    if keys.just_pressed(KeyCode::KeyG) {
        match_state.show_play_art = !match_state.show_play_art;
    }

    // L: Toggle Player Lock vs. Auto-Switch to Ball Receiver
    if keys.just_pressed(KeyCode::KeyL) {
        control.auto_switch_to_receiver = !control.auto_switch_to_receiver;
    }

    let possession = match_state.rules.possession;
    let user_on_offense = control.user_team.is_none_or(|t| t == possession);

    // Special Match Flow Choices in PreSnap
    if *phase.get() == PlayPhase::PreSnap {
        match match_state.rules.snap_kind {
            SnapKind::ExtraPointChoice => {
                if user_on_offense {
                    if keys.just_pressed(KeyCode::Digit1) {
                        match_state.rules.choose_extra_point_kick();
                        cpu_coord.play_called_for_snap = false;
                        reset_writer.write(ResetFormationMessage);
                    } else if keys.just_pressed(KeyCode::Digit2) {
                        match_state.rules.choose_two_point_conversion();
                        cpu_coord.play_called_for_snap = false;
                        reset_writer.write(ResetFormationMessage);
                    }
                }
                return;
            }
            SnapKind::Halftime => {
                if keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::Space) {
                    match_state.rules.start_second_half();
                    cpu_coord.play_called_for_snap = false;
                    reset_writer.write(ResetFormationMessage);
                }
                return;
            }
            SnapKind::GameOver => {
                if keys.just_pressed(KeyCode::Enter) {
                    next_phase.set(PlayPhase::MatchSetup);
                }
                return;
            }
            _ => {}
        }

        // T: Call Timeout for your team (works on Offense OR Defense to stop the clock!)
        if keys.just_pressed(KeyCode::KeyT) {
            let team = control.user_team.unwrap_or(possession);
            if match_state.rules.call_timeout(team) {
                match_state.last_headline = format!(
                    "TIMEOUT {} ({} LEFT)",
                    match_state.team_abbr(team),
                    match_state.rules.timeouts_for(team)
                );
            }
        }

        // Space: Skip huddle break if still jogging to the line; otherwise Snap (Offense) or Ready (Defense)!
        if keys.just_pressed(KeyCode::Space)
            && matches!(
                match_state.rules.snap_kind,
                SnapKind::Scrimmage | SnapKind::TwoPointConversion | SnapKind::Punt | SnapKind::FieldGoal
            )
        {
            if huddle_break.active {
                skip_huddle_writer.write(SkipHuddleBreakMessage);
            } else if matches!(
                match_state.rules.snap_kind,
                SnapKind::Scrimmage | SnapKind::TwoPointConversion
            ) {
                if user_on_offense {
                    snap_writer.write(SnapBallMessage);
                } else if cpu_coord.play_called_for_snap && cpu_coord.presnap_elapsed > 0.45 {
                    cpu_coord.snap_timer = cpu_coord.snap_timer.min(0.25);
                }
            }
        }

        // B: Open Visual X's & O's Playbook sheet during PreSnap (including Punt & Field Goal!)
        if keys.just_pressed(KeyCode::KeyB)
            && matches!(
                match_state.rules.snap_kind,
                SnapKind::Scrimmage
                    | SnapKind::TwoPointConversion
                    | SnapKind::Punt
                    | SnapKind::FieldGoal
            )
            && control.user_team.is_some()
            && !control.ai_takes_over_controlled
        {
            next_phase.set(PlayPhase::PlayCall);
            return;
        }

        // Pre-snap Quick Audibles:
        // - User on Offense: [1-9,0,-,=] Offense, [P] Punt, [F] Field Goal (Coach Watch also allows [F1-F5] Defense)
        // - User on Defense: [1-9] or [F1-F5] selects YOUR Defense (CPU offense stays secret!)
        if matches!(
            match_state.rules.snap_kind,
            SnapKind::Scrimmage | SnapKind::TwoPointConversion | SnapKind::Punt | SnapKind::FieldGoal
        ) {
            let mut changed = false;
            let num_keys = [
                KeyCode::Digit1,
                KeyCode::Digit2,
                KeyCode::Digit3,
                KeyCode::Digit4,
                KeyCode::Digit5,
                KeyCode::Digit6,
                KeyCode::Digit7,
                KeyCode::Digit8,
                KeyCode::Digit9,
                KeyCode::Digit0,
                KeyCode::Minus,
                KeyCode::Equal,
            ];
            let def_fn_keys = [
                KeyCode::F1,
                KeyCode::F2,
                KeyCode::F3,
                KeyCode::F4,
                KeyCode::F5,
            ];
            let off_len = match_state.playbooks.scrimmage_offense().len();
            let def_len = match_state.playbooks.scrimmage_defense().len();

            if user_on_offense {
                for (idx, k) in num_keys.iter().take(off_len).enumerate() {
                    if keys.just_pressed(*k) {
                        match_state.offensive_play_idx = idx;
                        if matches!(
                            match_state.rules.snap_kind,
                            SnapKind::Punt | SnapKind::FieldGoal
                        ) {
                            match_state.rules.snap_kind = SnapKind::Scrimmage;
                        }
                        changed = true;
                    }
                }

                if match_state.rules.snap_kind != SnapKind::TwoPointConversion {
                    if keys.just_pressed(KeyCode::KeyP) {
                        match_state.rules.snap_kind = SnapKind::Punt;
                        changed = true;
                    } else if keys.just_pressed(KeyCode::KeyF) {
                        match_state.rules.snap_kind = SnapKind::FieldGoal;
                        changed = true;
                    }
                }

                if control.user_team.is_none() {
                    for (idx, k) in def_fn_keys.iter().enumerate() {
                        if keys.just_pressed(*k) {
                            match_state.defensive_play_idx = idx;
                            changed = true;
                        }
                    }
                }
            } else if matches!(
                match_state.rules.snap_kind,
                SnapKind::Scrimmage
                    | SnapKind::TwoPointConversion
                    | SnapKind::Punt
                    | SnapKind::FieldGoal
            ) {
                for (idx, k) in num_keys.iter().take(def_len).enumerate() {
                    if keys.just_pressed(*k) {
                        match_state.defensive_play_idx = idx;
                        match_state.defensive_st_call = DefensiveStCall::BaseDefense;
                        changed = true;
                    }
                }
                for (idx, k) in def_fn_keys.iter().enumerate() {
                    if keys.just_pressed(*k) {
                        match_state.defensive_play_idx = idx;
                        match_state.defensive_st_call = DefensiveStCall::BaseDefense;
                        changed = true;
                    }
                }
                if match_state.rules.snap_kind != SnapKind::TwoPointConversion {
                    if keys.just_pressed(KeyCode::KeyP) {
                        match_state.defensive_st_call = DefensiveStCall::PuntReturn;
                        changed = true;
                    } else if keys.just_pressed(KeyCode::KeyF) {
                        match_state.defensive_st_call = DefensiveStCall::FgBlock;
                        changed = true;
                    }
                }
            }

            if changed {
                reset_writer.write(ResetFormationMessage);
            }
        }
    }

    // R: Reset immediately to PreSnap (or open MatchSetup with Shift+R)
    if keys.just_pressed(KeyCode::KeyR) {
        if keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight) {
            next_phase.set(PlayPhase::MatchSetup);
        } else if *phase.get() == PlayPhase::PreSnap {
            reset_writer.write(ResetFormationMessage);
        } else {
            next_phase.set(PlayPhase::PreSnap);
        }
    }

    // Q: Smart Quick-Switch within YOUR team:
    // - If a teammate holds the ball -> jump to ball carrier (offense or INT/fumble return!)
    // - If on Defense during LivePlay -> jump to the nearest upright defender to the ball!
    // - Pre-snap -> jump to QB/Kicker (Offense) or Returner/ILB (Defense)
    if keys.just_pressed(KeyCode::KeyQ) {
        let my_team = control.user_team;
        let ball_pos = ball_q.single().ok().map(|tf| tf.translation);

        let carrier_on_my_team = match *ball_state {
            BallState::Held(e) => players
                .get(e)
                .ok()
                .filter(|(_, p, _)| my_team.is_none_or(|t| p.team == t))
                .map(|(e, _, _)| e),
            _ => None,
        };

        let target = carrier_on_my_team.or_else(|| {
            if *phase.get() == PlayPhase::LivePlay && !user_on_offense {
                if let (Some(team), Some(bpos)) = (my_team, ball_pos) {
                    return players
                        .iter()
                        .filter(|(_, p, _)| p.team == team && !p.knocked_down)
                        .min_by(|(_, _, a), (_, _, b)| {
                            a.translation
                                .distance_squared(bpos)
                                .total_cmp(&b.translation.distance_squared(bpos))
                        })
                        .map(|(e, _, _)| e);
                }
            }
            if user_on_offense {
                players
                    .iter()
                    .find(|(_, p, _)| {
                        p.team == possession
                            && (p.position == Position::Qb
                                || matches!(p.assignment, PlayAssignment::Kicker { .. }))
                    })
                    .map(|(e, _, _)| e)
            } else {
                let def_team = my_team.unwrap_or_else(|| possession.opponent());
                players
                    .iter()
                    .find(|(_, p, _)| {
                        p.team == def_team && matches!(p.assignment, PlayAssignment::KickReturner)
                    })
                    .or_else(|| {
                        players
                            .iter()
                            .find(|(_, p, _)| p.team == def_team && p.position == Position::Ilb)
                    })
                    .map(|(e, _, _)| e)
            }
        });

        if let Some(e) = target {
            if let Ok((_, p, _)) = players.get(e) {
                control.controlled = Some(e);
                control.ai_takes_over_controlled = false;
                if p.team == possession {
                    preferred.offense_slot = p.slot_index;
                } else {
                    preferred.defense_slot = p.slot_index;
                }
                if rig.mode == CameraMode::CoachCam {
                    rig.mode = CameraMode::ThirdPerson;
                    rig.initialized = false;
                }
            }
        }
    }

    // Tab / Shift+Tab: Cycle across YOUR team's 11 players (or all 22 in Coach Watch)
    if keys.just_pressed(KeyCode::Tab) {
        let mut roster: Vec<(Entity, bool, usize)> = players
            .iter()
            .filter(|(_, p, _)| control.user_team.is_none_or(|t| p.team == t))
            .map(|(e, p, _)| (e, p.team == possession, p.slot_index))
            .collect();
        roster.sort_by_key(|(_, is_off, slot)| (!*is_off, *slot));

        if !roster.is_empty() {
            let cur_idx = control
                .controlled
                .and_then(|ce| roster.iter().position(|(e, _, _)| *e == ce))
                .unwrap_or(0);
            let backwards = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
            let next_idx = if backwards {
                (cur_idx + roster.len() - 1) % roster.len()
            } else {
                (cur_idx + 1) % roster.len()
            };
            let (next_e, is_off, slot) = roster[next_idx];
            control.controlled = Some(next_e);
            control.ai_takes_over_controlled = false;
            if is_off {
                preferred.offense_slot = slot;
            } else {
                preferred.defense_slot = slot;
            }
            if rig.mode == CameraMode::CoachCam {
                rig.mode = CameraMode::ThirdPerson;
                rig.initialized = false;
            }
        }
    }
}

fn handle_player_movement_and_actions(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    match_state: Res<MatchState>,
    officiating: Res<OfficiatingState>,
    huddle_break: Res<HuddleBreakState>,
    rig: Res<CameraRig>,
    mut control: ResMut<ControlState>,
    ball_state: Res<BallState>,
    mut throw_charge: ResMut<ThrowChargeState>,
    mut throw_writer: MessageWriter<ThrowBallMessage>,
    mut handoff_writer: MessageWriter<HandoffMessage>,
    ball_q: Query<&Transform, (With<Football>, Without<FootballPlayer>)>,
    mut players: Query<(
        Entity,
        &FootballPlayer,
        &mut PlayerControlIntent,
        &Transform,
        &LinearVelocity,
        Option<&HuddleBreakTarget>,
    )>,
) {
    let cur_phase = *phase.get();

    // During PreSnap:
    // - Always clear stale movement intents across all players first so getting set from a huddle
    //   break while holding W, switching players (Tab/Q), or toggling AI/Coach Cam never leaves a
    //   character walking forward uncontrollably.
    // - While breaking the huddle (until arrived), the user walks/jogs their player to their mark.
    // - Once set, a user-controlled DEFENDER can still creep/shift pre-snap (can risk Offsides!).
    if cur_phase == PlayPhase::PreSnap {
        throw_charge.charging = false;
        throw_charge.charge = 0.0;
        for (_, _, mut intent, _, _, _) in &mut players {
            intent.move_dir = Vec3::ZERO;
            intent.sprint = false;
        }
        if control.ai_takes_over_controlled {
            return;
        }
        let Some(ctrl_e) = control.controlled else {
            return;
        };
        let can_walk_now = huddle_break.active
            || matches!(
                match_state.rules.snap_kind,
                SnapKind::Scrimmage
                    | SnapKind::TwoPointConversion
                    | SnapKind::Punt
                    | SnapKind::FieldGoal
                    | SnapKind::ExtraPointKick
            );
        if can_walk_now {
            if let Ok((_, player, mut intent, _, _, break_target)) = players.get_mut(ctrl_e) {
                let is_defender = player.team != match_state.rules.possession;
                let walking_from_huddle =
                    huddle_break.active && break_target.is_none_or(|bt| !bt.arrived);
                if walking_from_huddle || (!huddle_break.active && is_defender) {
                    let fwd = rig.horizontal_forward();
                    let right = rig.horizontal_right();
                    let mut mv = Vec3::ZERO;
                    if keys.pressed(KeyCode::KeyW) {
                        mv += fwd;
                    }
                    if keys.pressed(KeyCode::KeyS) {
                        mv -= fwd;
                    }
                    if keys.pressed(KeyCode::KeyD) {
                        mv += right;
                    }
                    if keys.pressed(KeyCode::KeyA) {
                        mv -= right;
                    }
                    intent.move_dir = mv.normalize_or_zero();
                    intent.sprint =
                        keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
                    intent.look_dir = fwd;
                }
            }
        }
        return;
    }

    if control.ai_takes_over_controlled {
        throw_charge.charging = false;
        throw_charge.charge = 0.0;
        return;
    }

    let Some(ctrl_e) = control.controlled else {
        return;
    };

    if cur_phase != PlayPhase::LivePlay {
        throw_charge.charging = false;
        throw_charge.charge = 0.0;
        return;
    }

    let teammates: Vec<(Entity, TeamSide, Vec3)> = players
        .iter()
        .map(|(e, p, _, tf, _, _)| (e, p.team, tf.translation))
        .collect();

    let Ok((_, player, mut intent, tf, vel, _)) = players.get_mut(ctrl_e) else {
        return;
    };

    if player.knocked_down {
        intent.move_dir = Vec3::ZERO;
        throw_charge.charging = false;
        return;
    }

    let fwd = rig.horizontal_forward();
    let right = rig.horizontal_right();
    let mut move_vec = Vec3::ZERO;
    if keys.pressed(KeyCode::KeyW) {
        move_vec += fwd;
    }
    if keys.pressed(KeyCode::KeyS) {
        move_vec -= fwd;
    }
    if keys.pressed(KeyCode::KeyD) {
        move_vec += right;
    }
    if keys.pressed(KeyCode::KeyA) {
        move_vec -= right;
    }

    intent.move_dir = move_vec.normalize_or_zero();
    intent.sprint = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    intent.low_pad_stance = keys.pressed(KeyCode::ControlLeft) || player.position.is_offensive_line();
    intent.look_dir = fwd;

    let ball_world_pos = ball_q.single().ok().map(|btf| btf.translation);
    let is_carrier_now = *ball_state == BallState::Held(ctrl_e);
    let ball_flying = matches!(*ball_state, BallState::InFlight { .. });

    // `F`: Dedicated vertical Jump (high-point catch or pass bat) while off-ball in LivePlay
    if !is_carrier_now && keys.just_pressed(KeyCode::KeyF) {
        intent.action_jump = true;
    }

    if keys.just_pressed(KeyCode::Space) {
        let high_overhead_ball = ball_flying
            && !is_carrier_now
            && ball_world_pos.is_some_and(|bpos| {
                let horiz = Vec2::new(bpos.x - tf.translation.x, bpos.z - tf.translation.z).length();
                bpos.y > 1.95 && horiz < 4.5
            });
        if high_overhead_ball {
            intent.action_jump = true;
        } else {
            intent.action_dive = true;
            intent.requested_dive_kind = Some(if is_carrier_now {
                crate::player::DiveKind::Yardage
            } else if ball_flying {
                crate::player::DiveKind::Catch
            } else {
                crate::player::DiveKind::Tackle
            });
        }
    }

    let is_carrier = *ball_state == BallState::Held(ctrl_e);
    let carrier_yd = z_to_offense_yard(tf.translation.z, match_state.rules.possession);
    let aim_dir = (rig.look_direction() + Vec3::Y * 0.14).normalize();
    let aiming_backward = aim_dir.z * drive_direction(player.team) <= 0.15;
    let can_attempt_throw = match match_state.rules.config.rulebook.mode {
        // AuthenticFlags & Off: any ball carrier can throw (backward = legal lateral, illegal forward = flagged!)
        OfficiatingMode::AuthenticFlags | OfficiatingMode::Off => true,
        // Guardrails: allow legal forward passes OR backward laterals; block accidental illegal forward passes
        OfficiatingMode::Guardrails => {
            aiming_backward || officiating.ledger.can_legally_forward_pass(player.team, carrier_yd)
        }
    };

    // Quick handoff / pitch (`E`) to nearest teammate within 3.6 m
    if is_carrier && keys.just_pressed(KeyCode::KeyE) {
        if let Some((mate_e, _, _)) = teammates
            .iter()
            .filter(|(e, t, _)| *e != ctrl_e && *t == player.team)
            .min_by(|a, b| {
                a.2.distance_squared(tf.translation)
                    .total_cmp(&b.2.distance_squared(tf.translation))
            })
            .filter(|(_, _, pos)| pos.distance(tf.translation) < 3.6)
        {
            handoff_writer.write(HandoffMessage {
                from: ctrl_e,
                to: *mate_e,
            });
            if control.auto_switch_to_receiver {
                control.controlled = Some(*mate_e);
            }
            throw_charge.charging = false;
            return;
        }
    }

    if is_carrier && can_attempt_throw {
        let launch_origin = tf.translation + Vec3::Y * 0.90 + aim_dir * 0.42;

        if mouse_buttons.pressed(MouseButton::Left) {
            throw_charge.charging = true;
            throw_charge.charge = (throw_charge.charge + time.delta_secs() * 1.15).min(1.0);
            throw_charge.aim_dir = aim_dir;
            throw_charge.launch_origin = launch_origin;
        } else if throw_charge.charging {
            let launch_vel =
                compute_throw_velocity(aim_dir, throw_charge.charge, &player.attributes, vel.0);
            throw_writer.write(ThrowBallMessage {
                thrower: ctrl_e,
                velocity: launch_vel,
            });
            throw_charge.charging = false;
            throw_charge.charge = 0.0;
        }
    } else {
        throw_charge.charging = false;
        throw_charge.charge = 0.0;
        if mouse_buttons.just_pressed(MouseButton::Left) {
            intent.action_shove_or_tackle = true;
        }
    }
}
