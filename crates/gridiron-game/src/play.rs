use avian3d::prelude::*;
use bevy::prelude::*;
use gridiron_core::{Position, *};

use crate::ball::{
    BallState, Football, HandoffMessage, PlayDeadMessage, ThrowBallMessage, ThrowChargeState,
};
use crate::field::MatchState;
use crate::officiating::{OfficiatingEventMessage, OfficiatingState, PendingPenaltyDecision};
use crate::player::mesh::{spawn_player_entity, PlayerVisualAssets};
use crate::player::{
    horizontal_dir_to_yaw, ControlState, FootballPlayer, PlayPhase, PlayerControlIntent,
};

pub struct PlayPlugin;

impl Plugin for PlayPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MatchState>()
            .init_resource::<PlayClock>()
            .init_resource::<PreferredControlSlot>()
            .add_message::<SnapBallMessage>()
            .add_message::<ResetFormationMessage>()
            .add_systems(OnEnter(PlayPhase::PreSnap), spawn_formation_on_presnap)
            .add_systems(
                Update,
                (
                    tick_match_clocks,
                    handle_reset_formation_message,
                    handle_snap_ball_message,
                    handle_play_dead_messages,
                    tick_play_dead_timer,
                    draw_presnap_play_art,
                ),
            )
            .add_systems(FixedUpdate, run_player_ai);
    }
}

#[derive(Message)]
pub struct SnapBallMessage;

#[derive(Message)]
pub struct ResetFormationMessage;

#[derive(Resource, Default)]
pub struct PlayClock {
    pub live_elapsed: f32,
}

/// Remembers which side/slot the player wants to control on normal scrimmage plays.
#[derive(Resource)]
pub struct PreferredControlSlot {
    pub on_offense: bool,
    pub slot_index: usize,
}

impl Default for PreferredControlSlot {
    fn default() -> Self {
        Self {
            on_offense: true,
            slot_index: 5, // QB
        }
    }
}

fn spawn_formation_on_presnap(mut reset_writer: MessageWriter<ResetFormationMessage>) {
    reset_writer.write(ResetFormationMessage);
}

fn tick_match_clocks(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    ball_state: Res<BallState>,
    officiating: Res<OfficiatingState>,
    mut match_state: ResMut<MatchState>,
    mut play_dead_writer: MessageWriter<PlayDeadMessage>,
    mut reset_writer: MessageWriter<ResetFormationMessage>,
) {
    let cur_phase = *phase.get();
    // NFL Rule 4: Clock runs continuously through LivePlay, PlayDead (between plays after in-bounds tackles!),
    // and PreSnap — ONLY paused during MatchSetup or while awaiting a user Accept/Decline penalty prompt.
    if cur_phase == PlayPhase::MatchSetup || officiating.pending_decision.is_some() {
        return;
    }

    let is_live = cur_phase == PlayPhase::LivePlay;
    let is_presnap = cur_phase == PlayPhase::PreSnap;

    // NFL Rule 4-3-2(b): On a Kickoff, the game clock does NOT start until the receiving team touches the ball!
    let kickoff_still_airborne = matches!(match_state.rules.snap_kind, SnapKind::Kickoff { .. })
        && matches!(*ball_state, BallState::KickInFlight { .. } | BallState::OnTeePreSnap);
    let is_live_clock = is_live && !kickoff_still_airborne;

    let ev = match_state
        .rules
        .tick_clocks(time.delta_secs(), is_live_clock, is_presnap);

    match ev {
        ClockEvent::None => {}
        ClockEvent::TwoMinuteWarning => {
            match_state.last_headline = "TWO-MINUTE WARNING — CLOCK STOPPED".to_string();
        }
        ClockEvent::PlayClockExpired => {
            if is_presnap && match_state.rules.snap_kind == SnapKind::Scrimmage {
                let res = match_state.rules.resolve_play(PlayOutcome::DelayOfGame);
                match_state.last_headline = res.headline;
                reset_writer.write(ResetFormationMessage);
            }
        }
        ClockEvent::QuarterEnded(q) => {
            match_state.last_headline = format!("END OF QUARTER {q} — PRESS SPACE TO SNAP");
        }
        ClockEvent::HalftimeReached => {
            match_state.last_headline = "HALFTIME — PRESS [ENTER] FOR 2ND HALF KICKOFF".to_string();
        }
        ClockEvent::GameEnded => {
            match_state.last_headline = format!(
                "FINAL SCORE: HOME {} - {} AWAY — PRESS [ENTER] FOR NEW MATCH",
                match_state.rules.home_score, match_state.rules.away_score
            );
            let _ = &mut play_dead_writer;
        }
    }
}

fn handle_reset_formation_message(
    mut commands: Commands,
    mut reader: MessageReader<ResetFormationMessage>,
    mut meshes: ResMut<Assets<Mesh>>,
    visuals: Res<PlayerVisualAssets>,
    mut match_state: ResMut<MatchState>,
    mut officiating: ResMut<OfficiatingState>,
    mut ball_state: ResMut<BallState>,
    mut throw_charge: ResMut<ThrowChargeState>,
    mut control: ResMut<ControlState>,
    mut play_clock: ResMut<PlayClock>,
    preferred: Res<PreferredControlSlot>,
    existing_players: Query<Entity, With<FootballPlayer>>,
) {
    if reader.read().count() == 0 {
        return;
    }

    for entity in &existing_players {
        commands.entity(entity).despawn();
    }

    *ball_state = BallState::OnTeePreSnap;
    *throw_charge = ThrowChargeState::default();
    play_clock.live_elapsed = 0.0;
    officiating.reset_for_snap(&match_state.rules);

    let snap_kind = match_state.rules.snap_kind;
    let possession = match_state.rules.possession;
    let defense_team = possession.opponent();
    let los_yd = match_state.rules.line_of_scrimmage_yd;
    let drive_z = drive_direction(possession);
    let off_yaw = horizontal_dir_to_yaw(Vec3::new(0.0, 0.0, drive_z));
    let def_yaw = horizontal_dir_to_yaw(Vec3::new(0.0, 0.0, -drive_z));

    // Set helpful prompt headline for special situations
    match snap_kind {
        SnapKind::ExtraPointChoice => {
            match_state.last_headline = format!(
                "{} TRY: [1] KICK EXTRA POINT (1 PT)   |   [2] GO FOR 2-PT CONVERSION",
                possession.label()
            );
        }
        SnapKind::Kickoff { from_yard } => {
            match_state.last_headline = format!(
                "{} KICKOFF FROM OWN {} — AIM [A/D], HOLD & RELEASE [SPACE/LMB] TO KICK",
                possession.label(),
                from_yard as i32
            );
        }
        SnapKind::Punt => {
            match_state.last_headline =
                "PUNT — AIM [A/D], LOFT [W/S], HOLD & RELEASE [SPACE/LMB] TO PUNT".to_string();
        }
        SnapKind::FieldGoal => {
            let fg_yds = (100.0 - los_yd + 17.0).round() as i32;
            match_state.last_headline = format!(
                "{fg_yds}-YD FIELD GOAL — AIM [A/D], HOLD & RELEASE [SPACE/LMB] TO KICK"
            );
        }
        SnapKind::ExtraPointKick => {
            match_state.last_headline =
                "33-YD EXTRA POINT — AIM [A/D], HOLD & RELEASE [SPACE/LMB] TO KICK".to_string();
        }
        SnapKind::TwoPointConversion => {
            match_state.last_headline =
                "2-POINT CONVERSION FROM THE 2 — PICK PLAY [1-6], PRESS [SPACE] TO SNAP"
                    .to_string();
        }
        SnapKind::Halftime => {
            match_state.last_headline =
                "HALFTIME — PRESS [ENTER] FOR 2ND HALF KICKOFF".to_string();
        }
        SnapKind::GameOver => {
            match_state.last_headline = format!(
                "FINAL: HOME {} - {} AWAY — PRESS [ENTER] FOR NEW MATCH",
                match_state.rules.home_score, match_state.rules.away_score
            );
        }
        SnapKind::Scrimmage => {}
    }

    let off_form = match_state.active_offensive_play().formation.clone();
    let def_form = match_state.active_defensive_play().formation.clone();

    let mut chosen_controlled: Option<Entity> = None;
    let mut kicker_fallback: Option<Entity> = None;
    let mut returner_fallback: Option<Entity> = None;

    for (idx, slot) in off_form.slots.iter().enumerate() {
        let (wx, wz) =
            offense_local_to_world(los_yd, possession, slot.offset_yards.0, slot.offset_yards.1);
        let entity = spawn_player_entity(
            &mut commands,
            &mut meshes,
            &visuals,
            possession,
            idx,
            slot,
            Vec3::new(wx, 0.0, wz),
            off_yaw,
        );
        if matches!(slot.assignment, PlayAssignment::Kicker { .. }) {
            kicker_fallback = Some(entity);
        }
        if preferred.on_offense && preferred.slot_index == idx {
            chosen_controlled = Some(entity);
        }
    }

    for (idx, slot) in def_form.slots.iter().enumerate() {
        // Clamp deep returners safely inside the back of the end zone!
        let (wx, raw_wz) =
            offense_local_to_world(los_yd, possession, slot.offset_yards.0, slot.offset_yards.1);
        let wz = raw_wz.clamp(-FIELD_HALF_LENGTH_M + 2.0, FIELD_HALF_LENGTH_M - 2.0);
        let entity = spawn_player_entity(
            &mut commands,
            &mut meshes,
            &visuals,
            defense_team,
            idx,
            slot,
            Vec3::new(wx, 0.0, wz),
            def_yaw,
        );
        if matches!(slot.assignment, PlayAssignment::KickReturner) {
            returner_fallback = Some(entity);
        }
        if !preferred.on_offense && preferred.slot_index == idx {
            chosen_controlled = Some(entity);
        }
    }

    // On kick plays, put player cleanly on Kicker (when kicking) or Returner (when receiving)
    if snap_kind.is_kick_play() {
        if preferred.on_offense {
            control.controlled = kicker_fallback.or(chosen_controlled);
        } else {
            control.controlled = returner_fallback.or(chosen_controlled);
        }
    } else {
        control.controlled = chosen_controlled;
    }
}

fn handle_snap_ball_message(
    mut reader: MessageReader<SnapBallMessage>,
    phase: Res<State<PlayPhase>>,
    mut next_phase: ResMut<NextState<PlayPhase>>,
    mut match_state: ResMut<MatchState>,
    mut officiating: ResMut<OfficiatingState>,
    mut off_writer: MessageWriter<OfficiatingEventMessage>,
    mut ball_state: ResMut<BallState>,
    mut play_clock: ResMut<PlayClock>,
    players: Query<(Entity, &FootballPlayer, &Transform)>,
) {
    if reader.read().count() == 0 || *phase.get() != PlayPhase::PreSnap {
        return;
    }

    if !matches!(
        match_state.rules.snap_kind,
        SnapKind::Scrimmage | SnapKind::TwoPointConversion
    ) {
        return;
    }

    let possession = match_state.rules.possession;
    let los_yd = match_state.rules.line_of_scrimmage_yd;
    let qb_entity = players
        .iter()
        .find(|(_, p, _)| p.team == possession && p.position == Position::Qb)
        .map(|(e, _, _)| e);

    if let Some(qb) = qb_entity {
        officiating.reset_for_snap(&match_state.rules);

        // Check if any defender lined up / crept across the neutral zone at the snap -> Offsides Free Play!
        for (_, p, tf) in &players {
            if p.team != possession {
                let pyd = z_to_offense_yard(tf.translation.z, possession);
                if pyd < los_yd - 0.15 {
                    off_writer.write(OfficiatingEventMessage(
                        PlayEvent::PreSnapNeutralZoneBreach {
                            team: p.team,
                            world_pos: tf.translation.to_array(),
                        },
                    ));
                    break;
                }
            }
        }

        *ball_state = BallState::Snapped {
            target_qb: qb,
            elapsed: 0.0,
        };
        play_clock.live_elapsed = 0.0;
        match_state.last_headline.clear();
        next_phase.set(PlayPhase::LivePlay);
    }
}

fn handle_play_dead_messages(
    mut reader: MessageReader<PlayDeadMessage>,
    phase: Res<State<PlayPhase>>,
    mut next_phase: ResMut<NextState<PlayPhase>>,
    mut match_state: ResMut<MatchState>,
    mut officiating: ResMut<OfficiatingState>,
    control: Res<ControlState>,
    mut ball_state: ResMut<BallState>,
    mut throw_charge: ResMut<ThrowChargeState>,
    players: Query<&FootballPlayer>,
) {
    if *phase.get() != PlayPhase::LivePlay {
        reader.clear();
        return;
    }

    if let Some(msg) = reader.read().next() {
        let user_team = if !control.ai_takes_over_controlled {
            control
                .controlled
                .and_then(|e| players.get(e).ok())
                .map(|p| p.team)
        } else {
            None
        };

        let plan = analyze_play_penalties(
            &match_state.rules,
            msg.outcome,
            &officiating.ledger.flags,
        );

        match plan {
            PenaltyResolutionPlan::NoFlags => {
                let resolution = match_state.rules.resolve_play(msg.outcome);
                let q_ev = match_state.rules.check_quarter_expiration_after_play();
                match_state.last_headline = match q_ev {
                    ClockEvent::TwoMinuteWarning => {
                        format!("{} — TWO-MINUTE WARNING!", resolution.headline)
                    }
                    ClockEvent::HalftimeReached => format!("{} — HALFTIME!", resolution.headline),
                    ClockEvent::GameEnded => format!("{} — FINAL!", resolution.headline),
                    ClockEvent::QuarterEnded(q) => format!("{} — END OF Q{q}!", resolution.headline),
                    _ => resolution.headline,
                };
                match_state.play_dead_timer = 2.6;
            }
            PenaltyResolutionPlan::Offsetting => {
                let resolution = apply_penalty_decision(
                    &mut match_state.rules,
                    msg.outcome,
                    &officiating.ledger.flags,
                    true,
                );
                match_state.last_headline = resolution.headline;
                match_state.play_dead_timer = 2.8;
            }
            PenaltyResolutionPlan::SingleSide {
                primary_flag,
                offended_team,
                recommended_accept,
            } => {
                if user_team == Some(offended_team) {
                    let rec_str = if recommended_accept {
                        "REC: ACCEPT"
                    } else {
                        "REC: DECLINE"
                    };
                    match_state.last_headline = format!(
                        "FLAG ON {}: {} ({})  —  [1] ACCEPT  |  [2] DECLINE  ({})",
                        primary_flag.against.label(),
                        primary_flag.kind.label(),
                        primary_flag.kind.summary(),
                        rec_str,
                    );
                    officiating.pending_decision = Some(PendingPenaltyDecision {
                        raw_outcome: msg.outcome,
                        primary_flag,
                        offended_team,
                        recommended_accept,
                        timeout_secs: 6.5,
                    });
                    match_state.play_dead_timer = 2.4;
                } else {
                    let resolution = apply_penalty_decision(
                        &mut match_state.rules,
                        msg.outcome,
                        &officiating.ledger.flags,
                        recommended_accept,
                    );
                    let q_ev = match_state.rules.check_quarter_expiration_after_play();
                    match_state.last_headline = match q_ev {
                        ClockEvent::HalftimeReached => {
                            format!("{} — HALFTIME!", resolution.headline)
                        }
                        ClockEvent::GameEnded => format!("{} — FINAL!", resolution.headline),
                        ClockEvent::QuarterEnded(q) => {
                            format!("{} — END OF Q{q}!", resolution.headline)
                        }
                        _ => resolution.headline,
                    };
                    match_state.play_dead_timer = 2.9;
                }
            }
        }

        throw_charge.charging = false;

        // Keep ball tucked if already HeldAfterWhistle; otherwise let it fall dynamically (NEVER freeze mid-air!)
        match *ball_state {
            BallState::Held(e) => *ball_state = BallState::HeldAfterWhistle(e),
            BallState::HeldAfterWhistle(_) => {}
            _ => *ball_state = BallState::Dead,
        }

        next_phase.set(PlayPhase::PlayDead);
        for _ in reader.read() {}
    }
}

fn tick_play_dead_timer(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    mut next_phase: ResMut<NextState<PlayPhase>>,
    mut match_state: ResMut<MatchState>,
    officiating: Res<OfficiatingState>,
) {
    if *phase.get() != PlayPhase::PlayDead || officiating.pending_decision.is_some() {
        return;
    }

    match_state.play_dead_timer -= time.delta_secs();
    if match_state.play_dead_timer <= 0.0 {
        if match_state.rules.snap_kind == SnapKind::Scrimmage {
            match_state.last_headline = "PRESS SPACE TO SNAP".to_string();
        }
        next_phase.set(PlayPhase::PreSnap);
    }
}

/// Position-specific 11v11 AI driving all non-user-controlled players during `LivePlay`:
/// - True Zone Coverage (eyes on QB, stay in zone landmark, pass off crossers, break on throw)
/// - Man Coverage with realistic cut reaction lag
/// - Special Teams (kickoff/punt coverage lanes, return blockers, kick returner)
/// - Fumble scramble pursuit
fn run_player_ai(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    match_state: Res<MatchState>,
    control: Res<ControlState>,
    ball_state: Res<BallState>,
    mut play_clock: ResMut<PlayClock>,
    mut throw_writer: MessageWriter<ThrowBallMessage>,
    mut handoff_writer: MessageWriter<HandoffMessage>,
    ball_query: Query<(&Transform, &LinearVelocity), With<Football>>,
    mut players: Query<(
        Entity,
        &mut FootballPlayer,
        &mut PlayerControlIntent,
        &Transform,
        &LinearVelocity,
    )>,
) {
    if *phase.get() != PlayPhase::LivePlay {
        return;
    }

    let dt = time.delta_secs();
    play_clock.live_elapsed += dt;
    let elapsed = play_clock.live_elapsed;
    let possession = match_state.rules.possession;
    let los_yd = match_state.rules.line_of_scrimmage_yd;
    let drive_z = drive_direction(possession);

    let (ball_pos, ball_vel) = ball_query
        .single()
        .map(|(tf, v)| (tf.translation, v.0))
        .unwrap_or((Vec3::ZERO, Vec3::ZERO));

    let carrier_entity = match *ball_state {
        BallState::Held(e) => Some(e),
        _ => None,
    };
    let ball_in_flight = matches!(*ball_state, BallState::InFlight { .. });
    let kick_in_flight = matches!(*ball_state, BallState::KickInFlight { .. });
    let ball_is_fumble = matches!(*ball_state, BallState::LooseFumble { .. });

    // Predict approximate landing spot when ball is airborne
    let predicted_ball_spot = if ball_in_flight || kick_in_flight {
        let t_fall = ((ball_vel.y
            + (ball_vel.y * ball_vel.y + 2.0 * 9.81 * ball_pos.y.max(0.2)).sqrt())
            / 9.81)
            .clamp(0.05, 3.0);
        Vec3::new(
            (ball_pos.x + ball_vel.x * t_fall * 0.88).clamp(-FIELD_HALF_WIDTH_M + 1.5, FIELD_HALF_WIDTH_M - 1.5),
            0.0,
            (ball_pos.z + ball_vel.z * t_fall * 0.88).clamp(-FIELD_HALF_LENGTH_M + 2.0, FIELD_HALF_LENGTH_M - 2.0),
        )
    } else {
        ball_pos
    };

    struct AiSnap {
        entity: Entity,
        team: TeamSide,
        slot: usize,
        pos: Position,
        world_pos: Vec3,
        vel: Vec3,
        knocked_down: bool,
        is_diving: bool,
    }

    let snaps: Vec<AiSnap> = players
        .iter()
        .map(|(e, p, _, tf, v)| AiSnap {
            entity: e,
            team: p.team,
            slot: p.slot_index,
            pos: p.position,
            world_pos: tf.translation,
            vel: v.0,
            knocked_down: p.knocked_down,
            is_diving: p.dive_kind.is_some(),
        })
        .collect();

    let carrier_snap = carrier_entity.and_then(|ce| snaps.iter().find(|s| s.entity == ce));
    let qb_snap = snaps
        .iter()
        .find(|s| s.team == possession && s.pos == Position::Qb);

    let carrier_past_los = carrier_snap.is_some_and(|c| {
        if c.team == possession {
            z_to_offense_yard(c.world_pos.z, possession) > los_yd + 0.5
        } else {
            true
        }
    });

    let mut queued_throw: Option<ThrowBallMessage> = None;
    let mut queued_handoff: Option<HandoffMessage> = None;
    let mut dive_claimed_by_team: [bool; 2] = [
        snaps.iter().any(|s| s.team == TeamSide::Home && s.is_diving),
        snaps.iter().any(|s| s.team == TeamSide::Away && s.is_diving),
    ];

    for (entity, mut p, mut intent, tf, my_vel) in &mut players {
        if control.controlled == Some(entity) && !control.ai_takes_over_controlled {
            continue;
        }
        if p.knocked_down {
            intent.move_dir = Vec3::ZERO;
            continue;
        }

        let pos = tf.translation;
        let is_offense = p.team == possession;
        intent.low_pad_stance = false;
        intent.sprint = false;

        // --- 0. LIVE FUMBLE SCRAMBLE ---
        if ball_is_fumble {
            let to_fumble = Vec3::new(ball_pos.x - pos.x, 0.0, ball_pos.z - pos.z);
            intent.move_dir = to_fumble.normalize_or_zero();
            intent.look_dir = intent.move_dir;
            intent.sprint = true;
            continue;
        }

        // --- 1. AI IS THE BALL CARRIER ---
        if carrier_entity == Some(entity) {
            if is_offense
                && p.position == Position::Qb
                && !p.has_thrown_or_handed_off
                && z_to_offense_yard(pos.z, possession) < los_yd + 0.5
            {
                if let PlayAssignment::QbDropback {
                    depth_yards,
                    is_run_handoff,
                    handoff_slot,
                } = p.assignment.clone()
                {
                    if is_run_handoff {
                        if let Some(rb_slot) = handoff_slot {
                            if let Some(rb) =
                                snaps.iter().find(|s| s.team == possession && s.slot == rb_slot)
                            {
                                let to_rb =
                                    Vec3::new(rb.world_pos.x - pos.x, 0.0, rb.world_pos.z - pos.z);
                                intent.move_dir = to_rb.normalize_or_zero();
                                intent.look_dir = intent.move_dir;
                                if to_rb.length() < 2.2 || elapsed > 0.55 {
                                    queued_handoff = Some(HandoffMessage {
                                        from: entity,
                                        to: rb.entity,
                                    });
                                }
                                continue;
                            }
                        }
                    } else {
                        // Active AI pre-throw windup: plant feet, show Brady hitch & load, then unleash!
                        if p.ai_throw_windup_timer > 0.0 {
                            p.ai_throw_windup_timer = (p.ai_throw_windup_timer - dt).max(0.0);
                            intent.move_dir = Vec3::ZERO;
                            if let Some(pending_v) = p.ai_pending_throw_vel {
                                intent.look_dir =
                                    Vec3::new(pending_v.x, 0.0, pending_v.z).normalize_or_zero();
                                if p.ai_throw_windup_timer <= 0.0 {
                                    queued_throw = Some(ThrowBallMessage {
                                        thrower: entity,
                                        velocity: pending_v,
                                    });
                                    p.ai_pending_throw_vel = None;
                                }
                            }
                            continue;
                        }

                        let (px, pz) =
                            offense_local_to_world(los_yd, possession, 0.0, -depth_yards);
                        let to_drop = Vec3::new(px - pos.x, 0.0, pz - pos.z);
                        intent.look_dir = Vec3::new(0.0, 0.0, drive_z);

                        // Measure pass rush geometry for Tom Brady pocket climbing & micro-slides!
                        let mut nearest_rusher_dist = f32::MAX;
                        let mut edge_pressure = false;
                        let mut interior_rusher_x: Option<f32> = None;
                        let mut front_space_blocked = false;
                        for d in snaps
                            .iter()
                            .filter(|s| s.team != possession && !s.knocked_down)
                        {
                            let dx = d.world_pos.x - pos.x;
                            let dfwd = (d.world_pos.z - pos.z) * drive_z;
                            let dist = Vec2::new(dx, dfwd).length();
                            if dist < nearest_rusher_dist {
                                nearest_rusher_dist = dist;
                            }
                            // Edge rusher looping wide outside our tackles/hips!
                            if dist < 4.8 && dx.abs() > 1.15 && dfwd < 2.8 {
                                edge_pressure = true;
                            }
                            // Interior rusher pushing up the middle!
                            if dist < 3.6 && dx.abs() <= 1.25 && dfwd > -0.5 {
                                interior_rusher_x = Some(dx);
                            }
                            if dfwd > 0.4 && dfwd < 2.6 && dx.abs() < 1.35 {
                                front_space_blocked = true;
                            }
                        }

                        let cur_off_yd = z_to_offense_yard(pos.z, possession);
                        let can_climb_pocket = cur_off_yd < los_yd - 2.3 && !front_space_blocked;

                        if to_drop.length() > 0.65 && elapsed < 1.10 {
                            // Phase 1: Compact rhythmic dropback to set depth
                            intent.move_dir = to_drop.normalize();
                        } else if edge_pressure && can_climb_pocket && elapsed >= 0.95 {
                            // Phase 2A: Signature Tom Brady POCKET CLIMB into dead space behind the guards!
                            let recenter_x = (-pos.x * 0.25).clamp(-0.35, 0.35);
                            intent.move_dir =
                                Vec3::new(recenter_x, 0.0, drive_z).normalize_or_zero();
                        } else if let Some(rx) = interior_rusher_x {
                            // Phase 2B: Subtle lateral Brady pocket slide away from interior push!
                            let slide_x = if rx >= 0.0 { -1.0 } else { 1.0 };
                            let step_z = if can_climb_pocket { drive_z * 0.35 } else { 0.0 };
                            intent.move_dir = Vec3::new(slide_x, 0.0, step_z).normalize_or_zero();
                        } else {
                            // Phase 2C: Clean pocket platform (rhythmic hitch & downfield read!)
                            intent.move_dir = Vec3::ZERO;
                        }

                        if (elapsed > 1.35 || nearest_rusher_dist < 2.9) && elapsed < 3.4 {
                            let mut best_target: Option<(&AiSnap, f32)> = None;
                            for cand in snaps.iter().filter(|s| {
                                s.team == possession
                                    && s.entity != entity
                                    && s.pos.is_eligible_receiver()
                                    && !s.knocked_down
                            }) {
                                let sep = snaps
                                    .iter()
                                    .filter(|d| d.team != possession && !d.knocked_down)
                                    .map(|d| d.world_pos.distance(cand.world_pos))
                                    .fold(f32::MAX, f32::min);
                                let gain_yd =
                                    z_to_offense_yard(cand.world_pos.z, possession) - los_yd;
                                let score = sep * 2.2 + gain_yd * 0.45;
                                if best_target.is_none_or(|(_, bs)| score > bs) {
                                    best_target = Some((cand, score));
                                }
                            }

                            if let Some((wr, score)) = best_target {
                                if score > 4.5 || nearest_rusher_dist < 2.6 || elapsed > 2.4 {
                                    let origin = [pos.x, pos.y + 0.65, pos.z];
                                    let target = [
                                        wr.world_pos.x,
                                        wr.world_pos.y + 0.35,
                                        wr.world_pos.z,
                                    ];
                                    let tvel = [wr.vel.x, 0.0, wr.vel.z];
                                    if let Some(v) =
                                        solve_lead_pass(origin, target, tvel, 23.5, 9.81)
                                    {
                                        let vel_vec = Vec3::from_array(v);
                                        // Brief Brady hitch/load windup (quicker under immediate rush!)
                                        p.ai_throw_windup_timer =
                                            if nearest_rusher_dist < 2.2 { 0.14 } else { 0.24 };
                                        p.ai_pending_throw_vel = Some(vel_vec);
                                        intent.move_dir = Vec3::ZERO;
                                        intent.look_dir =
                                            Vec3::new(v[0], 0.0, v[2]).normalize_or_zero();
                                        continue;
                                    }
                                }
                            }
                        }
                        if elapsed <= 3.4 {
                            continue;
                        }
                    }
                }
            }

            // Ball carrier running toward opponent end zone with evasion!
            let target_dir_z = if is_offense { drive_z } else { -drive_z };
            let mut desired = Vec3::new(0.0, 0.0, target_dir_z);

            if is_offense {
                if let PlayAssignment::BallCarrierRun {
                    ref waypoints_yards,
                } = p.assignment
                {
                    if p.route_waypoint_idx < waypoints_yards.len() {
                        let (rx, rf) = waypoints_yards[p.route_waypoint_idx];
                        let (wx, wz) = offense_local_to_world(los_yd, possession, rx, rf);
                        let to_wp = Vec3::new(wx - pos.x, 0.0, wz - pos.z);
                        if to_wp.length() < 1.6 {
                            p.route_waypoint_idx += 1;
                        } else {
                            desired = to_wp.normalize();
                        }
                    }
                }
            }

            if let Some(nearest_def) = snaps
                .iter()
                .filter(|s| s.team != p.team && !s.knocked_down)
                .min_by(|a, b| {
                    a.world_pos
                        .distance_squared(pos)
                        .total_cmp(&b.world_pos.distance_squared(pos))
                })
            {
                let away = Vec3::new(
                    pos.x - nearest_def.world_pos.x,
                    0.0,
                    pos.z - nearest_def.world_pos.z,
                );
                let d = away.length();
                if d < 4.5 && d > 0.1 {
                    desired += away.normalize() * (1.0 - d / 4.5) * 0.9;
                }
            }
            if pos.x.abs() > FIELD_HALF_WIDTH_M - 3.5 {
                desired.x -= pos.x.signum() * 1.2;
            }

            intent.move_dir = desired.normalize_or_zero();
            intent.look_dir = intent.move_dir;
            intent.sprint = true;
            continue;
        }

        // --- 2. BALL IS IN FLIGHT (FORWARD PASS): Track catch point & lay out for diving catches! ---
        if ball_in_flight {
            let to_spot =
                Vec3::new(predicted_ball_spot.x - pos.x, 0.0, predicted_ball_spot.z - pos.z);
            let dist_to_ball = pos.distance(ball_pos);
            if to_spot.length() < 18.0 && (p.position.is_eligible_receiver() || !is_offense) {
                intent.move_dir = to_spot.normalize_or_zero();
                intent.look_dir = intent.move_dir;
                intent.sprint = true;
                // Lay out into a diving CatchDive if ball is descending just ahead/out of reach!
                if p.position.is_eligible_receiver()
                    && p.action_cooldown <= 0.0
                    && p.dive_kind.is_none()
                    && ball_vel.y < -1.0
                    && ball_pos.y < 2.2
                    && (1.7..=3.2).contains(&dist_to_ball)
                {
                    let to_b = Vec3::new(ball_pos.x - pos.x, 0.0, ball_pos.z - pos.z).normalize_or_zero();
                    intent.move_dir = to_b;
                    intent.action_dive = true;
                    intent.requested_dive_kind = Some(crate::player::DiveKind::Catch);
                }
                continue;
            }
        }

        // --- 3. PURSUIT IF CARRIER CROSSED LOS OR RETURN IS UNDERWAY ---
        if let Some(carrier) = carrier_snap {
            if carrier.team != p.team && (carrier_past_los || match_state.rules.snap_kind.is_kick_play()) {
                let lead_pos = carrier.world_pos + carrier.vel * 0.24;
                let to_c = Vec3::new(lead_pos.x - pos.x, 0.0, lead_pos.z - pos.z);
                let dist_c = to_c.length();
                let to_actual = Vec3::new(carrier.world_pos.x - pos.x, 0.0, carrier.world_pos.z - pos.z);
                let actual_dist = to_actual.length();
                let dir_actual = to_actual.normalize_or_zero();
                let closing_speed = (my_vel.0 - carrier.vel).dot(dir_actual);
                let my_speed = Vec2::new(my_vel.0.x, my_vel.0.z).length();
                let team_idx = if p.team == TeamSide::Home { 0 } else { 1 };
                let teammate_wrapping = snaps.iter().any(|s| {
                    s.team == p.team
                        && s.entity != entity
                        && !s.knocked_down
                        && s.world_pos.distance(carrier.world_pos) < 1.30
                });

                intent.move_dir = to_c.normalize_or_zero();
                intent.look_dir = intent.move_dir;
                intent.sprint = true;
                if dist_c < 1.55 && p.action_cooldown <= 0.0 {
                    intent.action_shove_or_tackle = true;
                } else if (1.60..=2.25).contains(&actual_dist)
                    && !dive_claimed_by_team[team_idx]
                    && !teammate_wrapping
                    && my_speed > 5.0
                    && closing_speed < 3.4
                    && p.action_cooldown <= 0.0
                    && p.dive_kind.is_none()
                    && elapsed > 0.75
                {
                    // Selective shoestring diving tackle when chasing/angled on an escaping carrier!
                    dive_claimed_by_team[team_idx] = true;
                    intent.move_dir = dir_actual;
                    intent.look_dir = dir_actual;
                    intent.action_dive = true;
                    intent.requested_dive_kind = Some(crate::player::DiveKind::Tackle);
                }
                continue;
            }
        }

        // --- 4. EXECUTE PLAY ASSIGNMENT ---
        match p.assignment.clone() {
            PlayAssignment::Kicker { .. } | PlayAssignment::Holder => {
                // After kicking, drift downfield as safety-net coverage!
                let to_ball = Vec3::new(ball_pos.x - pos.x, 0.0, ball_pos.z - pos.z);
                intent.move_dir = if to_ball.length() > 4.0 {
                    to_ball.normalize() * 0.65
                } else {
                    Vec3::ZERO
                };
                intent.look_dir = to_ball.normalize_or_zero();
            }

            PlayAssignment::KickReturner => {
                if kick_in_flight {
                    let to_land = Vec3::new(
                        predicted_ball_spot.x - pos.x,
                        0.0,
                        predicted_ball_spot.z - pos.z,
                    );
                    intent.move_dir = if to_land.length() > 0.35 {
                        to_land.normalize()
                    } else {
                        Vec3::ZERO
                    };
                    intent.look_dir = Vec3::new(ball_pos.x - pos.x, 0.0, ball_pos.z - pos.z).normalize_or_zero();
                    intent.sprint = to_land.length() > 1.5;
                }
            }

            PlayAssignment::KickCoverage { lane_right_yd } => {
                let (lane_x, _) = offense_local_to_world(los_yd, possession, lane_right_yd, 0.0);
                let target = if kick_in_flight {
                    Vec3::new(lane_x * 0.4 + predicted_ball_spot.x * 0.6, 0.0, predicted_ball_spot.z)
                } else {
                    ball_pos
                };
                let to_t = Vec3::new(target.x - pos.x, 0.0, target.z - pos.z);
                intent.move_dir = to_t.normalize_or_zero();
                intent.look_dir = intent.move_dir;
                intent.sprint = true;
            }

            PlayAssignment::ReturnBlocker { lane_right_yd } => {
                // Find nearest incoming coverage gunner and block them!
                let gunner = snaps
                    .iter()
                    .filter(|s| s.team != p.team && !s.knocked_down)
                    .min_by(|a, b| {
                        a.world_pos
                            .distance_squared(pos)
                            .total_cmp(&b.world_pos.distance_squared(pos))
                    });
                if let Some(g) = gunner.filter(|g| g.world_pos.distance(pos) < 12.0) {
                    let to_g = Vec3::new(g.world_pos.x - pos.x, 0.0, g.world_pos.z - pos.z);
                    intent.move_dir = to_g.normalize_or_zero();
                    intent.look_dir = intent.move_dir;
                    intent.low_pad_stance = to_g.length() < 2.2;
                    intent.sprint = to_g.length() > 2.5;
                } else {
                    let (lx, _) = offense_local_to_world(los_yd, possession, lane_right_yd, 0.0);
                    let drop_z = pos.z + drive_z * 6.0;
                    let to_w = Vec3::new(lx - pos.x, 0.0, drop_z - pos.z);
                    intent.move_dir = to_w.normalize_or_zero() * 0.7;
                    intent.look_dir = Vec3::new(0.0, 0.0, -drive_z);
                }
            }

            PlayAssignment::PassBlock { drop_depth_yards } => {
                intent.low_pad_stance = true;
                let anchor_x = p.start_world_pos.x;
                let anchor_z = p.start_world_pos.z - drive_z * yards_to_meters(drop_depth_yards);
                let qb_pos = qb_snap
                    .map(|q| q.world_pos)
                    .unwrap_or(Vec3::new(0.0, 0.0, anchor_z - drive_z * 3.0));

                let threat = snaps
                    .iter()
                    .filter(|s| s.team != p.team && !s.knocked_down)
                    .min_by(|a, b| {
                        a.world_pos
                            .distance_squared(pos)
                            .total_cmp(&b.world_pos.distance_squared(pos))
                    });

                if let Some(rusher) = threat.filter(|r| r.world_pos.distance(pos) < 5.5) {
                    let to_qb = Vec3::new(
                        qb_pos.x - rusher.world_pos.x,
                        0.0,
                        qb_pos.z - rusher.world_pos.z,
                    )
                    .normalize_or_zero();
                    let block_spot = rusher.world_pos + to_qb * 0.9;
                    let to_spot = Vec3::new(block_spot.x - pos.x, 0.0, block_spot.z - pos.z);
                    intent.move_dir = if to_spot.length() > 0.25 {
                        to_spot.normalize()
                    } else {
                        Vec3::ZERO
                    };
                    intent.look_dir = Vec3::new(
                        rusher.world_pos.x - pos.x,
                        0.0,
                        rusher.world_pos.z - pos.z,
                    )
                    .normalize_or_zero();
                } else {
                    let to_anchor = Vec3::new(anchor_x - pos.x, 0.0, anchor_z - pos.z);
                    intent.move_dir = if to_anchor.length() > 0.3 {
                        to_anchor.normalize() * 0.7
                    } else {
                        Vec3::ZERO
                    };
                    intent.look_dir = Vec3::new(0.0, 0.0, drive_z);
                }
            }

            PlayAssignment::RunBlock { push_dir } => {
                intent.low_pad_stance = true;
                let (pdx, pdz) = offense_delta_to_world(possession, push_dir.0, push_dir.1);
                let world_push = Vec3::new(pdx, 0.0, pdz).normalize_or_zero();

                // Pick the best unblocked defender in our lane (or climb to the 2nd-level LB if
                // a teammate OL is already sealing the closest DL — this opens real rushing holes!).
                let search_anchor = pos + world_push * 2.2;
                let target_def = snaps
                    .iter()
                    .filter(|s| s.team != p.team && !s.knocked_down)
                    .min_by(|a, b| {
                        let score = |d: &&AiSnap| {
                            let base_d = d.world_pos.distance(search_anchor);
                            let teammate_already_on = snaps.iter().any(|tm| {
                                tm.team == p.team
                                    && tm.entity != entity
                                    && !tm.knocked_down
                                    && tm.pos.is_offensive_line()
                                    && tm.world_pos.distance(d.world_pos) < 1.35
                            });
                            base_d + if teammate_already_on { 5.2 } else { 0.0 }
                        };
                        score(a).total_cmp(&score(b))
                    });

                if let Some(def) = target_def.filter(|d| d.world_pos.distance(pos) < 11.0) {
                    let to_def = Vec3::new(def.world_pos.x - pos.x, 0.0, def.world_pos.z - pos.z);
                    let d = to_def.length();
                    // Drive THROUGH the defender along `world_push` to wash them out of the lane!
                    intent.move_dir = if d < 1.55 {
                        (to_def.normalize_or_zero() * 0.45 + world_push * 0.75).normalize_or_zero()
                    } else {
                        (to_def.normalize_or_zero() * 0.75 + world_push * 0.35).normalize_or_zero()
                    };
                    intent.look_dir = to_def.normalize_or_zero();
                    intent.sprint = d > 1.3;
                    if d < 1.25 && p.action_cooldown <= 0.0 && elapsed < 1.6 {
                        intent.action_shove_or_tackle = true;
                    }
                } else {
                    intent.move_dir = world_push;
                    intent.look_dir = world_push;
                    intent.sprint = true;
                }
            }

            PlayAssignment::Route { waypoints_yards } => {
                if p.route_waypoint_idx < waypoints_yards.len() {
                    let (rx, rf) = waypoints_yards[p.route_waypoint_idx];
                    let (dx, dz) = offense_delta_to_world(possession, rx, rf);
                    let target = Vec3::new(
                        (p.start_world_pos.x + dx)
                            .clamp(-FIELD_HALF_WIDTH_M + 1.5, FIELD_HALF_WIDTH_M - 1.5),
                        0.0,
                        (p.start_world_pos.z + dz)
                            .clamp(-FIELD_HALF_LENGTH_M + 1.5, FIELD_HALF_LENGTH_M - 1.5),
                    );
                    let to_wp = Vec3::new(target.x - pos.x, 0.0, target.z - pos.z);
                    if to_wp.length() < 1.25 {
                        p.route_waypoint_idx += 1;
                    }
                    intent.move_dir = to_wp.normalize_or_zero();
                    intent.look_dir = intent.move_dir;
                    intent.sprint = true;
                } else if let Some(qb) = qb_snap {
                    // --- SCRAMBLE DRILL! Receivers NEVER stand still at the end of a route:
                    // they work open toward the QB's rollout side and peel away from coverage! ---
                    let my_yd = z_to_offense_yard(pos.z, possession);
                    let depth_past_los = my_yd - los_yd;
                    let qb_rollout_x = qb.world_pos.x;

                    // Steer away from nearest covering defender to find soft open grass!
                    let nearest_def = snaps
                        .iter()
                        .filter(|s| s.team != p.team && !s.knocked_down)
                        .min_by(|a, b| {
                            a.world_pos
                                .distance_squared(pos)
                                .total_cmp(&b.world_pos.distance_squared(pos))
                        });
                    let mut evade = Vec3::ZERO;
                    let mut def_dist = 10.0_f32;
                    if let Some(d) = nearest_def {
                        let away = Vec3::new(pos.x - d.world_pos.x, 0.0, pos.z - d.world_pos.z);
                        def_dist = away.length();
                        if def_dist < 7.5 && def_dist > 0.1 {
                            evade = (away / def_dist) * ((7.5 - def_dist) / 7.5) * 1.45;
                        }
                    }

                    // Deep receivers work back/sideline toward the scrambling QB; short/mid receivers climb upfield!
                    let side_sign = if qb_rollout_x.abs() > 2.8 {
                        qb_rollout_x.signum()
                    } else if p.slot_index % 2 == 0 {
                        1.0
                    } else {
                        -1.0
                    };
                    let desired_x = (qb_rollout_x + side_sign * (6.0 + (p.slot_index % 3) as f32 * 4.0))
                        .clamp(-FIELD_HALF_WIDTH_M + 2.5, FIELD_HALF_WIDTH_M - 2.5);
                    let desired_z = if depth_past_los > 16.0 {
                        // Come back slightly toward QB / sideline window
                        (pos.z - drive_z * 2.5).clamp(-FIELD_HALF_LENGTH_M + 3.0, FIELD_HALF_LENGTH_M - 3.0)
                    } else {
                        // Climb into open intermediate/deep grass
                        (pos.z + drive_z * 7.5).clamp(-FIELD_HALF_LENGTH_M + 3.0, FIELD_HALF_LENGTH_M - 3.0)
                    };

                    let to_spot = Vec3::new(desired_x - pos.x, 0.0, desired_z - pos.z);
                    let combined = to_spot.normalize_or_zero() * 0.85 + evade;
                    intent.move_dir = if combined.length() > 0.15 {
                        combined.normalize()
                    } else {
                        Vec3::ZERO
                    };
                    // Keep eyes locked on QB when open, sprint hard to create separation!
                    let to_qb = Vec3::new(qb.world_pos.x - pos.x, 0.0, qb.world_pos.z - pos.z)
                        .normalize_or_zero();
                    intent.look_dir = if def_dist > 3.2 { to_qb } else { intent.move_dir };
                    intent.sprint = def_dist < 5.5 || to_spot.length() > 4.0;
                }
            }

            PlayAssignment::BallCarrierRun { waypoints_yards } => {
                if let Some(qb) = qb_snap.filter(|q| carrier_entity == Some(q.entity)) {
                    let mesh = qb.world_pos + Vec3::new(0.0, 0.0, drive_z * 0.8);
                    let to_mesh = Vec3::new(mesh.x - pos.x, 0.0, mesh.z - pos.z);
                    intent.move_dir = to_mesh.normalize_or_zero();
                    intent.look_dir = intent.move_dir;
                    intent.sprint = false;
                } else if let Some(&(rx, rf)) = waypoints_yards.get(p.route_waypoint_idx) {
                    let (wx, wz) = offense_local_to_world(los_yd, possession, rx, rf);
                    let mut desired = Vec3::new(wx - pos.x, 0.0, wz - pos.z).normalize_or_zero();
                    // RB gap-seeking vision: slide smoothly around congested linemen into open lanes!
                    for def in snaps.iter().filter(|s| s.team != p.team && !s.knocked_down) {
                        let away = Vec3::new(pos.x - def.world_pos.x, 0.0, pos.z - def.world_pos.z);
                        let d = away.length();
                        if d < 3.4 && d > 0.1 {
                            desired += (away / d) * ((3.4 - d) / 3.4) * 0.75;
                        }
                    }
                    intent.move_dir = desired.normalize_or_zero();
                    intent.look_dir = intent.move_dir;
                    intent.sprint = true;
                }
            }

            PlayAssignment::QbDropback { .. } => {
                intent.move_dir = Vec3::ZERO;
                intent.look_dir =
                    Vec3::new(ball_pos.x - pos.x, 0.0, ball_pos.z - pos.z).normalize_or_zero();
            }

            PlayAssignment::PassRush { lane_offset_yards } => {
                intent.low_pad_stance = p.is_engaged_blocking && p.shed_timer <= 0.0;
                let qb_or_carrier = carrier_snap
                    .or(qb_snap)
                    .map(|c| c.world_pos)
                    .unwrap_or_else(|| {
                        let (wx, wz) =
                            offense_local_to_world(los_yd, possession, lane_offset_yards, -5.0);
                        Vec3::new(wx, 0.0, wz)
                    });

                // Edge Rushers (DE / OLB) run an authentic WIDE SPEED-RUSH ARC around the OT's
                // outside shoulder before bending hard back inside at the QB!
                let is_edge = matches!(p.position, Position::De | Position::Olb)
                    || lane_offset_yards.abs() >= 2.2;
                let target_pos = if is_edge && elapsed < 1.35 && p.shed_timer <= 0.0 {
                    let edge_sign = if lane_offset_yards >= 0.0 { 1.0 } else { -1.0 };
                    let (ax, az) = offense_local_to_world(
                        los_yd,
                        possession,
                        lane_offset_yards + edge_sign * 2.1,
                        -3.8,
                    );
                    Vec3::new(ax, 0.0, az)
                } else {
                    qb_or_carrier
                };

                let to_t = Vec3::new(target_pos.x - pos.x, 0.0, target_pos.z - pos.z);
                intent.move_dir = to_t.normalize_or_zero();
                intent.look_dir = Vec3::new(
                    qb_or_carrier.x - pos.x,
                    0.0,
                    qb_or_carrier.z - pos.z,
                )
                .normalize_or_zero();
                intent.sprint = true;

                if p.is_engaged_blocking && p.action_cooldown <= 0.0 && elapsed > 0.65 {
                    intent.action_shove_or_tackle = true;
                }
            }

            // Man Coverage with realistic hip-flip cut reaction lag!
            PlayAssignment::ManCoverage {
                target_offense_slot,
                cushion_yards,
            } => {
                if let Some(wr) = snaps
                    .iter()
                    .find(|s| s.team == possession && s.slot == target_offense_slot)
                {
                    let react_rate = 3.2 + (p.attributes.awareness / 100.0) * 2.5;
                    p.tracked_target_vel = p
                        .tracked_target_vel
                        .lerp(wr.vel, (dt * react_rate).min(1.0));
                    let cushion_m = yards_to_meters(cushion_yards);
                    let target = wr.world_pos
                        + Vec3::new(0.0, 0.0, drive_z * cushion_m)
                        + p.tracked_target_vel * 0.24;
                    let to_t = Vec3::new(target.x - pos.x, 0.0, target.z - pos.z);
                    intent.move_dir = if to_t.length() > 0.45 {
                        to_t.normalize()
                    } else {
                        Vec3::ZERO
                    };
                    intent.look_dir =
                        Vec3::new(wr.world_pos.x - pos.x, 0.0, wr.world_pos.z - pos.z)
                            .normalize_or_zero();
                    intent.sprint = to_t.length() > 2.2;
                }
            }

            // TRUE Zone Coverage: drop to landmark with eyes on QB, shade threats INSIDE zone, pass off crossers!
            PlayAssignment::ZoneCoverage {
                anchor_yards,
                radius_yards,
            } => {
                let (ax, az) =
                    offense_local_to_world(los_yd, possession, anchor_yards.0, anchor_yards.1);
                let anchor = Vec3::new(ax, 0.0, az);
                let radius_m = yards_to_meters(radius_yards);

                // Find receivers strictly inside this defender's zone radius
                let intruder = snaps
                    .iter()
                    .filter(|s| {
                        s.team == possession
                            && s.pos.is_eligible_receiver()
                            && !s.knocked_down
                            && Vec2::new(s.world_pos.x - ax, s.world_pos.z - az).length()
                                <= radius_m
                    })
                    .min_by(|a, b| {
                        a.world_pos
                            .distance_squared(anchor)
                            .total_cmp(&b.world_pos.distance_squared(anchor))
                    });

                // Shade toward the threat while staying anchored inside our own zone (NEVER glue across field!)
                let dest = if let Some(wr) = intruder {
                    let shade_offset = Vec3::new(wr.world_pos.x - ax, 0.0, wr.world_pos.z - az)
                        .clamp_length_max(radius_m * 0.62);
                    anchor + shade_offset + Vec3::new(0.0, 0.0, drive_z * 1.4)
                } else {
                    anchor
                };

                let to_d = Vec3::new(dest.x - pos.x, 0.0, dest.z - pos.z);
                let dist = to_d.length();
                intent.move_dir = if dist > 0.55 {
                    to_d.normalize() * (dist / 2.5).clamp(0.45, 0.90)
                } else {
                    Vec3::ZERO
                };
                // Eyes stay on QB / football while backpedaling/shuffling in zone!
                let eye_target = qb_snap.map(|q| q.world_pos).unwrap_or(ball_pos);
                intent.look_dir =
                    Vec3::new(eye_target.x - pos.x, 0.0, eye_target.z - pos.z).normalize_or_zero();
                intent.sprint = dist > 4.5;
            }

            PlayAssignment::RunFitSpy { anchor_yards } => {
                let (ax, az) =
                    offense_local_to_world(los_yd, possession, anchor_yards.0, anchor_yards.1);
                let dest = if let Some(carrier) = carrier_snap {
                    let carrier_yd = z_to_offense_yard(carrier.world_pos.z, possession);
                    let rb_run_triggered =
                        elapsed > 0.95 && carrier.pos != Position::Qb && carrier_yd > los_yd - 3.5;
                    // Delayed QB blitz / contain if QB holds ball > 3.1s OR scrambles outside tackle box!
                    let qb_blitz_triggered = carrier.pos == Position::Qb
                        && (elapsed > 3.1 || carrier.world_pos.x.abs() > 4.8);
                    if rb_run_triggered || qb_blitz_triggered {
                        carrier.world_pos
                    } else {
                        Vec3::new(carrier.world_pos.x.clamp(ax - 5.0, ax + 5.0), 0.0, az)
                    }
                } else {
                    Vec3::new(ax, 0.0, az)
                };
                let to_d = Vec3::new(dest.x - pos.x, 0.0, dest.z - pos.z);
                intent.move_dir = if to_d.length() > 0.4 {
                    to_d.normalize()
                } else {
                    Vec3::ZERO
                };
                intent.look_dir =
                    Vec3::new(ball_pos.x - pos.x, 0.0, ball_pos.z - pos.z).normalize_or_zero();
                intent.sprint = to_d.length() > 2.0;
            }
        }

        if intent.look_dir.length_squared() < 0.01 {
            intent.look_dir = Vec3::new(0.0, 0.0, if is_offense { drive_z } else { -drive_z });
        }
    }

    if let Some(msg) = queued_handoff {
        handoff_writer.write(msg);
    }
    if let Some(msg) = queued_throw {
        throw_writer.write(msg);
    }
}

/// Draws clean 3D field-projected route/run/zone play art pre-snap (toggleable with `G`).
fn draw_presnap_play_art(
    mut gizmos: Gizmos,
    phase: Res<State<PlayPhase>>,
    match_state: Res<MatchState>,
    players: Query<&FootballPlayer>,
) {
    if *phase.get() != PlayPhase::PreSnap || !match_state.show_play_art {
        return;
    }
    if !matches!(
        match_state.rules.snap_kind,
        SnapKind::Scrimmage | SnapKind::TwoPointConversion
    ) {
        return;
    }

    let possession = match_state.rules.possession;
    let los_yd = match_state.rules.line_of_scrimmage_yd;
    let y = 0.08;

    for p in &players {
        if p.team == possession {
            match &p.assignment {
                PlayAssignment::Route { waypoints_yards } => {
                    let mut prev = Vec3::new(p.start_world_pos.x, y, p.start_world_pos.z);
                    let color = Color::srgb(1.0, 0.86, 0.18);
                    for &(rx, rf) in waypoints_yards {
                        let (dx, dz) = offense_delta_to_world(possession, rx, rf);
                        let next = Vec3::new(
                            (p.start_world_pos.x + dx)
                                .clamp(-FIELD_HALF_WIDTH_M + 1.0, FIELD_HALF_WIDTH_M - 1.0),
                            y,
                            (p.start_world_pos.z + dz)
                                .clamp(-FIELD_HALF_LENGTH_M + 1.0, FIELD_HALF_LENGTH_M - 1.0),
                        );
                        gizmos.line(prev, next, color);
                        prev = next;
                    }
                    gizmos.circle(
                        Isometry3d::new(prev, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)),
                        0.32,
                        color,
                    );
                }
                PlayAssignment::BallCarrierRun { waypoints_yards } => {
                    let mut prev = Vec3::new(p.start_world_pos.x, y, p.start_world_pos.z);
                    let color = Color::srgb(0.98, 0.35, 0.25);
                    for &(rx, rf) in waypoints_yards {
                        let (wx, wz) = offense_local_to_world(los_yd, possession, rx, rf);
                        let next = Vec3::new(wx, y, wz);
                        gizmos.line(prev, next, color);
                        prev = next;
                    }
                }
                _ => {}
            }
        } else if let PlayAssignment::ZoneCoverage {
            anchor_yards,
            radius_yards,
        } = &p.assignment
        {
            let (ax, az) =
                offense_local_to_world(los_yd, possession, anchor_yards.0, anchor_yards.1);
            let center = Vec3::new(ax, 0.05, az);
            gizmos.circle(
                Isometry3d::new(center, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)),
                yards_to_meters(*radius_yards) * 0.55,
                Color::srgba(0.25, 0.65, 1.0, 0.45),
            );
        }
    }
}
