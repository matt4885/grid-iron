use avian3d::prelude::*;
use bevy::prelude::*;
use gridiron_core::*;
use rand::Rng;

use crate::audio::AudioEngine;
use crate::ball::{BallState, Football, PlayDeadMessage};
use crate::field::MatchState;
use crate::officiating::{OfficiatingEventMessage, OfficiatingState};
use crate::play::{LivePlayStatTracker, PlayClock, StatPlayerRef};
use crate::player::ragdoll::{ActivateRagdollMessage, ActiveRagdoll, RagdollPart};
use crate::player::{
    DiveKind, DlRushStyle, FootballPlayer, PlayPhase, PlayerControlIntent, SkillMoveKind,
    TrenchActionKind, TurnoverGainKind,
};

/// Physics-driven OL/DL blocking engagements (with pancake ragdolls!), two-stage wrap-and-tumble
/// articulated ragdoll tackling, and NFL Rule 7 Down-by-Contact detection in `FixedUpdate`.
pub fn apply_blocking_and_tackling(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    match_state: Res<MatchState>,
    play_clock: Res<PlayClock>,
    officiating: Res<OfficiatingState>,
    mut stat_tracker: ResMut<LivePlayStatTracker>,
    mut audio: Option<ResMut<AudioEngine>>,
    mut ball_state: ResMut<BallState>,
    mut play_dead_writer: MessageWriter<PlayDeadMessage>,
    mut ragdoll_writer: MessageWriter<ActivateRagdollMessage>,
    mut off_writer: MessageWriter<OfficiatingEventMessage>,
    mut players: Query<(
        Entity,
        &mut FootballPlayer,
        &mut PlayerControlIntent,
        &Transform,
        Option<&ActiveRagdoll>,
        Forces,
    )>,
    ragdoll_bodies: Query<(&Transform, &LinearVelocity), (With<RagdollPart>, Without<FootballPlayer>)>,
    ball_q: Query<&Transform, (With<Football>, Without<FootballPlayer>, Without<RagdollPart>)>,
) {
    let dt = time.delta_secs();
    if *phase.get() != PlayPhase::LivePlay {
        // Immediately release all blocking & tackle-wrap stances at the whistle so players relax cleanly!
        for (_, mut p, _, _, _, _) in &mut players {
            p.is_engaged_blocking = false;
            p.engaged_face_dir = Vec3::ZERO;
            p.trench_action = TrenchActionKind::None;
            p.trench_action_timer = 0.0;
            p.trench_engage_time = 0.0;
            p.trench_leverage = 0.0;
            p.trench_impact_timer = 0.0;
            p.trench_partner = None;
            p.is_wrapping_carrier = false;
            p.wrapped_by.clear();
            p.wrap_timer = 0.0;
        }
        return;
    }

    let carrier_entity = match *ball_state {
        BallState::Held(e) => Some(e),
        _ => None,
    };

    let possession = match_state.rules.possession;
    let is_kick_return = matches!(
        match_state.rules.snap_kind,
        SnapKind::Kickoff { .. } | SnapKind::Punt
    );

    // Snapshot minimal read-only state for pairwise physics interaction
    struct Snap {
        entity: Entity,
        team: TeamSide,
        pos: Vec3,
        vel: Vec3,
        forward: Vec3,
        attrs: PlayerAttributes,
        knocked_down: bool,
        ragdoll_active: bool,
        sliding_dive_tackler: bool,
        diving: Option<DiveKind>,
        staggered: bool,
        low_pad: bool,
        shove: bool,
        cooldown: f32,
        is_lineman: bool,
        is_edge_rusher: bool,
        is_qb: bool,
        has_thrown_or_handed_off: bool,
        handoff_grace_timer: f32,
        is_eligible_receiver: bool,
        is_blocking_role: bool,
        is_pass_blocker: bool,
        is_pass_rusher: bool,
        run_block_push: Option<Vec3>,
        run_block_lateral: f32,
        trench_action_timer: f32,
        trench_engage_time: f32,
        dl_rush_style: DlRushStyle,
        shed_timer: f32,
        rush_move_timer: f32,
        active_skill: Option<SkillMoveKind>,
        evasion_window: f32,
        qb_slide_active: bool,
    }

    let snaps: Vec<Snap> = players
        .iter()
        .map(|(entity, p, intent, tf, rag_opt, forces)| {
            let fwd = Vec3::new(-p.facing_yaw.sin(), 0.0, -p.facing_yaw.cos());
            let (vel, sliding_dive_tackler) = if let Some(rag) = rag_opt {
                let pv = ragdoll_bodies
                    .get(rag.pelvis_rb)
                    .map_or(Vec3::ZERO, |(_, v)| v.0);
                let is_sliding = !p.touched_by_opponent_for_down
                    && p.fall_timer < 0.38
                    && Vec2::new(pv.x, pv.z).length() > 2.2;
                (pv, is_sliding)
            } else {
                (forces.linear_velocity(), false)
            };
            Snap {
                entity,
                team: p.team,
                pos: tf.translation,
                vel,
                forward: fwd,
                attrs: p.attributes,
                knocked_down: p.knocked_down,
                ragdoll_active: p.ragdoll_active,
                sliding_dive_tackler,
                diving: p.dive_kind,
                staggered: p.stagger_timer > 0.0,
                low_pad: intent.low_pad_stance,
                shove: intent.action_shove_or_tackle,
                cooldown: p.action_cooldown,
                is_lineman: p.position.is_offensive_line() || p.position.is_defensive_line(),
                is_edge_rusher: matches!(
                    p.position,
                    gridiron_core::Position::De | gridiron_core::Position::Olb
                ),
                is_qb: p.position == gridiron_core::Position::Qb,
                has_thrown_or_handed_off: p.has_thrown_or_handed_off,
                handoff_grace_timer: p.handoff_grace_timer,
                is_eligible_receiver: p.position.is_eligible_receiver(),
                is_blocking_role: matches!(
                    p.assignment,
                    PlayAssignment::PassBlock { .. }
                        | PlayAssignment::RunBlock { .. }
                        | PlayAssignment::ReturnBlocker { .. }
                ) || intent.low_pad_stance,
                is_pass_blocker: matches!(p.assignment, PlayAssignment::PassBlock { .. }),
                is_pass_rusher: matches!(p.assignment, PlayAssignment::PassRush { .. })
                    || p.position.is_defensive_line(),
                run_block_push: match p.assignment {
                    PlayAssignment::RunBlock { push_dir } => {
                        let (px, pz) = offense_delta_to_world(possession, push_dir.0, push_dir.1);
                        Some(Vec3::new(px, 0.0, pz).normalize_or_zero())
                    }
                    _ => None,
                },
                run_block_lateral: match p.assignment {
                    PlayAssignment::RunBlock { push_dir } => push_dir.0.abs(),
                    _ => 0.0,
                },
                trench_action_timer: p.trench_action_timer,
                trench_engage_time: p.trench_engage_time,
                dl_rush_style: p.dl_rush_style,
                shed_timer: p.shed_timer,
                rush_move_timer: p.rush_move_timer,
                active_skill: p.active_skill_move,
                evasion_window: p.evasion_window,
                qb_slide_active: p.qb_slide_active,
            }
        })
        .collect();

    // --- NFL RULE 7 DOWN-BY-CONTACT CHECK FOR CARRIER ---
    if let Some(ce) = carrier_entity {
        let mut carrier_pos = Vec3::ZERO;
        let mut carrier_team = possession;
        let mut carrier_down_ready = false;
        let mut carrier_untouched_ragdoll = false;

        if let Ok((_, mut cp, _, ctf, ragdoll_opt, _)) = players.get_mut(ce) {
            carrier_pos = ctf.translation;
            carrier_team = cp.team;
            let cur_yard = z_to_offense_yard(ctf.translation.z, possession);

            // Track NFL Rule 3-13-1 forward progress:
            // - While unencumbered (not wrapped/knocked down), voluntary retreat moves spot backward (e.g. QB dropping into end zone!)
            // - Once contacted/wrapped/going down, forward progress freezes at furthest advance so being driven back doesn't cost yards/safety!
            let under_tackle_contact =
                !cp.wrapped_by.is_empty() || cp.knocked_down || cp.ragdoll_active;
            if !under_tackle_contact {
                cp.best_forward_yard = Some(cur_yard);
            } else if cp.team == possession {
                cp.best_forward_yard = Some(
                    cp.best_forward_yard
                        .map_or(cur_yard, |best| best.max(cur_yard)),
                );
            } else {
                cp.best_forward_yard = Some(
                    cp.best_forward_yard
                        .map_or(cur_yard, |best| best.min(cur_yard)),
                );
            }

            if cp.ragdoll_active || cp.knocked_down {
                if !cp.touched_by_opponent_for_down {
                    carrier_untouched_ragdoll = true;
                } else {
                    let body_on_turf = if let Some(rag) = ragdoll_opt {
                        let py = ragdoll_bodies
                            .get(rag.pelvis_rb)
                            .map_or(1.0, |(t, _)| t.translation.y);
                        let cy = ragdoll_bodies
                            .get(rag.chest_rb)
                            .map_or(1.0, |(t, _)| t.translation.y);
                        py < 0.62 || cy < 0.66 || cp.fall_timer > 0.65
                    } else {
                        cp.fall_timer > 0.45
                    };
                    if body_on_turf {
                        carrier_down_ready = true;
                    }
                }
            }
        }

        // If carrier dove/fell UNTOUCHED, any opponent touching them while on turf triggers Down by Contact!
        if carrier_untouched_ragdoll {
            let touched_now = snaps.iter().any(|s| {
                s.team != carrier_team
                    && !s.ragdoll_active
                    && Vec2::new(s.pos.x - carrier_pos.x, s.pos.z - carrier_pos.z).length() < 1.18
            });
            if touched_now {
                if let Ok((_, mut cp, _, _, _, _)) = players.get_mut(ce) {
                    cp.touched_by_opponent_for_down = true;
                }
                carrier_down_ready = true;
            }
        }

        if carrier_down_ready {
            // Credit the primary tackler (and any gang-tackle assistants for solo vs assisted tackles!)
            let carrier_team = players.get(ce).ok().map(|(_, cp, _, _, _, _)| cp.team);
            if let Some(ct) = carrier_team {
                let wrappers: Vec<Entity> = players
                    .get(ce)
                    .ok()
                    .map(|(_, cp, _, _, _, _)| cp.wrapped_by.clone())
                    .unwrap_or_default();
                let mut distinct_tacklers: Vec<Entity> = Vec::new();
                for we in wrappers {
                    if !distinct_tacklers.contains(&we) {
                        distinct_tacklers.push(we);
                    }
                }
                if distinct_tacklers.is_empty() {
                    if let Some(nearest_e) = snaps
                        .iter()
                        .filter(|s| s.team != ct)
                        .min_by(|a, b| {
                            a.pos
                                .distance_squared(carrier_pos)
                                .total_cmp(&b.pos.distance_squared(carrier_pos))
                        })
                        .map(|s| s.entity)
                    {
                        distinct_tacklers.push(nearest_e);
                    }
                }
                stat_tracker.tackler = None;
                stat_tracker.assist_tacklers.clear();
                for (i, te) in distinct_tacklers.into_iter().enumerate() {
                    if let Ok((_, tp, _, _, _, _)) = players.get(te) {
                        let pref = StatPlayerRef::from_player(tp);
                        if i == 0 {
                            stat_tracker.tackler = Some(pref);
                        } else {
                            stat_tracker.assist_tacklers.push(pref);
                        }
                    }
                }
            }

            if let Ok((_, cp, _, ctf, _, _)) = players.get(ce) {
                let cur_yard = z_to_offense_yard(ctf.translation.z, possession);
                let spot_yard = cp.best_forward_yard.unwrap_or(cur_yard);
                let outcome = if cp.team == possession {
                    if cp.turnover_gain_kind == TurnoverGainKind::FumbleRecovery {
                        PlayOutcome::FumbleRecoveredAt {
                            recovering_team: cp.team,
                            offense_yard: spot_yard,
                        }
                    } else if cp.position == gridiron_core::Position::Qb
                        && !cp.has_thrown_or_handed_off
                        && matches!(
                            match_state.rules.snap_kind,
                            SnapKind::Scrimmage | SnapKind::TwoPointConversion
                        )
                        && spot_yard <= match_state.rules.line_of_scrimmage_yd + 0.05
                    {
                        PlayOutcome::SackedAt {
                            offense_yard: spot_yard,
                        }
                    } else {
                        PlayOutcome::TackledAt {
                            offense_yard: spot_yard,
                        }
                    }
                } else {
                    let raw_recv_yd = 100.0 - spot_yard;
                    if raw_recv_yd <= 0.0 {
                        classify_return_endzone_down(
                            cp.possession_gain_own_yard,
                            cp.exited_own_endzone,
                            is_kick_return,
                        )
                    } else if is_kick_return && cp.turnover_gain_kind == TurnoverGainKind::None {
                        PlayOutcome::KickReturnDownAt {
                            receiving_offense_yard: raw_recv_yd.clamp(1.0, 99.0),
                        }
                    } else if cp.turnover_gain_kind == TurnoverGainKind::FumbleRecovery {
                        PlayOutcome::FumbleRecoveredAt {
                            recovering_team: cp.team,
                            offense_yard: spot_yard,
                        }
                    } else {
                        PlayOutcome::InterceptionAt {
                            offense_yard: spot_yard,
                        }
                    }
                };
                *ball_state = BallState::HeldAfterWhistle(ce);
                play_dead_writer.write(PlayDeadMessage { outcome });
                return;
            }
        }
    }

    // Reset per-tick engagement flags
    for (_, mut p, _, _, _, _) in &mut players {
        p.is_engaged_blocking = false;
        p.engaged_face_dir = Vec3::ZERO;
        p.is_wrapping_carrier = false;
    }

    let ball_world_pos = ball_q.single().map_or(Vec3::ZERO, |tf| tf.translation);
    let qb_world_pos = snaps
        .iter()
        .find(|s| s.team == possession && s.is_qb)
        .map(|s| s.pos);
    let qb_holds_ball = carrier_entity
        .is_some_and(|ce| snaps.iter().any(|s| s.entity == ce && s.is_qb));
    let qb_has_thrown = officiating.ledger.qb_release_time.is_some()
        || officiating.ledger.pass_in_flight
        || snaps
            .iter()
            .any(|s| s.team == possession && s.is_qb && s.has_thrown_or_handed_off);
    let carrier_past_los = carrier_entity
        .and_then(|ce| snaps.iter().find(|s| s.entity == ce))
        .is_some_and(|c| {
            z_to_offense_yard(c.pos.z, possession) > match_state.rules.line_of_scrimmage_yd + 0.5
        });

    let mut force_accum: Vec<(Entity, Vec3)> = Vec::new();
    let mut impulse_accum: Vec<(Entity, Vec3)> = Vec::new();
    let mut engaged_entities: Vec<(Entity, Vec3, Entity)> = Vec::new();
    let mut trench_action_updates: Vec<(Entity, TrenchActionKind, f32, bool)> = Vec::new();
    let mut trench_leverage_updates: Vec<(Entity, f32)> = Vec::new();
    let mut trench_impact_updates: Vec<(Entity, f32)> = Vec::new();
    let mut trench_pad_pop_intensity: f32 = 0.0;
    let mut stagger_updates: Vec<(Entity, f32)> = Vec::new();
    let mut cooldown_updates: Vec<(Entity, f32)> = Vec::new();
    let mut shed_updates: Vec<(Entity, f32)> = Vec::new();
    let mut rush_timer_updates: Vec<(Entity, f32)> = Vec::new();
    let mut new_wrappers: Vec<(Entity, Entity)> = Vec::new();
    let mut ragdoll_triggers: Vec<ActivateRagdollMessage> = Vec::new();
    let mut cause_fumble_team: Option<TeamSide> = None;
    let mut cause_fumble_by: Option<Entity> = None;

    let non_qb_carrier_pos = carrier_entity.and_then(|ce| {
        snaps
            .iter()
            .find(|s| s.entity == ce && !s.is_qb)
            .map(|s| s.pos)
    });

    for (i, a) in snaps.iter().enumerate() {
        if (a.knocked_down || a.ragdoll_active) && !a.sliding_dive_tackler {
            continue;
        }
        for b in snaps.iter().skip(i + 1) {
            if (b.knocked_down || b.ragdoll_active) && !b.sliding_dive_tackler {
                continue;
            }

            // Same-team handoff mesh slip: never let a live ball carrier snag on their own QB's
            // capsule during/right after a handoff! Smoothly yield the QB sideways out of the lane.
            if a.team == b.team {
                let involves_handoff_qb = (carrier_entity == Some(a.entity)
                    && b.is_qb
                    && (b.has_thrown_or_handed_off || b.handoff_grace_timer > 0.0 || a.handoff_grace_timer > 0.0))
                    || (carrier_entity == Some(b.entity)
                        && a.is_qb
                        && (a.has_thrown_or_handed_off || a.handoff_grace_timer > 0.0 || b.handoff_grace_timer > 0.0));
                if involves_handoff_qb {
                    let (carrier, qb) = if carrier_entity == Some(a.entity) {
                        (a, b)
                    } else {
                        (b, a)
                    };
                    let delta = qb.pos - carrier.pos;
                    let horiz = Vec3::new(delta.x, 0.0, delta.z);
                    let dist = horiz.length();
                    if dist < 1.32 && dist > 1e-4 {
                        let c_horiz_vel = Vec3::new(carrier.vel.x, 0.0, carrier.vel.z);
                        let carry_dir = if c_horiz_vel.length_squared() > 0.25 {
                            c_horiz_vel.normalize()
                        } else {
                            carrier.forward.normalize_or_zero()
                        };
                        let right = Vec3::new(-carry_dir.z, 0.0, carry_dir.x);
                        let side_sign = if horiz.dot(right) >= 0.0 { 1.0 } else { -1.0 };
                        let qb_yield_dir = (right * side_sign * 1.25 - carry_dir * 0.35)
                            .normalize_or_zero();
                        let proximity = ((1.32 - dist) / 1.32).clamp(0.25, 1.0);
                        force_accum.push((qb.entity, qb_yield_dir * (1450.0 * proximity)));
                        if dist < 0.98 {
                            // Gentle tangential slip so capsule friction never pins the carrier
                            force_accum.push((
                                carrier.entity,
                                (-right * side_sign * 0.75 + carry_dir * 0.65).normalize_or_zero()
                                    * (520.0 * proximity),
                            ));
                        }
                    }
                }
                continue;
            }

            // A sliding diving ragdoll only participates in tripping the live ball carrier
            let involves_carrier =
                carrier_entity == Some(a.entity) || carrier_entity == Some(b.entity);
            if (a.sliding_dive_tackler || b.sliding_dive_tackler) && !involves_carrier {
                continue;
            }

            let delta = b.pos - a.pos;
            let horiz = Vec3::new(delta.x, 0.0, delta.z);
            let dist = horiz.length();
            if dist > 1.55 || dist < 1e-4 {
                continue;
            }
            let dir_ab = horiz / dist;

            // --- CASE 1: Ball Carrier Tackle Resolution ---
            let (carrier_opt, tackler_opt, dir_t_to_c) = if carrier_entity == Some(a.entity) {
                (Some(a), Some(b), -dir_ab)
            } else if carrier_entity == Some(b.entity) {
                (Some(b), Some(a), dir_ab)
            } else {
                (None, None, Vec3::ZERO)
            };

            if let (Some(carrier), Some(tackler)) = (carrier_opt, tackler_opt) {
                if carrier.knocked_down || carrier.ragdoll_active || tackler.staggered {
                    continue;
                }
                if carrier.qb_slide_active {
                    continue;
                }
                let is_diving_tackle =
                    tackler.diving == Some(DiveKind::Tackle) || tackler.sliding_dive_tackler;
                let is_hit_stick = tackler.active_skill == Some(SkillMoveKind::HitStick);
                let is_strip = tackler.active_skill == Some(SkillMoveKind::StripAttempt);
                let carrier_evading = carrier.evasion_window > 0.0;
                let carrier_power = matches!(
                    carrier.active_skill,
                    Some(SkillMoveKind::StiffArm | SkillMoveKind::Truck)
                );

                let base_reach = if is_diving_tackle {
                    1.42
                } else if is_hit_stick {
                    1.46
                } else if tackler.shove || is_strip {
                    1.38
                } else {
                    1.08
                };
                let reach = if carrier_evading {
                    base_reach * 0.70
                } else {
                    base_reach
                };

                if dist <= reach {
                    let rel_vel = tackler.vel - carrier.vel;
                    let closing_speed = rel_vel.dot(dir_t_to_c).max(0.0);
                    let facing_align = tackler.forward.dot(dir_t_to_c).clamp(-0.4, 1.0);

                    if carrier_evading && !is_diving_tackle && dist > 0.68 {
                        impulse_accum.push((tackler.entity, dir_t_to_c * 145.0));
                        stagger_updates.push((tackler.entity, 0.65));
                        cooldown_updates.push((tackler.entity, 0.72));
                        continue;
                    }

                    let hit_momentum = tackler.attrs.mass_kg * (closing_speed + 2.2);
                    let tackle_mult = if is_hit_stick {
                        1.48
                    } else if is_diving_tackle {
                        1.42
                    } else if is_strip {
                        0.82
                    } else if tackler.shove {
                        1.32
                    } else {
                        1.0
                    };
                    let evasion_penalty = if carrier_evading { 0.56 } else { 1.0 };
                    let tackle_score = hit_momentum
                        * (0.68 + tackler.attrs.tackle_power / 120.0)
                        * (0.65 + 0.45 * facing_align.max(0.0))
                        * tackle_mult
                        * evasion_penalty;

                    let power_bonus = if carrier_power {
                        1.34 + (carrier.attrs.strength - 70.0).max(0.0) * 0.008
                    } else {
                        1.0
                    };
                    let resist_score = carrier.attrs.mass_kg
                        * (3.7 + carrier.attrs.strength / 52.0 + carrier.attrs.agility / 85.0)
                        * if carrier.staggered { 0.62 } else { 1.0 }
                        * power_bonus;

                    if is_strip && dist < 1.25 {
                        let mut rng = rand::rng();
                        let strip_prob = (0.14 - (carrier.attrs.strength - 75.0).max(0.0) * 0.002)
                            .clamp(0.07, 0.17);
                        if rng.random::<f32>() < strip_prob {
                            cause_fumble_team = Some(carrier.team);
                            cause_fumble_by = Some(tackler.entity);
                        }
                    }

                    if (is_diving_tackle
                        || (is_hit_stick && closing_speed > 3.2 && tackle_score >= resist_score * 0.96)
                        || (closing_speed > 5.4 && tackle_score >= resist_score * 1.08))
                        && !ragdoll_triggers.iter().any(|m| m.player == carrier.entity)
                    {
                        let hit_y = if is_diving_tackle { 0.50 } else { 1.28 };
                        let hit_dir = (dir_t_to_c + Vec3::Y * 0.10).normalize();
                        let hit_mag = (hit_momentum * if is_hit_stick { 1.05 } else { 0.85 })
                            .clamp(360.0, 1080.0);

                        if is_hit_stick {
                            if let Some(ref mut aud) = audio {
                                aud.play_heavy_hit(1.35);
                            }
                        }
                        ragdoll_triggers.push(ActivateRagdollMessage {
                            player: carrier.entity,
                            initial_vel: carrier.vel,
                            impact: Some((hit_dir * hit_mag, hit_y)),
                            touched_by_opponent: true,
                        });

                        if !tackler.ragdoll_active {
                            ragdoll_triggers.push(ActivateRagdollMessage {
                                player: tackler.entity,
                                initial_vel: tackler.vel * 0.7 + dir_t_to_c * 1.5,
                                impact: Some((-hit_dir * (hit_mag * 0.30), 0.90)),
                                touched_by_opponent: true,
                            });
                        }

                        if !is_diving_tackle
                            && ((is_hit_stick && closing_speed > 4.4)
                                || (closing_speed > 8.8 && hit_momentum > 1050.0))
                        {
                            let mut rng = rand::rng();
                            let base_p = if is_hit_stick {
                                if carrier.is_qb { 0.14 } else { 0.11 }
                            } else if carrier.is_qb {
                                0.045
                            } else {
                                0.035
                            };
                            let fumble_prob = (base_p
                                - (carrier.attrs.strength - 75.0).max(0.0) * 0.0012)
                                .clamp(0.018, 0.15);
                            if rng.random::<f32>() < fumble_prob {
                                cause_fumble_team = Some(carrier.team);
                                cause_fumble_by = Some(tackler.entity);
                            }
                        }
                    } else if tackle_score >= resist_score * 0.65 || (dist < 0.78 && !carrier_power) {
                        new_wrappers.push((carrier.entity, tackler.entity));
                    } else {
                        if carrier_power && resist_score >= tackle_score * 1.18 && !tackler.ragdoll_active {
                            ragdoll_triggers.push(ActivateRagdollMessage {
                                player: tackler.entity,
                                initial_vel: tackler.vel * 0.3 - dir_t_to_c * 3.2,
                                impact: Some((-dir_t_to_c * 380.0, 1.15)),
                                touched_by_opponent: false,
                            });
                        } else {
                            impulse_accum.push((carrier.entity, dir_t_to_c * 145.0));
                            impulse_accum.push((tackler.entity, -dir_t_to_c * 240.0));
                            stagger_updates.push((tackler.entity, 0.62));
                        }
                        stagger_updates.push((carrier.entity, if carrier_power { 0.08 } else { 0.20 }));
                        cooldown_updates.push((tackler.entity, 0.78));
                    }
                }
                continue;
            }

            // --- CASE 2: Trench Blocking, Pass-Rush Shed Moves, Run-Hole Wash & Fair DPI/RTP ---
            if dist <= 1.24 {
                let rel_v = b.vel - a.vel;
                let closing = (-rel_v).dot(dir_ab).max(0.0);
                let pass_airborne =
                    officiating.ledger.pass_in_flight && !officiating.ledger.pass_tipped;

                // Only engage trench blocking when at least one player is an actual blocker
                // (or an offensive player downfield blocking for a live ball carrier past LOS).
                // WRs running pass routes against DBs stay fluid and NEVER get glued into BlockEngage,
                // and a QB who has already released the ball is never dragged into trench blocking!
                let involves_post_throw_qb = qb_has_thrown && (a.is_qb || b.is_qb);
                let active_trench_block = !involves_post_throw_qb
                    && a.shed_timer <= 0.0
                    && b.shed_timer <= 0.0
                    && (a.is_blocking_role
                        || b.is_blocking_role
                        || (carrier_past_los && !pass_airborne));

                if !active_trench_block {
                    // Check blatant Pass Interference ONLY on receivers near the targeted pass (3.2..11.0m
                    // from ball — never decoy WRs across the field or bang-bang plays on the ball!)
                    // Requires a deliberate shove/hit OR an extreme high-speed non-ball-playing collision.
                    let b_ball_dist = b.pos.distance(ball_world_pos);
                    let a_ball_dist = a.pos.distance(ball_world_pos);
                    let a_to_ball = Vec3::new(
                        ball_world_pos.x - a.pos.x,
                        0.0,
                        ball_world_pos.z - a.pos.z,
                    )
                    .normalize_or_zero();
                    let b_to_ball = Vec3::new(
                        ball_world_pos.x - b.pos.x,
                        0.0,
                        ball_world_pos.z - b.pos.z,
                    )
                    .normalize_or_zero();
                    let a_playing_ball = a.forward.dot(a_to_ball) > 0.45;
                    let b_playing_ball = b.forward.dot(b_to_ball) > 0.45;

                    let mut rng = rand::rng();
                    let a_deliberate_pi = pass_airborne
                        && b.is_eligible_receiver
                        && b_ball_dist > 3.2
                        && b_ball_dist < 11.0
                        && a.shove
                        && a.cooldown <= 0.0
                        && rng.random::<f32>() < 0.65;
                    let a_collision_pi = pass_airborne
                        && b.is_eligible_receiver
                        && b_ball_dist > 3.4
                        && b_ball_dist < 9.5
                        && !a_playing_ball
                        && closing > 8.2
                        && dist < 0.72
                        && rng.random::<f32>() < 0.08;
                    let a_blatant_pi = a_deliberate_pi || a_collision_pi;

                    let b_deliberate_pi = pass_airborne
                        && a.is_eligible_receiver
                        && a_ball_dist > 3.2
                        && a_ball_dist < 11.0
                        && b.shove
                        && b.cooldown <= 0.0
                        && rng.random::<f32>() < 0.65;
                    let b_collision_pi = pass_airborne
                        && a.is_eligible_receiver
                        && a_ball_dist > 3.4
                        && a_ball_dist < 9.5
                        && !b_playing_ball
                        && closing > 8.2
                        && dist < 0.72
                        && rng.random::<f32>() < 0.08;
                    let b_blatant_pi = b_deliberate_pi || b_collision_pi;

                    let a_hits_qb = b.is_qb
                        && ((a.shove && a.cooldown <= 0.0 && dist < 1.05)
                            || (closing > 3.8 && dist < 0.92));
                    let b_hits_qb = a.is_qb
                        && ((b.shove && b.cooldown <= 0.0 && dist < 1.05)
                            || (closing > 3.8 && dist < 0.92));

                    if a_blatant_pi || a_hits_qb {
                        off_writer.write(OfficiatingEventMessage(PlayEvent::PlayerHardContact {
                            hitter_team: a.team,
                            victim_team: b.team,
                            victim_is_qb: b.is_qb,
                            victim_is_eligible_receiver: b.is_eligible_receiver,
                            victim_offense_yard: z_to_offense_yard(b.pos.z, possession),
                            play_time: play_clock.live_elapsed,
                            world_pos: b.pos.to_array(),
                        }));
                    }
                    if b_blatant_pi || b_hits_qb {
                        off_writer.write(OfficiatingEventMessage(PlayEvent::PlayerHardContact {
                            hitter_team: b.team,
                            victim_team: a.team,
                            victim_is_qb: a.is_qb,
                            victim_is_eligible_receiver: a.is_eligible_receiver,
                            victim_offense_yard: z_to_offense_yard(a.pos.z, possession),
                            play_time: play_clock.live_elapsed,
                            world_pos: a.pos.to_array(),
                        }));
                    }
                    continue;
                }

                // Compute authentic angled facing directions (NEVER sterile nose-to-nose mirroring!):
                // - Run reach-blockers angle their hips toward their wash direction to turn the DL's shoulders.
                // - Pass blockers stay squared slightly toward the rusher's outside shoulder.
                let a_face = if let Some(wash) = a.run_block_push {
                    if a.run_block_lateral > 0.50 {
                        (dir_ab * 0.62 + wash * 0.38).normalize_or_zero()
                    } else {
                        dir_ab
                    }
                } else {
                    dir_ab
                };
                let b_face = if let Some(wash) = b.run_block_push {
                    if b.run_block_lateral > 0.50 {
                        (-dir_ab * 0.62 + wash * 0.38).normalize_or_zero()
                    } else {
                        -dir_ab
                    }
                } else {
                    -dir_ab
                };
                engaged_entities.push((a.entity, a_face, b.entity));
                engaged_entities.push((b.entity, b_face, a.entity));

                let a_is_offense = a.team == possession;
                let a_power = if a_is_offense {
                    a.attrs.block_power * 0.62 + a.attrs.strength * 0.38
                } else {
                    a.attrs.strength * 0.55 + a.attrs.tackle_power * 0.45
                };
                let b_power = if !a_is_offense {
                    b.attrs.block_power * 0.62 + b.attrs.strength * 0.38
                } else {
                    b.attrs.strength * 0.55 + b.attrs.tackle_power * 0.45
                };

                let a_align = a.forward.dot(dir_ab).clamp(0.25, 1.0);
                let b_align = b.forward.dot(-dir_ab).clamp(0.25, 1.0);

                // Off-the-ball drive-block burst on Run plays + Double-Team Combo-Block amplification!
                let run_drive_window = play_clock.live_elapsed < 2.6;
                let a_double_team = a_is_offense
                    && snaps.iter().any(|tm| {
                        tm.team == a.team
                            && tm.entity != a.entity
                            && !tm.knocked_down
                            && tm.is_blocking_role
                            && tm.pos.distance(b.pos) < 1.38
                    });
                let b_double_team = !a_is_offense
                    && snaps.iter().any(|tm| {
                        tm.team == b.team
                            && tm.entity != b.entity
                            && !tm.knocked_down
                            && tm.is_blocking_role
                            && tm.pos.distance(a.pos) < 1.38
                    });

                let a_run_bonus = if a.run_block_push.is_some() && run_drive_window {
                    if a_double_team { 1.62 } else { 1.42 }
                } else if a_double_team {
                    1.28
                } else {
                    1.0
                };
                let b_run_bonus = if b.run_block_push.is_some() && run_drive_window {
                    if b_double_team { 1.62 } else { 1.42 }
                } else if b_double_team {
                    1.28
                } else {
                    1.0
                };

                let a_is_bulling = !a_is_offense
                    && (a.active_skill == Some(SkillMoveKind::PassRushBull)
                        || a.dl_rush_style == DlRushStyle::PowerBull);
                let b_is_bulling = a_is_offense
                    && (b.active_skill == Some(SkillMoveKind::PassRushBull)
                        || b.dl_rush_style == DlRushStyle::PowerBull);

                let a_leverage = a_power
                    * (a.attrs.mass_kg / 115.0)
                    * (0.72 + 0.34 * a_align)
                    * a_run_bonus
                    * if a_is_bulling { 1.18 } else { 1.0 }
                    * if a.low_pad { 1.14 } else { 1.0 }
                    * if a.shove && a.cooldown <= 0.0 { 1.42 } else { 1.0 };
                let b_leverage = b_power
                    * (b.attrs.mass_kg / 115.0)
                    * (0.72 + 0.34 * b_align)
                    * b_run_bonus
                    * if b_is_bulling { 1.18 } else { 1.0 }
                    * if b.low_pad { 1.14 } else { 1.0 }
                    * if b.shove && b.cooldown <= 0.0 { 1.42 } else { 1.0 };

                let adv_a = ((a_leverage - b_leverage) / (a_leverage + b_leverage).max(1.0))
                    .clamp(-1.0, 1.0);
                trench_leverage_updates.push((a.entity, adv_a));
                trench_leverage_updates.push((b.entity, -adv_a));

                // Directional Run-Block Wash: push defender sideways/downfield out of the rushing lane!
                let (push_dir_ab, extra_wash) = if let Some(wash) = a.run_block_push {
                    let wt = if a.run_block_lateral > 0.50 { 0.65 } else { 0.52 };
                    ((dir_ab * (1.0 - wt) + wash * wt).normalize_or_zero(), 390.0)
                } else if let Some(wash) = b.run_block_push {
                    let wt = if b.run_block_lateral > 0.50 { 0.65 } else { 0.52 };
                    ((dir_ab * (1.0 - wt) - wash * wt).normalize_or_zero(), -390.0)
                } else if a_is_bulling && !b_is_bulling {
                    (dir_ab, 320.0)
                } else if b_is_bulling && !a_is_bulling {
                    (dir_ab, -320.0)
                } else {
                    (dir_ab, 0.0)
                };

                // FIXED TRENCH PHYSICS:
                // 1. Clean shoulder-pad standoff repulsion (`target_sep = 0.88m`) — NEVER pulls capsules together!
                // 2. Anisotropic damping: firm along pad normal (`200.0`), LIGHT tangentially (`42.0`)
                //    so edge rushers can corner the arc, OTs ride them upfield, and DTs slip laterally!
                // 3. Asymmetric leverage drive: winner drives THROUGH the loser instead of stalemating!
                let target_sep = 0.88;
                let sep_force = if dist < target_sep {
                    (target_sep - dist) * 1650.0
                } else {
                    0.0
                };
                let v_norm = rel_v.dot(dir_ab);
                let v_tang = rel_v - dir_ab * v_norm;
                let aniso_damp = dir_ab * (v_norm * 200.0) + v_tang * 42.0;

                let net_push = (a_leverage - b_leverage) * 32.0 + extra_wash;
                let (push_on_b, push_on_a) = if net_push >= 0.0 {
                    (push_dir_ab * net_push, -push_dir_ab * (net_push * 0.42))
                } else {
                    (push_dir_ab * (net_push * 0.42), -push_dir_ab * net_push)
                };

                force_accum.push((b.entity, dir_ab * sep_force + push_on_b - aniso_damp));
                force_accum.push((a.entity, -dir_ab * sep_force + push_on_a + aniso_damp));

                // --- INITIAL CONTACT SHOCK PUNCH & DISTINCT ASYMMETRIC TRENCH ROLES ---
                let fresh_clash = a.trench_engage_time <= 0.02 || b.trench_engage_time <= 0.02;
                if fresh_clash && closing > 0.9 {
                    trench_impact_updates.push((a.entity, 0.18));
                    trench_impact_updates.push((b.entity, 0.18));
                    trench_pad_pop_intensity =
                        trench_pad_pop_intensity.max((0.34 + closing * 0.06).clamp(0.34, 0.68));
                }

                // Assign distinct, authentic OL vs DL animations (NEVER mirrored hand-holding!)
                let assign_role_anim = |me: &Snap,
                                        opp: &Snap,
                                        me_is_off: bool,
                                        me_adv: f32,
                                        dir_me_to_opp: Vec3,
                                        opp_bulling: bool,
                                        trench_action_updates: &mut Vec<(Entity, TrenchActionKind, f32, bool)>,
                                        impulse_accum: &mut Vec<(Entity, Vec3)>| {
                    // Don't interrupt an active one-shot combat strike (Punch, Swim, Rip, Spin, Stagger)
                    if me.trench_action_timer > 0.0 {
                        return;
                    }
                    if me_is_off {
                        if let Some(wash) = me.run_block_push {
                            let kind = if me.run_block_lateral > 0.50 {
                                TrenchActionKind::OlReachBlock
                            } else {
                                TrenchActionKind::OlRunDrive
                            };
                            if fresh_clash && play_clock.live_elapsed < 2.2 {
                                impulse_accum.push((
                                    opp.entity,
                                    (dir_me_to_opp * 0.5 + wash * 0.5).normalize_or_zero()
                                        * (1.20 * opp.attrs.mass_kg),
                                ));
                            }
                            trench_action_updates.push((me.entity, kind, 0.0, false));
                        } else if fresh_clash {
                            // Pass-Pro VIOLENT INITIAL INSIDE PUNCH to shock the rusher's momentum!
                            impulse_accum
                                .push((opp.entity, dir_me_to_opp * (1.35 * opp.attrs.mass_kg)));
                            trench_action_updates.push((
                                me.entity,
                                TrenchActionKind::OlPassPunch,
                                0.38,
                                true,
                            ));
                        } else if opp_bulling || me_adv < -0.16 {
                            // Sinking hips ultra-low into the chair to anchor against power bull rush!
                            trench_action_updates.push((
                                me.entity,
                                TrenchActionKind::OlAnchorRecoil,
                                0.0,
                                false,
                            ));
                        } else {
                            // Active independent hand-reset & pocket mirroring!
                            trench_action_updates.push((
                                me.entity,
                                TrenchActionKind::OlPassMirror,
                                0.0,
                                false,
                            ));
                        }
                    } else {
                        // Defensive lineman / rusher: Bull Rush (long-arm power) vs active Hand-Fighting!
                        let dl_kind = if (me.dl_rush_style == DlRushStyle::PowerBull
                            || me.active_skill == Some(SkillMoveKind::PassRushBull))
                            && non_qb_carrier_pos.is_none()
                        {
                            TrenchActionKind::DlBullRush
                        } else {
                            TrenchActionKind::DlHandFight
                        };
                        trench_action_updates.push((me.entity, dl_kind, 0.0, false));
                    }
                };

                assign_role_anim(
                    a,
                    b,
                    a_is_offense,
                    adv_a,
                    dir_ab,
                    b_is_bulling,
                    &mut trench_action_updates,
                    &mut impulse_accum,
                );
                assign_role_anim(
                    b,
                    a,
                    !a_is_offense,
                    -adv_a,
                    -dir_ab,
                    a_is_bulling,
                    &mut trench_action_updates,
                    &mut impulse_accum,
                );

                // --- PASS-RUSH SHED MOVES (Swim / Dip-Rip / Spin / Bull!) so DL visibly break free! ---
                let (rusher_opt, blocker_opt, r_to_b) = if a.is_pass_rusher && b.is_pass_blocker {
                    (Some(a), Some(b), dir_ab)
                } else if b.is_pass_rusher && a.is_pass_blocker {
                    (Some(b), Some(a), -dir_ab)
                } else {
                    (None, None, Vec3::ZERO)
                };
                if let (Some(rusher), Some(blocker)) = (rusher_opt, blocker_opt) {
                    let manual_rush = matches!(
                        rusher.active_skill,
                        Some(
                            SkillMoveKind::PassRushSwimLeft
                                | SkillMoveKind::PassRushSwimRight
                                | SkillMoveKind::PassRushBull
                                | SkillMoveKind::PassRushRipLeft
                                | SkillMoveKind::PassRushRipRight
                                | SkillMoveKind::PassRushSpin
                        )
                    );
                    if qb_holds_ball
                        && !qb_has_thrown
                        && ((manual_rush && rusher.rush_move_timer <= 0.75)
                            || (rusher.rush_move_timer <= 0.0 && play_clock.live_elapsed > 1.35))
                    {
                        let mut rng = rand::rng();
                        let dl_skill = (rusher.attrs.strength
                            + rusher.attrs.agility
                            + rusher.attrs.tackle_power)
                            / 3.0;
                        let ol_skill = (blocker.attrs.block_power + blocker.attrs.strength) / 2.0;
                        let time_collapse =
                            ((play_clock.live_elapsed - 2.35).max(0.0) * 0.14).min(0.45);
                        let manual_bonus = if manual_rush { 0.36 } else { 0.0 };
                        let shed_prob =
                            (0.20 + (dl_skill - ol_skill) * 0.010 + time_collapse + manual_bonus)
                                .clamp(0.12, 0.86);

                        let side = Vec3::new(-r_to_b.z, 0.0, r_to_b.x);
                        let to_qb = qb_world_pos
                            .map(|qp| {
                                Vec3::new(qp.x - rusher.pos.x, 0.0, qp.z - rusher.pos.z)
                                    .normalize_or_zero()
                            })
                            .unwrap_or(r_to_b);
                        // Pick which lateral side moves closer to the QB (or outside hoop for edge rip)
                        let qb_side_sign = if side.dot(to_qb) >= 0.0 { 1.0 } else { -1.0 };

                        if rng.random::<f32>() < shed_prob {
                            // Choose authentic pass-rush move: manual skill OR position-authentic AI move!
                            let chosen_move = match rusher.active_skill {
                                Some(SkillMoveKind::PassRushBull) => TrenchActionKind::DlBullRush,
                                Some(SkillMoveKind::PassRushSwimLeft) => {
                                    TrenchActionKind::DlSwimLeft
                                }
                                Some(SkillMoveKind::PassRushSwimRight) => {
                                    TrenchActionKind::DlSwimRight
                                }
                                Some(SkillMoveKind::PassRushRipLeft) => TrenchActionKind::DlRipLeft,
                                Some(SkillMoveKind::PassRushRipRight) => {
                                    TrenchActionKind::DlRipRight
                                }
                                Some(SkillMoveKind::PassRushSpin) => TrenchActionKind::DlSpinMove,
                                _ => match rusher.dl_rush_style {
                                    DlRushStyle::PowerBull => TrenchActionKind::DlBullRush,
                                    DlRushStyle::CounterSpin => TrenchActionKind::DlSpinMove,
                                    DlRushStyle::EdgeDipRip => {
                                        if qb_side_sign < 0.0 {
                                            TrenchActionKind::DlRipLeft
                                        } else {
                                            TrenchActionKind::DlRipRight
                                        }
                                    }
                                    DlRushStyle::FinesseSwim | DlRushStyle::HandFight => {
                                        if rusher.is_edge_rusher && rng.random::<f32>() < 0.45 {
                                            if qb_side_sign < 0.0 {
                                                TrenchActionKind::DlRipLeft
                                            } else {
                                                TrenchActionKind::DlRipRight
                                            }
                                        } else if qb_side_sign < 0.0 {
                                            TrenchActionKind::DlSwimLeft
                                        } else {
                                            TrenchActionKind::DlSwimRight
                                        }
                                    }
                                },
                            };

                            match chosen_move {
                                TrenchActionKind::DlBullRush => {
                                    impulse_accum.push((
                                        blocker.entity,
                                        r_to_b * (2.6 * blocker.attrs.mass_kg),
                                    ));
                                    impulse_accum.push((
                                        rusher.entity,
                                        to_qb * (2.0 * rusher.attrs.mass_kg),
                                    ));
                                    trench_action_updates.push((
                                        rusher.entity,
                                        TrenchActionKind::DlBullRush,
                                        0.52,
                                        true,
                                    ));
                                    trench_action_updates.push((
                                        blocker.entity,
                                        TrenchActionKind::OlAnchorRecoil,
                                        0.52,
                                        true,
                                    ));
                                    shed_updates.push((rusher.entity, 0.58));
                                    stagger_updates.push((blocker.entity, 0.45));
                                }
                                TrenchActionKind::DlSpinMove => {
                                    let spin_dir =
                                        (side * qb_side_sign * 0.65 + to_qb * 0.76)
                                            .normalize_or_zero();
                                    impulse_accum.push((
                                        rusher.entity,
                                        spin_dir * (2.8 * rusher.attrs.mass_kg),
                                    ));
                                    impulse_accum.push((
                                        blocker.entity,
                                        -side * qb_side_sign * (1.4 * blocker.attrs.mass_kg),
                                    ));
                                    trench_action_updates.push((
                                        rusher.entity,
                                        TrenchActionKind::DlSpinMove,
                                        0.54,
                                        true,
                                    ));
                                    trench_action_updates.push((
                                        blocker.entity,
                                        TrenchActionKind::Staggered,
                                        0.45,
                                        true,
                                    ));
                                    shed_updates.push((rusher.entity, 0.85));
                                    stagger_updates.push((blocker.entity, 0.45));
                                }
                                TrenchActionKind::DlRipLeft | TrenchActionKind::DlRipRight => {
                                    let dir_sign = if chosen_move == TrenchActionKind::DlRipLeft {
                                        -1.0
                                    } else {
                                        1.0
                                    };
                                    let rip_dir = (side * dir_sign * 0.58 + to_qb * 0.82)
                                        .normalize_or_zero();
                                    impulse_accum.push((
                                        rusher.entity,
                                        rip_dir * (2.7 * rusher.attrs.mass_kg),
                                    ));
                                    impulse_accum.push((
                                        blocker.entity,
                                        -side * dir_sign * (1.2 * blocker.attrs.mass_kg),
                                    ));
                                    trench_action_updates.push((
                                        rusher.entity,
                                        chosen_move,
                                        0.52,
                                        true,
                                    ));
                                    trench_action_updates.push((
                                        blocker.entity,
                                        TrenchActionKind::Staggered,
                                        0.42,
                                        true,
                                    ));
                                    shed_updates.push((rusher.entity, 0.82));
                                    stagger_updates.push((blocker.entity, 0.40));
                                }
                                _ => {
                                    // Swim Left or Right!
                                    let dir_sign = if chosen_move == TrenchActionKind::DlSwimLeft {
                                        -1.0
                                    } else {
                                        1.0
                                    };
                                    let swim_dir = (side * dir_sign * 0.76 + to_qb * 0.65)
                                        .normalize_or_zero();
                                    impulse_accum.push((
                                        rusher.entity,
                                        swim_dir * (2.6 * rusher.attrs.mass_kg),
                                    ));
                                    impulse_accum.push((
                                        blocker.entity,
                                        -side * dir_sign * (1.4 * blocker.attrs.mass_kg),
                                    ));
                                    trench_action_updates.push((
                                        rusher.entity,
                                        chosen_move,
                                        0.52,
                                        true,
                                    ));
                                    trench_action_updates.push((
                                        blocker.entity,
                                        TrenchActionKind::Staggered,
                                        0.42,
                                        true,
                                    ));
                                    shed_updates.push((rusher.entity, 0.80));
                                    stagger_updates.push((blocker.entity, 0.42));
                                }
                            }
                            trench_impact_updates.push((rusher.entity, 0.16));
                            trench_impact_updates.push((blocker.entity, 0.22));
                            trench_pad_pop_intensity = trench_pad_pop_intensity.max(0.56);
                            rush_timer_updates.push((rusher.entity, 1.55));
                        } else {
                            // OL STONES THE RUSH MOVE: crisp counter re-punch jolting the rusher!
                            impulse_accum
                                .push((rusher.entity, -r_to_b * (1.55 * rusher.attrs.mass_kg)));
                            trench_action_updates.push((
                                blocker.entity,
                                TrenchActionKind::OlPassPunch,
                                0.36,
                                true,
                            ));
                            trench_impact_updates.push((rusher.entity, 0.18));
                            trench_pad_pop_intensity = trench_pad_pop_intensity.max(0.40);
                            rush_timer_updates.push((rusher.entity, rng.random_range(0.90..1.35)));
                        }
                    }
                }

                // --- RUN-DEFENSE STACK-AND-SHED! Engaged DL throws off blocker as RB nears the hole! ---
                if let Some(rb_pos) = non_qb_carrier_pos {
                    let (dl_opt, ol_opt, d_to_o) = if !a_is_offense && b.run_block_push.is_some() {
                        (Some(a), Some(b), dir_ab)
                    } else if a_is_offense && a.run_block_push.is_some() {
                        (Some(b), Some(a), -dir_ab)
                    } else {
                        (None, None, Vec3::ZERO)
                    };
                    if let (Some(dl), Some(ol)) = (dl_opt, ol_opt) {
                        let rb_dist = dl.pos.distance(rb_pos);
                        if rb_dist < 5.0 && dl.rush_move_timer <= 0.0 && play_clock.live_elapsed > 1.05
                        {
                            let mut rng = rand::rng();
                            let dl_shed_skill =
                                (dl.attrs.strength + dl.attrs.tackle_power) * 0.5;
                            let ol_hold_skill = (ol.attrs.block_power + ol.attrs.strength) * 0.5;
                            let prox_bonus = ((5.0 - rb_dist) / 5.0) * 0.24;
                            let prob = (0.20 + (dl_shed_skill - ol_hold_skill) * 0.011 + prox_bonus)
                                .clamp(0.12, 0.74);
                            if rng.random::<f32>() < prob {
                                let side = Vec3::new(-d_to_o.z, 0.0, d_to_o.x);
                                let to_rb = Vec3::new(
                                    rb_pos.x - dl.pos.x,
                                    0.0,
                                    rb_pos.z - dl.pos.z,
                                )
                                .normalize_or_zero();
                                let sgn = if side.dot(to_rb) >= 0.0 { 1.0 } else { -1.0 };
                                let shed_anim = if sgn < 0.0 {
                                    TrenchActionKind::DlSwimLeft
                                } else {
                                    TrenchActionKind::DlSwimRight
                                };
                                let burst = (side * sgn * 0.65 + to_rb * 0.75).normalize_or_zero();
                                impulse_accum.push((dl.entity, burst * (2.5 * dl.attrs.mass_kg)));
                                impulse_accum
                                    .push((ol.entity, -side * sgn * (1.3 * ol.attrs.mass_kg)));
                                trench_action_updates.push((dl.entity, shed_anim, 0.46, true));
                                trench_action_updates.push((
                                    ol.entity,
                                    TrenchActionKind::Staggered,
                                    0.38,
                                    true,
                                ));
                                shed_updates.push((dl.entity, 0.74));
                                stagger_updates.push((ol.entity, 0.34));
                                trench_impact_updates.push((ol.entity, 0.16));
                                rush_timer_updates.push((dl.entity, 1.45));
                            } else {
                                rush_timer_updates
                                    .push((dl.entity, rng.random_range(0.75..1.15)));
                            }
                        }
                    }
                }

                // Trench Pancake Block! Overwhelming leverage + shove/impact sends defeated blocker/defender sprawling!
                let a_pancakes_b = (a.is_lineman || a.shove)
                    && a.cooldown <= 0.0
                    && a_leverage > b_leverage * 1.56
                    && (a.shove || closing > 3.0);
                let b_pancakes_a = (b.is_lineman || b.shove)
                    && b.cooldown <= 0.0
                    && b_leverage > a_leverage * 1.56
                    && (b.shove || closing > 3.0);

                // Roughing the Passer check if a blocker/rusher slams the QB after release
                if b.is_qb
                    && (a_pancakes_b
                        || (a.shove && a.cooldown <= 0.0 && dist < 1.05)
                        || (closing > 3.8 && dist < 0.92))
                {
                    off_writer.write(OfficiatingEventMessage(PlayEvent::PlayerHardContact {
                        hitter_team: a.team,
                        victim_team: b.team,
                        victim_is_qb: true,
                        victim_is_eligible_receiver: false,
                        victim_offense_yard: z_to_offense_yard(b.pos.z, possession),
                        play_time: play_clock.live_elapsed,
                        world_pos: b.pos.to_array(),
                    }));
                }
                if a.is_qb
                    && (b_pancakes_a
                        || (b.shove && b.cooldown <= 0.0 && dist < 1.05)
                        || (closing > 3.8 && dist < 0.92))
                {
                    off_writer.write(OfficiatingEventMessage(PlayEvent::PlayerHardContact {
                        hitter_team: b.team,
                        victim_team: a.team,
                        victim_is_qb: true,
                        victim_is_eligible_receiver: false,
                        victim_offense_yard: z_to_offense_yard(a.pos.z, possession),
                        play_time: play_clock.live_elapsed,
                        world_pos: a.pos.to_array(),
                    }));
                }

                if a_pancakes_b && !ragdoll_triggers.iter().any(|m| m.player == b.entity) {
                    ragdoll_triggers.push(ActivateRagdollMessage {
                        player: b.entity,
                        initial_vel: b.vel,
                        impact: Some(((dir_ab + Vec3::Y * 0.12).normalize() * 480.0, 1.25)),
                        touched_by_opponent: true,
                    });
                    cooldown_updates.push((a.entity, 1.4));
                } else if b_pancakes_a && !ragdoll_triggers.iter().any(|m| m.player == a.entity) {
                    ragdoll_triggers.push(ActivateRagdollMessage {
                        player: a.entity,
                        initial_vel: a.vel,
                        impact: Some(((-dir_ab + Vec3::Y * 0.12).normalize() * 480.0, 1.25)),
                        touched_by_opponent: true,
                    });
                    cooldown_updates.push((b.entity, 1.4));
                } else {
                    if a.shove && a.cooldown <= 0.0 {
                        let side = Vec3::new(-dir_ab.z, 0.0, dir_ab.x);
                        impulse_accum.push((b.entity, dir_ab * 260.0));
                        impulse_accum.push((a.entity, side * 140.0));
                        cooldown_updates.push((a.entity, 0.75));
                    }
                    if b.shove && b.cooldown <= 0.0 {
                        let side = Vec3::new(dir_ab.z, 0.0, -dir_ab.x);
                        impulse_accum.push((a.entity, -dir_ab * 260.0));
                        impulse_accum.push((b.entity, side * 140.0));
                        cooldown_updates.push((b.entity, 0.75));
                    }
                }
            }
        }
    }

    // Register new wrap-up tacklers onto carrier
    for (ce, te) in new_wrappers {
        if let Ok((_, mut cp, _, _, _, _)) = players.get_mut(ce) {
            if !cp.knocked_down && !cp.wrapped_by.contains(&te) {
                cp.wrapped_by.push(te);
            }
        }
    }

    // --- Process Stage-1 Wrap-and-Drive on Ball Carrier ---
    if let Some(ce) = carrier_entity {
        if !ragdoll_triggers.iter().any(|m| m.player == ce) {
            let mut active_tacklers: Vec<Entity> = Vec::new();
            let mut carrier_pos = Vec3::ZERO;
            let mut carrier_vel = Vec3::ZERO;
            let mut carrier_mass = 95.0;
            let mut carrier_knocked = false;
            let mut cur_wrap_time = 0.0;

            if let Ok((_, cp, _, ctf, _, cforces)) = players.get(ce) {
                active_tacklers = cp.wrapped_by.clone();
                carrier_pos = ctf.translation;
                carrier_vel = cforces.linear_velocity();
                carrier_mass = cp.attributes.mass_kg;
                carrier_knocked = cp.knocked_down || cp.ragdoll_active;
                cur_wrap_time = cp.wrap_timer;
            }

            if !carrier_knocked && !active_tacklers.is_empty() {
                let mut still_wrapped: Vec<Entity> = Vec::new();
                let mut avg_tackler_dir = Vec3::ZERO;
                let mut total_tackler_mass = 0.0;

                for te in active_tacklers {
                    if let Some(ts) = snaps.iter().find(|s| s.entity == te && !s.knocked_down) {
                        let to_c = carrier_pos - ts.pos;
                        let horiz = Vec3::new(to_c.x, 0.0, to_c.z);
                        let d = horiz.length();
                        if d < 1.95 {
                            still_wrapped.push(te);
                            let dir = if d > 0.05 { horiz / d } else { ts.forward };
                            avg_tackler_dir += dir;
                            total_tackler_mass += ts.attrs.mass_kg;

                            let rel_v = carrier_vel - ts.vel;
                            let spring = dir * ((d - 0.62) * 1500.0);
                            let damper = rel_v * 420.0;
                            force_accum.push((te, spring + damper));
                            force_accum.push((ce, -(spring * 0.55) - damper * 0.95));
                        }
                    }
                }

                for &te in &still_wrapped {
                    if let Ok((_, mut tp, _, _, _, _)) = players.get_mut(te) {
                        tp.is_wrapping_carrier = true;
                    }
                }

                if let Ok((_, mut cp, _, _, _, _)) = players.get_mut(ce) {
                    cp.wrapped_by = still_wrapped.clone();
                    if still_wrapped.is_empty() {
                        cp.wrap_timer = 0.0;
                    } else {
                        cp.wrap_timer = cur_wrap_time + dt;
                        let mass_ratio = (total_tackler_mass / carrier_mass).clamp(0.65, 2.5);
                        let takedown_duration = (0.68 / mass_ratio).clamp(0.22, 0.90);
                        if cp.wrap_timer >= takedown_duration {
                            let push_dir = (avg_tackler_dir.normalize_or_zero() + Vec3::Y * 0.06)
                                .normalize_or_zero();
                            let takedown_imp =
                                push_dir * (total_tackler_mass * 3.8).clamp(320.0, 820.0);

                            // Carrier goes into hip/waist-wrap ragdoll!
                            ragdoll_triggers.push(ActivateRagdollMessage {
                                player: ce,
                                initial_vel: carrier_vel,
                                impact: Some((takedown_imp, 0.88)),
                                touched_by_opponent: true,
                            });
                            // Primary wrapper falls onto the grass with them!
                            if let Some(&primary_t) = still_wrapped.first() {
                                if let Some(ts) = snaps.iter().find(|s| s.entity == primary_t) {
                                    ragdoll_triggers.push(ActivateRagdollMessage {
                                        player: primary_t,
                                        initial_vel: ts.vel * 0.6 + push_dir * 2.2,
                                        impact: Some((push_dir * 160.0, 0.95)),
                                        touched_by_opponent: true,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Apply accumulated trench combat state, forces, impulses, staggers, and sheds
    for (entity, face_dir, partner) in engaged_entities {
        if let Ok((_, mut p, _, _, _, _)) = players.get_mut(entity) {
            p.is_engaged_blocking = true;
            p.engaged_face_dir = face_dir;
            p.trench_partner = Some(partner);
        }
    }
    // Advance trench_engage_time for engaged linemen; smoothly clear for disengaged ones!
    for (_, mut p, _, _, _, _) in &mut players {
        if p.is_engaged_blocking {
            p.trench_engage_time += dt;
        } else {
            p.trench_engage_time = 0.0;
            p.trench_partner = None;
            p.trench_leverage *= (1.0 - dt * 6.0).max(0.0);
            if p.trench_action_timer <= 0.0 {
                p.trench_action = TrenchActionKind::None;
            }
        }
    }
    for (entity, action, dur, force_override) in trench_action_updates {
        if let Ok((_, mut p, _, _, _, _)) = players.get_mut(entity) {
            if force_override || p.trench_action_timer <= 0.0 {
                p.trench_action = action;
                if dur > 0.0 {
                    p.trench_action_timer = dur;
                }
            }
        }
    }
    for (entity, lev) in trench_leverage_updates {
        if let Ok((_, mut p, _, _, _, _)) = players.get_mut(entity) {
            p.trench_leverage += (lev - p.trench_leverage) * (dt * 8.0).min(1.0);
        }
    }
    for (entity, imp_t) in trench_impact_updates {
        if let Ok((_, mut p, _, _, _, _)) = players.get_mut(entity) {
            p.trench_impact_timer = p.trench_impact_timer.max(imp_t);
        }
    }
    if trench_pad_pop_intensity > 0.01 {
        if let Some(ref mut aud) = audio {
            aud.play_heavy_hit(trench_pad_pop_intensity);
        }
    }
    for (entity, f) in force_accum {
        if let Ok((_, _, _, _, _, mut forces)) = players.get_mut(entity) {
            forces.apply_force(f);
        }
    }
    for (entity, imp) in impulse_accum {
        if let Ok((_, _, _, _, _, mut forces)) = players.get_mut(entity) {
            forces.apply_linear_impulse(imp);
        }
    }
    for (entity, dur) in stagger_updates {
        if let Ok((_, mut p, _, _, _, _)) = players.get_mut(entity) {
            p.stagger_timer = p.stagger_timer.max(dur);
        }
    }
    for (entity, cd) in cooldown_updates {
        if let Ok((_, mut p, _, _, _, _)) = players.get_mut(entity) {
            p.action_cooldown = p.action_cooldown.max(cd);
        }
    }
    for (entity, shed) in shed_updates {
        if let Ok((_, mut p, _, _, _, _)) = players.get_mut(entity) {
            p.shed_timer = p.shed_timer.max(shed);
        }
    }
    for (entity, rt) in rush_timer_updates {
        if let Ok((_, mut p, _, _, _, _)) = players.get_mut(entity) {
            p.rush_move_timer = rt;
        }
    }
    for (_, _, mut intent, _, _, _) in &mut players {
        intent.action_shove_or_tackle = false;
    }

    // Emit ragdoll activations & live fumbles!
    for msg in ragdoll_triggers {
        ragdoll_writer.write(msg);
    }
    if let Some(fumble_team) = cause_fumble_team {
        if let Some(ff_e) = cause_fumble_by {
            if let Ok((_, fp, _, _, _, _)) = players.get(ff_e) {
                stat_tracker.forced_fumble_by = Some(StatPlayerRef::from_player(fp));
            }
        }
        *ball_state = BallState::LooseFumble {
            last_team: fumble_team,
            impetus_team: fumble_team,
            loose_time: 0.0,
            needs_launch: true,
        };
    }
}
