use std::collections::HashMap;

use avian3d::prelude::*;
use bevy::prelude::*;
use gridiron_core::{Position, *};
use rand::Rng;

use crate::ball::{
    BallState, Football, GameLayer, HandoffMessage, PlayDeadMessage, ThrowBallMessage,
    ThrowChargeState,
};
use crate::camera::{align_camera_for_side, CameraRig};
use crate::field::{DefensiveStCall, MatchState};
use crate::officiating::{OfficiatingEventMessage, OfficiatingState, PendingPenaltyDecision};
use crate::player::mesh::{spawn_player_entity, PlayerVisualAssets};
use crate::player::{
    horizontal_dir_to_yaw, ControlState, FootballPlayer, HuddleBreakTarget, PlayPhase,
    PlayerControlIntent,
};

pub struct PlayPlugin;

impl Plugin for PlayPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MatchState>()
            .init_resource::<PlayClock>()
            .init_resource::<PreferredControlSlot>()
            .init_resource::<CpuCoordinatorState>()
            .init_resource::<HuddleBreakState>()
            .init_resource::<LivePlayStatTracker>()
            .add_message::<SnapBallMessage>()
            .add_message::<ResetFormationMessage>()
            .add_message::<BreakHuddleMessage>()
            .add_message::<SkipHuddleBreakMessage>()
            .add_systems(OnEnter(PlayPhase::PlayCall), spawn_huddle_on_playcall)
            .add_systems(OnEnter(PlayPhase::PreSnap), spawn_formation_on_presnap)
            .add_systems(
                Update,
                (
                    tick_match_clocks,
                    (
                        handle_reset_formation_message,
                        handle_break_huddle_message,
                        handle_skip_huddle_break,
                        tick_huddle_break_completion,
                        tick_cpu_presnap_coordinator,
                        handle_snap_ball_message,
                    )
                        .chain(),
                    track_live_carrier_for_stats,
                    handle_play_dead_messages,
                    tick_play_dead_timer,
                    draw_presnap_play_art,
                    draw_huddle_spot_marker,
                ),
            )
            .add_systems(FixedUpdate, run_player_ai);
    }
}

#[derive(Message)]
pub struct SnapBallMessage;

#[derive(Message)]
pub struct ResetFormationMessage;

#[derive(Message)]
pub struct BreakHuddleMessage;

#[derive(Message)]
pub struct SkipHuddleBreakMessage;

/// Tracks the authentic break-the-huddle transition after selecting a play in `PlayPhase::PlayCall`.
#[derive(Resource, Default)]
pub struct HuddleBreakState {
    /// True while players are actively jogging from the huddle out to their `PreSnap` formation marks.
    pub active: bool,
    /// Set by `PlayCall` play selection so entering `PreSnap` breaks smoothly from the huddle
    /// rather than despawning and teleporting everyone straight to the line.
    pub pending_break_from_huddle: bool,
    /// Elapsed seconds since breaking the huddle (safety cap guarantees completion).
    pub elapsed: f32,
}

#[derive(Resource, Default)]
pub struct PlayClock {
    pub live_elapsed: f32,
}

/// Remembers which slot the player prefers to control on Offense and on Defense
/// so switching sides of the ball always drops you onto your favorite position.
#[derive(Resource)]
pub struct PreferredControlSlot {
    pub offense_slot: usize,
    pub defense_slot: usize,
}

impl Default for PreferredControlSlot {
    fn default() -> Self {
        Self {
            offense_slot: 5, // QB
            defense_slot: 5, // ILB / MLB
        }
    }
}

/// Tracks CPU playcalling and pre-snap cadence timing when the CPU controls the offense or defense.
#[derive(Resource, Default)]
pub struct CpuCoordinatorState {
    pub snap_timer: f32,
    pub presnap_elapsed: f32,
    pub play_called_for_snap: bool,
    pub last_viewer_on_offense: Option<bool>,
}

/// Lightweight player identity snapshot for committing box-score stats at play resolution.
#[derive(Debug, Clone)]
pub struct StatPlayerRef {
    pub team: TeamSide,
    pub name: String,
    pub jersey: u8,
    pub position: Position,
}

impl StatPlayerRef {
    pub fn from_player(p: &FootballPlayer) -> Self {
        Self {
            team: p.team,
            name: p.name.clone(),
            jersey: p.jersey,
            position: p.position,
        }
    }

    pub fn as_tuple(&self) -> (&str, u8, Position) {
        (self.name.as_str(), self.jersey, self.position)
    }
}

/// Captures live play participants (passer, receiver, carrier, tackler, kicker) during a snap
/// so `handle_play_dead_messages` can record verified box-score stats into `MatchState.stats`.
#[derive(Resource, Default)]
pub struct LivePlayStatTracker {
    pub start_down: u8,
    pub start_possession: Option<TeamSide>,
    pub start_snap_kind: Option<SnapKind>,
    pub start_quarter: u8,
    pub passer: Option<StatPlayerRef>,
    pub receiver: Option<StatPlayerRef>,
    pub last_off_carrier: Option<StatPlayerRef>,
    pub last_def_carrier: Option<StatPlayerRef>,
    pub tackler: Option<StatPlayerRef>,
    pub kicker: Option<StatPlayerRef>,
    pub pass_was_forward: bool,
    pub pass_completed: bool,
    pub pass_intercepted: bool,
}

impl LivePlayStatTracker {
    pub fn reset_for_snap(&mut self, rules: &GameRulesState) {
        *self = Self {
            start_down: rules.down,
            start_possession: Some(rules.possession),
            start_snap_kind: Some(rules.snap_kind),
            start_quarter: rules.clock.quarter,
            ..default()
        };
    }
}

fn track_live_carrier_for_stats(
    phase: Res<State<PlayPhase>>,
    match_state: Res<MatchState>,
    ball_state: Res<BallState>,
    mut stats_tracker: ResMut<LivePlayStatTracker>,
    players: Query<&FootballPlayer>,
) {
    if *phase.get() != PlayPhase::LivePlay {
        return;
    }
    if let BallState::Held(ce) = *ball_state {
        if let Ok(p) = players.get(ce) {
            if p.team == match_state.rules.possession {
                stats_tracker.last_off_carrier = Some(StatPlayerRef::from_player(p));
            } else {
                stats_tracker.last_def_carrier = Some(StatPlayerRef::from_player(p));
            }
        }
    }
}

fn commit_resolved_play_stats(
    match_state: &mut MatchState,
    tracker: &LivePlayStatTracker,
    outcome: PlayOutcome,
    resolution: &PlayResolution,
) {
    let Some(off_team) = tracker.start_possession else {
        return;
    };
    let def_team = off_team.opponent();
    let snap_kind = tracker.start_snap_kind.unwrap_or(SnapKind::Scrimmage);

    if let Some(scorer) = resolution.scoring_team {
        match_state
            .stats
            .record_points(scorer, tracker.start_quarter, resolution.scored_points);
    }

    // Special teams kicks (FG / PAT)
    if matches!(snap_kind, SnapKind::FieldGoal | SnapKind::ExtraPointKick) {
        if let Some(ref kicker) = tracker.kicker {
            let is_pat = snap_kind == SnapKind::ExtraPointKick;
            let good = resolution.scored_points > 0 && resolution.scoring_team == Some(off_team);
            match_state
                .stats
                .record_kick(off_team, kicker.as_tuple(), is_pat, good);
        }
        return;
    }

    if snap_kind != SnapKind::Scrimmage {
        return;
    }

    if resolution.first_down {
        match_state.stats.team_mut(off_team).first_downs += 1;
    }
    if tracker.start_down == 3 {
        let t = match_state.stats.team_mut(off_team);
        t.third_down_attempts += 1;
        if resolution.first_down || (resolution.scored_points > 0 && resolution.scoring_team == Some(off_team)) {
            t.third_down_conversions += 1;
        }
    }

    let yds = resolution.yards_gained.round() as i32;
    let is_off_td = resolution.scoring_team == Some(off_team) && resolution.scored_points >= 6;
    let is_def_td = resolution.scoring_team == Some(def_team) && resolution.scored_points >= 6;

    if tracker.pass_was_forward {
        if let Some(ref passer) = tracker.passer {
            let rec_tuple = tracker.receiver.as_ref().map(|r| r.as_tuple());
            let completed = tracker.pass_completed && !tracker.pass_intercepted;
            let pass_yds = if completed { yds } else { 0 };
            match_state.stats.record_pass_play(
                off_team,
                passer.as_tuple(),
                rec_tuple,
                completed,
                pass_yds,
                is_off_td,
                tracker.pass_intercepted,
            );
        }
        if tracker.pass_intercepted {
            if let Some(ref interceptor) = tracker.last_def_carrier {
                match_state.stats.record_defensive_interception(
                    def_team,
                    interceptor.as_tuple(),
                    is_def_td,
                );
            }
        }
    } else if matches!(
        outcome,
        PlayOutcome::TackledAt { .. }
            | PlayOutcome::OutOfBoundsAt { .. }
            | PlayOutcome::Touchdown
            | PlayOutcome::Safety
    ) {
        if let Some(ref carrier) = tracker.last_off_carrier {
            let is_sack = carrier.position == Position::Qb && yds < 0;
            match_state
                .stats
                .record_rush_play(off_team, carrier.as_tuple(), yds, is_off_td);
            if let Some(ref tackler) = tracker.tackler {
                match_state
                    .stats
                    .record_tackle(tackler.team, tackler.as_tuple(), is_sack);
            }
            return;
        }
    }

    // Record fumble turnover / recovery stats
    match outcome {
        PlayOutcome::FumbleRecoveredAt { recovering_team, .. } => {
            let rec_ref = if recovering_team == off_team {
                tracker.last_off_carrier.as_ref()
            } else {
                tracker.last_def_carrier.as_ref()
            };
            match_state.stats.record_fumble_lost(
                off_team,
                recovering_team,
                rec_ref.map(|r| r.as_tuple()),
                is_def_td,
            );
        }
        PlayOutcome::FumbleOutOfBounds { last_team, .. } if last_team != off_team => {
            match_state
                .stats
                .record_fumble_lost(off_team, last_team, None, false);
        }
        _ => {}
    }

    if let Some(ref tackler) = tracker.tackler {
        match_state
            .stats
            .record_tackle(tackler.team, tackler.as_tuple(), false);
    }
}

/// Picks a situational offensive play (plus optional 4th-down Punt/FieldGoal snap kind) for CPU offense.
pub fn choose_cpu_offense_call(
    rules: &GameRulesState,
    off_plays: &[&PlayDefinition],
    roll: f32,
) -> (Option<SnapKind>, usize) {
    let r = roll.clamp(0.0, 0.9999);
    let idx_by_id = |id: &str| -> usize {
        off_plays
            .iter()
            .position(|p| p.id == id)
            .unwrap_or(0)
    };

    // 4th-down special teams decision
    if rules.snap_kind == SnapKind::Scrimmage && rules.down >= 4 {
        let cpu_score = match rules.possession {
            TeamSide::Home => rules.home_score,
            TeamSide::Away => rules.away_score,
        };
        let opp_score = match rules.possession {
            TeamSide::Home => rules.away_score,
            TeamSide::Away => rules.home_score,
        };
        let trailing = cpu_score < opp_score;
        let desperate = rules.clock.quarter >= 4 && rules.clock.quarter_secs < 90.0 && trailing;
        let need_td_late = rules.clock.quarter >= 4
            && rules.clock.quarter_secs < 120.0
            && opp_score.saturating_sub(cpu_score) > 3;

        if !desperate && !need_td_late {
            if rules.line_of_scrimmage_yd >= 63.0 {
                return (Some(SnapKind::FieldGoal), idx_by_id("quick_slants"));
            }
            if !(rules.line_of_scrimmage_yd >= 50.0 && rules.yards_to_go() <= 2.0) {
                return (Some(SnapKind::Punt), idx_by_id("quick_slants"));
            }
        }
    }

    let ytg = rules.yards_to_go();
    let los = rules.line_of_scrimmage_yd;

    // Goal-line or short yardage
    if rules.snap_kind == SnapKind::TwoPointConversion || los >= 95.0 || ytg <= 2.5 {
        let pick = if r < 0.25 {
            "power_dive"
        } else if r < 0.45 {
            "inside_zone"
        } else if r < 0.62 {
            "counter_left"
        } else if r < 0.80 {
            "quick_slants"
        } else {
            "mesh_cross"
        };
        return (None, idx_by_id(pick));
    }

    // Desperation end-of-half / end-of-game hail mary!
    if (rules.clock.quarter == 2 || rules.clock.quarter >= 4)
        && rules.clock.quarter_secs < 14.0
        && los < 70.0
    {
        return (None, idx_by_id("hail_mary"));
    }

    // Passing down (3rd & long or 2nd & very long)
    if (rules.down >= 3 && ytg >= 6.5) || ytg >= 12.0 {
        let pick = if r < 0.20 {
            "quick_slants"
        } else if r < 0.38 {
            "mesh_cross"
        } else if r < 0.56 {
            "curl_flats"
        } else if r < 0.74 {
            "corner_flood"
        } else if r < 0.88 {
            "pa_post"
        } else {
            "four_verticals"
        };
        return (None, idx_by_id(pick));
    }

    // Standard down: balanced mix across all 12 playbook designs
    let pick = if r < 0.14 {
        "inside_zone"
    } else if r < 0.26 {
        "sweep_right"
    } else if r < 0.36 {
        "counter_left"
    } else if r < 0.43 {
        "power_dive"
    } else if r < 0.54 {
        "quick_slants"
    } else if r < 0.64 {
        "mesh_cross"
    } else if r < 0.73 {
        "hb_swing_flat"
    } else if r < 0.82 {
        "curl_flats"
    } else if r < 0.90 {
        "corner_flood"
    } else if r < 0.96 {
        "pa_post"
    } else {
        "four_verticals"
    };
    (None, idx_by_id(pick))
}

/// Picks a situational defensive play across all 9 fronts/coverages for the CPU defense.
pub fn choose_cpu_defense_call(
    rules: &GameRulesState,
    def_plays: &[&PlayDefinition],
    roll: f32,
) -> usize {
    let r = roll.clamp(0.0, 0.9999);
    let idx_by_id = |id: &str| -> usize {
        def_plays
            .iter()
            .position(|p| p.id == id)
            .unwrap_or(0)
    };

    if rules.snap_kind == SnapKind::TwoPointConversion
        || rules.line_of_scrimmage_yd >= 93.0
        || rules.yards_to_go() <= 2.5
    {
        let pick = if r < 0.48 {
            "goal_line_stack"
        } else if r < 0.72 {
            "cover_1_man"
        } else if r < 0.88 {
            "double_agap_blitz"
        } else {
            "cover_0_blitz"
        };
        return idx_by_id(pick);
    }

    if rules.down >= 3 && rules.yards_to_go() >= 11.0 {
        let pick = if r < 0.38 {
            "cover_4_prevent"
        } else if r < 0.64 {
            "tampa_2"
        } else if r < 0.84 {
            "cover_3_sky"
        } else {
            "zone_blitz"
        };
        return idx_by_id(pick);
    }

    if rules.down >= 3 && rules.yards_to_go() >= 7.0 {
        let pick = if r < 0.26 {
            "cover_3_sky"
        } else if r < 0.48 {
            "tampa_2"
        } else if r < 0.68 {
            "cover_2_zone"
        } else if r < 0.82 {
            "zone_blitz"
        } else if r < 0.92 {
            "double_agap_blitz"
        } else {
            "cover_0_blitz"
        };
        return idx_by_id(pick);
    }

    let pick = if r < 0.20 {
        "cover_2_zone"
    } else if r < 0.38 {
        "cover_3_sky"
    } else if r < 0.52 {
        "tampa_2"
    } else if r < 0.66 {
        "cover_1_man"
    } else if r < 0.77 {
        "zone_blitz"
    } else if r < 0.86 {
        "double_agap_blitz"
    } else if r < 0.92 {
        "cover_4_prevent"
    } else if r < 0.96 {
        "cover_0_blitz"
    } else {
        "goal_line_stack"
    };
    idx_by_id(pick)
}

/// Decides whether CPU offense goes for a 2-point conversion vs. kicking the PAT.
pub fn choose_cpu_should_go_for_two(rules: &GameRulesState) -> bool {
    let (cpu, opp) = match rules.possession {
        TeamSide::Home => (rules.home_score, rules.away_score),
        TeamSide::Away => (rules.away_score, rules.home_score),
    };
    if rules.clock.quarter >= 4 && opp > cpu {
        let deficit = opp - cpu;
        matches!(deficit, 2 | 5 | 9 | 10)
    } else {
        false
    }
}

/// Returns the world-space center of the offensive or defensive huddle relative to the LOS.
/// Offense huddles ~7.5 yards behind the line of scrimmage; defense huddles ~6.5 yards on the
/// defensive side (safely clamped inside the end zones when backed up near either goal line).
pub fn huddle_center_world(los_yd: f32, possession: TeamSide, is_offense: bool) -> Vec3 {
    let huddle_yd = if is_offense {
        (los_yd - 7.5).clamp(-5.5, 93.0)
    } else {
        (los_yd + 6.5).clamp(7.0, 105.5)
    };
    Vec3::new(0.0, 0.0, offense_yard_to_z(huddle_yd, possession))
}

/// Computes authentic 2-row NFL huddle `(world_pos_xz, facing_yaw)` poses for all 11 slots:
/// - The playcaller (QB on offense, MLB/ILB on defense) stands on the back edge facing toward
///   the line of scrimmage directly into the huddle.
/// - The 10 teammates form a tight, symmetric two-row semicircle (6 front arc, 4 back arc in
///   the staggered gaps) sorted left-to-right to match their formation X so they fan out cleanly
///   without criss-crossing when the huddle breaks!
pub fn compute_huddle_layout(
    slots: &[PlayerSlot],
    los_yd: f32,
    possession: TeamSide,
    is_offense: bool,
) -> Vec<(Vec3, f32)> {
    let center = huddle_center_world(los_yd, possession, is_offense);
    let drive_z = drive_direction(possession);
    let fwd_dir = Vec3::new(0.0, 0.0, if is_offense { drive_z } else { -drive_z });
    let right_dir = Vec3::new(
        if is_offense {
            offense_right_x(possession)
        } else {
            -offense_right_x(possession)
        },
        0.0,
        0.0,
    );

    let caller_idx = if is_offense {
        slots
            .iter()
            .position(|s| s.position == Position::Qb)
            .unwrap_or_else(|| 5.min(slots.len().saturating_sub(1)))
    } else {
        slots
            .iter()
            .position(|s| s.position == Position::Ilb)
            .unwrap_or_else(|| 5.min(slots.len().saturating_sub(1)))
    };

    let caller_pos = Vec3::new(
        (center.x - fwd_dir.x * 1.45).clamp(-FIELD_HALF_WIDTH_M + 2.5, FIELD_HALF_WIDTH_M - 2.5),
        0.0,
        (center.z - fwd_dir.z * 1.45).clamp(-FIELD_HALF_LENGTH_M + 2.5, FIELD_HALF_LENGTH_M - 2.5),
    );
    let caller_yaw = horizontal_dir_to_yaw(fwd_dir);

    let mut poses = vec![(caller_pos, caller_yaw); slots.len()];

    // Partition the remaining teammates into front arc (6: linemen + TE/LBs) and back arc (4: skill/DBs)
    let mut front_indices: Vec<usize> = Vec::with_capacity(6);
    let mut back_indices: Vec<usize> = Vec::with_capacity(4);

    let mut non_callers: Vec<usize> = (0..slots.len()).filter(|&i| i != caller_idx).collect();
    // Sort by priority for front row: linemen first, then TE/FB/LB, then WRs/DBs
    non_callers.sort_by_key(|&i| {
        let pos = slots[i].position;
        if is_offense {
            if pos.is_offensive_line() {
                0
            } else if matches!(pos, Position::Te | Position::Fb) {
                1
            } else if matches!(pos, Position::Rb) {
                2
            } else {
                3
            }
        } else if matches!(pos, Position::De | Position::Dt | Position::Nt) {
            0
        } else if matches!(pos, Position::Ilb | Position::Olb) {
            1
        } else {
            2
        }
    });

    for idx in non_callers {
        if front_indices.len() < 6 {
            front_indices.push(idx);
        } else {
            back_indices.push(idx);
        }
    }

    // Sort each row left-to-right from the playcaller's facing perspective so breaking the huddle
    // fans every player cleanly toward their formation side without crossing paths!
    let viewer_x = |idx: usize| -> f32 {
        let ox = slots[idx].offset_yards.0;
        if is_offense { ox } else { -ox }
    };
    front_indices.sort_by(|&a, &b| viewer_x(a).total_cmp(&viewer_x(b)));
    back_indices.sort_by(|&a, &b| viewer_x(a).total_cmp(&viewer_x(b)));

    const FRONT_ANGLES_DEG: [f32; 6] = [-52.5, -31.5, -10.5, 10.5, 31.5, 52.5];
    const BACK_ANGLES_DEG: [f32; 4] = [-42.0, -21.0, 21.0, 42.0];
    let r_front = 2.85_f32;
    let r_back = 3.78_f32;

    for (slot_i, &idx) in front_indices.iter().enumerate() {
        let deg = FRONT_ANGLES_DEG
            .get(slot_i)
            .copied()
            .unwrap_or(0.0);
        let rad = deg.to_radians();
        let raw = caller_pos + fwd_dir * (r_front * rad.cos()) + right_dir * (r_front * rad.sin());
        let pos = Vec3::new(
            raw.x.clamp(-FIELD_HALF_WIDTH_M + 2.0, FIELD_HALF_WIDTH_M - 2.0),
            0.0,
            raw.z.clamp(-FIELD_HALF_LENGTH_M + 2.0, FIELD_HALF_LENGTH_M - 2.0),
        );
        let to_caller = Vec3::new(caller_pos.x - pos.x, 0.0, caller_pos.z - pos.z).normalize_or_zero();
        let yaw = if to_caller.length_squared() > 0.01 {
            horizontal_dir_to_yaw(to_caller)
        } else {
            horizontal_dir_to_yaw(-fwd_dir)
        };
        poses[idx] = (pos, yaw);
    }

    for (slot_i, &idx) in back_indices.iter().enumerate() {
        let deg = BACK_ANGLES_DEG
            .get(slot_i)
            .copied()
            .unwrap_or(0.0);
        let rad = deg.to_radians();
        let raw = caller_pos + fwd_dir * (r_back * rad.cos()) + right_dir * (r_back * rad.sin());
        let pos = Vec3::new(
            raw.x.clamp(-FIELD_HALF_WIDTH_M + 2.0, FIELD_HALF_WIDTH_M - 2.0),
            0.0,
            raw.z.clamp(-FIELD_HALF_LENGTH_M + 2.0, FIELD_HALF_LENGTH_M - 2.0),
        );
        let to_caller = Vec3::new(caller_pos.x - pos.x, 0.0, caller_pos.z - pos.z).normalize_or_zero();
        let yaw = if to_caller.length_squared() > 0.01 {
            horizontal_dir_to_yaw(to_caller)
        } else {
            horizontal_dir_to_yaw(-fwd_dir)
        };
        poses[idx] = (pos, yaw);
    }

    poses
}

fn compute_presnap_headline(match_state: &MatchState, control: &ControlState) -> String {
    let possession = match_state.rules.possession;
    let user_on_offense = control.user_team.is_none_or(|t| t == possession);
    let los_yd = match_state.rules.line_of_scrimmage_yd;
    let poss_abbr = match_state.team_abbr(possession);

    match match_state.rules.snap_kind {
        SnapKind::ExtraPointChoice => {
            if user_on_offense {
                format!(
                    "{poss_abbr} TRY: [1] KICK EXTRA POINT (1 PT)   |   [2] GO FOR 2-PT CONVERSION"
                )
            } else {
                format!("{poss_abbr} TRY — CPU CHOOSING PAT OR 2-PT...")
            }
        }
        SnapKind::Kickoff { from_yard } => {
            if user_on_offense {
                format!(
                    "{poss_abbr} KICKOFF FROM OWN {} — AIM [A/D], HOLD & RELEASE [SPACE/LMB] TO KICK",
                    from_yard as i32
                )
            } else {
                format!("{poss_abbr} KICKOFF — GET READY TO RETURN!")
            }
        }
        SnapKind::Punt => {
            if user_on_offense {
                "PUNT — AIM [A/D], LOFT [W/S], HOLD & RELEASE [SPACE/LMB] TO PUNT".to_string()
            } else {
                "PUNT RETURN — GET READY TO FIELD THE PUNT!".to_string()
            }
        }
        SnapKind::FieldGoal => {
            let fg_yds = (100.0 - los_yd + 17.0).round() as i32;
            if user_on_offense {
                format!("{fg_yds}-YD FIELD GOAL — AIM [A/D], HOLD & RELEASE [SPACE/LMB] TO KICK")
            } else {
                format!("DEFEND {fg_yds}-YD FIELD GOAL — RUSH THE KICK!")
            }
        }
        SnapKind::ExtraPointKick => {
            if user_on_offense {
                "33-YD EXTRA POINT — AIM [A/D], HOLD & RELEASE [SPACE/LMB] TO KICK".to_string()
            } else {
                "DEFEND EXTRA POINT — RUSH THE KICK!".to_string()
            }
        }
        SnapKind::TwoPointConversion => {
            if user_on_offense {
                "2-POINT CONVERSION FROM THE 2 — [B] HUDDLE  |  [SPACE] SNAP".to_string()
            } else {
                "DEFEND 2-POINT CONVERSION — [B] HUDDLE  |  [WASD] SHIFT!".to_string()
            }
        }
        SnapKind::Halftime => "HALFTIME — PRESS [ENTER] FOR 2ND HALF KICKOFF".to_string(),
        SnapKind::GameOver => format!(
            "FINAL: {} {} - {} {} — PRESS [ENTER] FOR NEW MATCH",
            match_state.team_abbr(TeamSide::Home),
            match_state.rules.home_score,
            match_state.rules.away_score,
            match_state.team_abbr(TeamSide::Away),
        ),
        SnapKind::Scrimmage => {
            if let Some(my_team) = control.user_team {
                if my_team == possession {
                    format!(
                        "OFFENSE: {}  |  [B] HUDDLE  |  [SPACE] SNAP",
                        match_state.active_offensive_play().name.to_uppercase()
                    )
                } else {
                    "DEFENSE — [B] HUDDLE  |  [WASD] SHIFT  |  [SPACE] READY".to_string()
                }
            } else {
                "PRESS SPACE TO SNAP".to_string()
            }
        }
    }
}

/// Spawns both the offensive huddle and defensive huddle on the field whenever entering `PlayCall`,
/// putting the user directly onto the QB (on offense) or MLB/captain (on defense) so both
/// First-Person (QB wrist coach + teammates facing you) and Third-Person (huddle view) shine!
fn spawn_huddle_on_playcall(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    visuals: Res<PlayerVisualAssets>,
    match_state: Res<MatchState>,
    mut ball_state: ResMut<BallState>,
    mut throw_charge: ResMut<ThrowChargeState>,
    mut control: ResMut<ControlState>,
    mut play_clock: ResMut<PlayClock>,
    mut huddle_break: ResMut<HuddleBreakState>,
    mut rig: ResMut<CameraRig>,
    existing_players: Query<Entity, With<FootballPlayer>>,
) {
    for entity in &existing_players {
        commands.entity(entity).despawn();
    }

    *ball_state = BallState::OnTeePreSnap;
    *throw_charge = ThrowChargeState::default();
    play_clock.live_elapsed = 0.0;
    huddle_break.active = false;
    huddle_break.pending_break_from_huddle = false;
    huddle_break.elapsed = 0.0;

    let possession = match_state.rules.possession;
    let defense_team = possession.opponent();
    let user_on_offense = control.user_team.is_none_or(|t| t == possession);
    let los_yd = match_state.rules.line_of_scrimmage_yd;

    let off_form = match_state.active_offensive_play().formation.clone();
    let def_form = match_state.active_defensive_play().formation.clone();
    let off_team_def = match_state.team(possession).clone();
    let def_team_def = match_state.team(defense_team).clone();

    let off_huddle = compute_huddle_layout(&off_form.slots, los_yd, possession, true);
    let def_huddle = compute_huddle_layout(&def_form.slots, los_yd, possession, false);

    let mut qb_entity: Option<Entity> = None;
    let mut off_fallback: Option<Entity> = None;
    let mut off_pos_counts: HashMap<Position, usize> = HashMap::new();
    for (idx, slot) in off_form.slots.iter().enumerate() {
        let occ = off_pos_counts.entry(slot.position).or_insert(0);
        let resolved = off_team_def.resolve_slot(slot.position, *occ, slot.jersey);
        *occ += 1;

        let (hpos, hyaw) = off_huddle[idx];
        let entity = spawn_player_entity(
            &mut commands,
            &mut meshes,
            &visuals,
            possession,
            idx,
            slot,
            &resolved,
            hpos,
            hyaw,
        );
        if off_fallback.is_none() {
            off_fallback = Some(entity);
        }
        if slot.position == Position::Qb {
            qb_entity = Some(entity);
        }
    }

    let mut mlb_entity: Option<Entity> = None;
    let mut def_fallback: Option<Entity> = None;
    let mut def_pos_counts: HashMap<Position, usize> = HashMap::new();
    for (idx, slot) in def_form.slots.iter().enumerate() {
        let occ = def_pos_counts.entry(slot.position).or_insert(0);
        let resolved = def_team_def.resolve_slot(slot.position, *occ, slot.jersey);
        *occ += 1;

        let (hpos, hyaw) = def_huddle[idx];
        let entity = spawn_player_entity(
            &mut commands,
            &mut meshes,
            &visuals,
            defense_team,
            idx,
            slot,
            &resolved,
            hpos,
            hyaw,
        );
        if def_fallback.is_none() {
            def_fallback = Some(entity);
        }
        if slot.position == Position::Ilb && mlb_entity.is_none() {
            mlb_entity = Some(entity);
        }
    }

    if user_on_offense {
        control.controlled = qb_entity.or(off_fallback);
    } else {
        control.controlled = mlb_entity.or(def_fallback);
    }

    // Orient camera cleanly into the huddle looking toward the Line of Scrimmage
    let drive_z = drive_direction(possession);
    let look_dir = Vec3::new(0.0, 0.0, if user_on_offense { drive_z } else { -drive_z });
    rig.yaw = horizontal_dir_to_yaw(look_dir);
    rig.pitch = -0.02;
    rig.coach_pan = Vec3::ZERO;
    rig.initialized = false;
}

fn spawn_formation_on_presnap(
    mut cpu_coord: ResMut<CpuCoordinatorState>,
    mut huddle_break: ResMut<HuddleBreakState>,
    mut reset_writer: MessageWriter<ResetFormationMessage>,
    mut break_writer: MessageWriter<BreakHuddleMessage>,
    existing_players: Query<Entity, With<FootballPlayer>>,
) {
    cpu_coord.presnap_elapsed = 0.0;
    cpu_coord.snap_timer = 4.2;
    if huddle_break.pending_break_from_huddle && existing_players.iter().next().is_some() {
        huddle_break.pending_break_from_huddle = false;
        break_writer.write(BreakHuddleMessage);
    } else {
        cpu_coord.play_called_for_snap = false;
        huddle_break.pending_break_from_huddle = false;
        huddle_break.active = false;
        huddle_break.elapsed = 0.0;
        reset_writer.write(ResetFormationMessage);
    }
}

/// Breaks both teams out of the huddle after a play is called, updating assignments/personnel and
/// sending every player smoothly jogging to their exact `PreSnap` formation marks!
fn handle_break_huddle_message(
    mut commands: Commands,
    mut reader: MessageReader<BreakHuddleMessage>,
    mut meshes: ResMut<Assets<Mesh>>,
    visuals: Res<PlayerVisualAssets>,
    mut match_state: ResMut<MatchState>,
    mut officiating: ResMut<OfficiatingState>,
    mut ball_state: ResMut<BallState>,
    mut throw_charge: ResMut<ThrowChargeState>,
    mut control: ResMut<ControlState>,
    mut play_clock: ResMut<PlayClock>,
    mut cpu_coord: ResMut<CpuCoordinatorState>,
    mut huddle_break: ResMut<HuddleBreakState>,
    mut stat_tracker: ResMut<LivePlayStatTracker>,
    mut rig: ResMut<CameraRig>,
    preferred: Res<PreferredControlSlot>,
    mut existing_players: Query<(Entity, &mut FootballPlayer, &Transform)>,
) {
    if reader.read().count() == 0 {
        return;
    }

    *ball_state = BallState::OnTeePreSnap;
    *throw_charge = ThrowChargeState::default();
    play_clock.live_elapsed = 0.0;

    let possession = match_state.rules.possession;
    let defense_team = possession.opponent();
    let user_on_offense = control.user_team.is_none_or(|t| t == possession);
    let cpu_calls_offense =
        control.ai_takes_over_controlled || control.user_team != Some(possession);
    let cpu_calls_defense =
        control.ai_takes_over_controlled || control.user_team != Some(defense_team);

    if !cpu_coord.play_called_for_snap {
        let mut rng = rand::rng();
        if cpu_calls_offense
            && matches!(
                match_state.rules.snap_kind,
                SnapKind::Scrimmage | SnapKind::TwoPointConversion
            )
        {
            let off_plays = match_state.playbooks.scrimmage_offense();
            let (snap_override, play_idx) =
                choose_cpu_offense_call(&match_state.rules, &off_plays, rng.random::<f32>());
            match_state.offensive_play_idx = play_idx;
            if let Some(new_snap) = snap_override {
                match_state.rules.snap_kind = new_snap;
            }
        }
        if cpu_calls_defense
            && matches!(
                match_state.rules.snap_kind,
                SnapKind::Scrimmage | SnapKind::TwoPointConversion
            )
        {
            let def_plays = match_state.playbooks.scrimmage_defense();
            match_state.defensive_play_idx =
                choose_cpu_defense_call(&match_state.rules, &def_plays, rng.random::<f32>());
        }

        cpu_coord.play_called_for_snap = true;
        cpu_coord.presnap_elapsed = 0.0;
        cpu_coord.snap_timer = if match_state.rules.snap_kind == SnapKind::ExtraPointChoice {
            1.2
        } else if control.user_team.is_some() && !user_on_offense {
            4.2
        } else {
            1.6
        };
    }

    officiating.reset_for_snap(&match_state.rules);
    stat_tracker.reset_for_snap(&match_state.rules);

    let snap_kind = match_state.rules.snap_kind;
    let los_yd = match_state.rules.line_of_scrimmage_yd;
    let drive_z = drive_direction(possession);
    let off_yaw = horizontal_dir_to_yaw(Vec3::new(0.0, 0.0, drive_z));
    let def_yaw = horizontal_dir_to_yaw(Vec3::new(0.0, 0.0, -drive_z));

    let off_form = match_state.active_offensive_play().formation.clone();
    let def_form = match_state.active_defensive_play().formation.clone();
    let off_team_def = match_state.team(possession).clone();
    let def_team_def = match_state.team(defense_team).clone();

    // Map existing huddle players by (team, slot_index) so we preserve them seamlessly in-place
    let mut existing_map: HashMap<(TeamSide, usize), (Entity, Position, u8, Vec3, f32)> =
        HashMap::new();
    for (e, fp, tf) in &existing_players {
        existing_map.insert(
            (fp.team, fp.slot_index),
            (e, fp.position, fp.jersey, tf.translation, fp.facing_yaw),
        );
    }

    let off_huddle_fallback = compute_huddle_layout(&off_form.slots, los_yd, possession, true);
    let def_huddle_fallback = compute_huddle_layout(&def_form.slots, los_yd, possession, false);
    let no_player_collide = CollisionLayers::new(GameLayer::Player, [GameLayer::World]);

    let mut chosen_controlled: Option<Entity> = None;
    let mut qb_fallback: Option<Entity> = None;
    let mut kicker_fallback: Option<Entity> = None;
    let mut returner_fallback: Option<Entity> = None;
    let mut defense_fallback: Option<Entity> = None;
    let mut target_by_entity: HashMap<Entity, (Vec3, f32)> = HashMap::with_capacity(22);

    let mut off_pos_counts: HashMap<Position, usize> = HashMap::new();
    for (idx, slot) in off_form.slots.iter().enumerate() {
        let occ = off_pos_counts.entry(slot.position).or_insert(0);
        let resolved = off_team_def.resolve_slot(slot.position, *occ, slot.jersey);
        *occ += 1;

        let (wx, wz) =
            offense_local_to_world(los_yd, possession, slot.offset_yards.0, slot.offset_yards.1);
        let dest_xz = Vec3::new(wx, 0.0, wz);

        let (entity, cur_pos) = if let Some((e, prev_pos, prev_jersey, hpos, hyaw)) =
            existing_map.remove(&(possession, idx))
        {
            if prev_pos == slot.position && prev_jersey == resolved.jersey {
                if let Ok((_, mut fp, _)) = existing_players.get_mut(e) {
                    fp.assignment = slot.assignment.clone();
                    fp.route_waypoint_idx = 0;
                    fp.start_world_pos = Vec3::new(wx, hpos.y, wz);
                }
                (e, hpos)
            } else {
                // Personnel sub (e.g. FB or Punter/Kicker): spawn right inside the huddle so they jog out!
                commands.entity(e).despawn();
                let new_e = spawn_player_entity(
                    &mut commands,
                    &mut meshes,
                    &visuals,
                    possession,
                    idx,
                    slot,
                    &resolved,
                    Vec3::new(hpos.x, 0.0, hpos.z),
                    hyaw,
                );
                (new_e, hpos)
            }
        } else {
            let (hpos, hyaw) = off_huddle_fallback[idx];
            let new_e = spawn_player_entity(
                &mut commands,
                &mut meshes,
                &visuals,
                possession,
                idx,
                slot,
                &resolved,
                hpos,
                hyaw,
            );
            (new_e, hpos)
        };

        let dist = Vec2::new(dest_xz.x - cur_pos.x, dest_xz.z - cur_pos.z).length();
        let start_delay = if matches!(slot.position, Position::Qb | Position::C) {
            0.0
        } else if slot.position.is_offensive_line() {
            0.05 + (idx as f32) * 0.015
        } else {
            0.08 + ((idx % 4) as f32) * 0.025
        };
        let jog_speed = (dist / 1.85).clamp(4.6, 8.2);
        target_by_entity.insert(entity, (dest_xz, off_yaw));
        commands.entity(entity).insert((
            HuddleBreakTarget {
                dest: dest_xz,
                final_yaw: off_yaw,
                start_delay,
                elapsed: 0.0,
                jog_speed,
                arrived: false,
                user_controlled: false,
            },
            no_player_collide,
        ));

        if slot.position == Position::Qb {
            qb_fallback = Some(entity);
        }
        if matches!(slot.assignment, PlayAssignment::Kicker { .. }) {
            kicker_fallback = Some(entity);
            stat_tracker.kicker = Some(StatPlayerRef {
                team: possession,
                name: resolved.name.clone(),
                jersey: resolved.jersey,
                position: resolved.position,
            });
        }
        if user_on_offense && preferred.offense_slot == idx {
            chosen_controlled = Some(entity);
        }
    }

    let mut def_pos_counts: HashMap<Position, usize> = HashMap::new();
    for (idx, slot) in def_form.slots.iter().enumerate() {
        let occ = def_pos_counts.entry(slot.position).or_insert(0);
        let resolved = def_team_def.resolve_slot(slot.position, *occ, slot.jersey);
        *occ += 1;

        let (wx, raw_wz) =
            offense_local_to_world(los_yd, possession, slot.offset_yards.0, slot.offset_yards.1);
        let wz = raw_wz.clamp(-FIELD_HALF_LENGTH_M + 2.0, FIELD_HALF_LENGTH_M - 2.0);
        let dest_xz = Vec3::new(wx, 0.0, wz);

        let (mut entity, mut cur_pos) = if let Some((e, prev_pos, prev_jersey, hpos, hyaw)) =
            existing_map.remove(&(defense_team, idx))
        {
            if prev_pos == slot.position && prev_jersey == resolved.jersey {
                if let Ok((_, mut fp, _)) = existing_players.get_mut(e) {
                    fp.assignment = slot.assignment.clone();
                    fp.route_waypoint_idx = 0;
                    fp.start_world_pos = Vec3::new(wx, hpos.y, wz);
                }
                (e, hpos)
            } else {
                commands.entity(e).despawn();
                let new_e = spawn_player_entity(
                    &mut commands,
                    &mut meshes,
                    &visuals,
                    defense_team,
                    idx,
                    slot,
                    &resolved,
                    Vec3::new(hpos.x, 0.0, hpos.z),
                    hyaw,
                );
                (new_e, hpos)
            }
        } else {
            let (hpos, hyaw) = def_huddle_fallback[idx];
            let new_e = spawn_player_entity(
                &mut commands,
                &mut meshes,
                &visuals,
                defense_team,
                idx,
                slot,
                &resolved,
                hpos,
                hyaw,
            );
            (new_e, hpos)
        };

        // Deep Punt/Kick Returners trot out well behind the line huddle (~8m ahead of their deep mark)
        // instead of having to sprint 32 yards backward from the LOS before the punt!
        if matches!(slot.assignment, PlayAssignment::KickReturner)
            && Vec2::new(dest_xz.x - cur_pos.x, dest_xz.z - cur_pos.z).length() > 14.0
        {
            let start_z = (dest_xz.z - drive_z * 6.5)
                .clamp(-FIELD_HALF_LENGTH_M + 2.5, FIELD_HALF_LENGTH_M - 2.5);
            let deep_start = Vec3::new(dest_xz.x, 0.0, start_z);
            commands.entity(entity).despawn();
            entity = spawn_player_entity(
                &mut commands,
                &mut meshes,
                &visuals,
                defense_team,
                idx,
                slot,
                &resolved,
                deep_start,
                def_yaw,
            );
            cur_pos = deep_start;
        }

        let dist = Vec2::new(dest_xz.x - cur_pos.x, dest_xz.z - cur_pos.z).length();
        let start_delay = if slot.position == Position::Ilb {
            0.0
        } else {
            0.04 + ((idx % 5) as f32) * 0.02
        };
        let jog_speed = (dist / 1.75).clamp(4.8, 8.5);
        target_by_entity.insert(entity, (dest_xz, def_yaw));
        commands.entity(entity).insert((
            HuddleBreakTarget {
                dest: dest_xz,
                final_yaw: def_yaw,
                start_delay,
                elapsed: 0.0,
                jog_speed,
                arrived: false,
                user_controlled: false,
            },
            no_player_collide,
        ));

        if matches!(slot.assignment, PlayAssignment::KickReturner) {
            returner_fallback = Some(entity);
        }
        if defense_fallback.is_none() || slot.position == Position::Ilb {
            defense_fallback = Some(entity);
        }
        if !user_on_offense && preferred.defense_slot == idx {
            chosen_controlled = Some(entity);
        }
    }

    // Despawn any leftover entities not claimed by either formation
    for (_, (e, _, _, _, _)) in existing_map {
        commands.entity(e).despawn();
    }

    if snap_kind.is_kick_play() {
        if user_on_offense {
            control.controlled = kicker_fallback.or(chosen_controlled).or(qb_fallback);
        } else {
            control.controlled = returner_fallback
                .or(chosen_controlled)
                .or(defense_fallback);
        }
    } else if user_on_offense {
        control.controlled = chosen_controlled.or(qb_fallback);
    } else {
        control.controlled = chosen_controlled.or(defense_fallback);
    }

    // Mark the human-controlled player so THEY walk to their exact formation spot with WASD
    // instead of being moved automatically!
    if !control.ai_takes_over_controlled {
        if let Some(ctrl_e) = control.controlled {
            if let Some(&(ctrl_dest, ctrl_yaw)) = target_by_entity.get(&ctrl_e) {
                commands.entity(ctrl_e).insert(HuddleBreakTarget {
                    dest: ctrl_dest,
                    final_yaw: ctrl_yaw,
                    start_delay: 0.0,
                    elapsed: 0.0,
                    jog_speed: 5.0,
                    arrived: false,
                    user_controlled: true,
                });
            }
        }
    }

    huddle_break.active = true;
    huddle_break.elapsed = 0.0;
    cpu_coord.last_viewer_on_offense = Some(user_on_offense);

    let play_name = if user_on_offense {
        match_state.active_offensive_play().name.to_uppercase()
    } else {
        match_state.active_defensive_play().name.to_uppercase()
    };
    match_state.last_headline = if control.ai_takes_over_controlled {
        format!("BREAK! {play_name} — HEADING TO THE LINE  |  [SPACE] SET NOW")
    } else {
        format!("BREAK! {play_name} — WALK TO YOUR SPOT [WASD]  |  [SPACE] SET NOW")
    };

    // Gently level camera pitch as the QB breaks the huddle toward the line
    rig.pitch = -0.04;
}

fn finish_huddle_break_now(
    commands: &mut Commands,
    match_state: &mut MatchState,
    control: &ControlState,
    huddle_break: &mut HuddleBreakState,
    force_snap_user: bool,
    players: &mut Query<(
        Entity,
        &mut FootballPlayer,
        &mut PlayerControlIntent,
        &mut Transform,
        &mut LinearVelocity,
        &mut HuddleBreakTarget,
    )>,
) {
    let full_layers = CollisionLayers::new(
        GameLayer::Player,
        [GameLayer::World, GameLayer::Player, GameLayer::Ragdoll],
    );
    for (entity, mut fp, mut intent, mut tf, mut vel, bt) in players.iter_mut() {
        if !bt.user_controlled || force_snap_user {
            tf.translation.x = bt.dest.x;
            tf.translation.z = bt.dest.z;
            fp.facing_yaw = bt.final_yaw;
            tf.rotation = Quat::from_rotation_y(bt.final_yaw);
        }
        fp.start_world_pos = Vec3::new(tf.translation.x, tf.translation.y, tf.translation.z);
        vel.0 = Vec3::ZERO;
        intent.move_dir = Vec3::ZERO;
        intent.sprint = false;
        commands
            .entity(entity)
            .remove::<HuddleBreakTarget>()
            .insert(full_layers);
    }
    huddle_break.active = false;
    huddle_break.elapsed = 0.0;
    match_state.last_headline = compute_presnap_headline(match_state, control);
}

fn handle_skip_huddle_break(
    mut commands: Commands,
    mut reader: MessageReader<SkipHuddleBreakMessage>,
    mut match_state: ResMut<MatchState>,
    control: Res<ControlState>,
    mut huddle_break: ResMut<HuddleBreakState>,
    mut players: Query<(
        Entity,
        &mut FootballPlayer,
        &mut PlayerControlIntent,
        &mut Transform,
        &mut LinearVelocity,
        &mut HuddleBreakTarget,
    )>,
) {
    if reader.read().count() == 0 || !huddle_break.active {
        return;
    }
    finish_huddle_break_now(
        &mut commands,
        &mut match_state,
        &control,
        &mut huddle_break,
        true,
        &mut players,
    );
}

fn tick_huddle_break_completion(
    mut commands: Commands,
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    mut match_state: ResMut<MatchState>,
    control: Res<ControlState>,
    mut huddle_break: ResMut<HuddleBreakState>,
    mut players: Query<(
        Entity,
        &mut FootballPlayer,
        &mut PlayerControlIntent,
        &mut Transform,
        &mut LinearVelocity,
        &mut HuddleBreakTarget,
    )>,
) {
    if !huddle_break.active {
        return;
    }
    if *phase.get() != PlayPhase::PreSnap {
        huddle_break.active = false;
        huddle_break.elapsed = 0.0;
        return;
    }

    huddle_break.elapsed += time.delta_secs();
    let mut any_targets = false;
    let mut all_ai_arrived = true;
    let mut user_waiting = false;

    for (entity, mut fp, _, mut tf, mut vel, mut bt) in &mut players {
        any_targets = true;
        // Keep manual-walk ownership synced if the user switches players with Tab/Q or toggles AI!
        bt.user_controlled =
            !control.ai_takes_over_controlled && control.controlled == Some(entity);

        if bt.user_controlled {
            if !bt.arrived {
                user_waiting = true;
            }
        } else if !bt.arrived {
            // Safety timeout settles any lingering AI player cleanly without ever teleporting the user!
            if huddle_break.elapsed >= 3.2 {
                tf.translation.x = bt.dest.x;
                tf.translation.z = bt.dest.z;
                fp.facing_yaw = bt.final_yaw;
                tf.rotation = Quat::from_rotation_y(bt.final_yaw);
                vel.0 = Vec3::ZERO;
                bt.arrived = true;
            } else {
                all_ai_arrived = false;
            }
        }
    }

    if all_ai_arrived && user_waiting {
        let waiting_hl = "TEAM SET — WALK TO YOUR MARK [WASD]  |  [SPACE] SET NOW";
        if match_state.last_headline != waiting_hl {
            match_state.last_headline = waiting_hl.to_string();
        }
    }

    if !any_targets || (all_ai_arrived && !user_waiting) {
        finish_huddle_break_now(
            &mut commands,
            &mut match_state,
            &control,
            &mut huddle_break,
            false,
            &mut players,
        );
    }
}

/// Advances CPU pre-snap cadence and Extra Point choice when CPU controls the offense.
fn tick_cpu_presnap_coordinator(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    mut match_state: ResMut<MatchState>,
    control: Res<ControlState>,
    officiating: Res<OfficiatingState>,
    huddle_break: Res<HuddleBreakState>,
    mut cpu_coord: ResMut<CpuCoordinatorState>,
    mut snap_writer: MessageWriter<SnapBallMessage>,
    mut reset_writer: MessageWriter<ResetFormationMessage>,
) {
    if *phase.get() != PlayPhase::PreSnap
        || huddle_break.active
        || officiating.pending_decision.is_some()
        || !cpu_coord.play_called_for_snap
    {
        return;
    }

    let dt = time.delta_secs();
    cpu_coord.presnap_elapsed += dt;

    let possession = match_state.rules.possession;
    let cpu_controls_offense =
        control.ai_takes_over_controlled || control.user_team != Some(possession);
    if !cpu_controls_offense {
        return;
    }

    match match_state.rules.snap_kind {
        SnapKind::ExtraPointChoice => {
            cpu_coord.snap_timer -= dt;
            if cpu_coord.snap_timer <= 0.0 {
                if choose_cpu_should_go_for_two(&match_state.rules) {
                    match_state.rules.choose_two_point_conversion();
                } else {
                    match_state.rules.choose_extra_point_kick();
                }
                cpu_coord.play_called_for_snap = false;
                cpu_coord.snap_timer = 4.2;
                reset_writer.write(ResetFormationMessage);
            }
        }
        SnapKind::Scrimmage | SnapKind::TwoPointConversion => {
            cpu_coord.snap_timer -= dt;
            // Show a clear live cadence countdown when human is on Defense so you can read & time the snap!
            if control.user_team.is_some() && !control.ai_takes_over_controlled {
                let rem = cpu_coord.snap_timer.max(0.0);
                match_state.last_headline = if rem > 0.9 {
                    format!(
                        "DEFENSE — CPU SNAP IN {rem:.1}s  |  [1-5] PLAY  |  [WASD] SHIFT  |  [SPACE] READY"
                    )
                } else {
                    "DEFENSE — SET... HUT!  (GET READY FOR THE SNAP!)".to_string()
                };
            }
            if cpu_coord.snap_timer <= 0.0 {
                snap_writer.write(SnapBallMessage);
            }
        }
        _ => {}
    }
}

fn tick_match_clocks(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    ball_state: Res<BallState>,
    officiating: Res<OfficiatingState>,
    huddle_break: Res<HuddleBreakState>,
    mut match_state: ResMut<MatchState>,
    mut play_dead_writer: MessageWriter<PlayDeadMessage>,
    mut reset_writer: MessageWriter<ResetFormationMessage>,
) {
    let cur_phase = *phase.get();
    // Pause clocks during MatchSetup, PlayCall playbook browsing, or Accept/Decline penalty prompts.
    if matches!(cur_phase, PlayPhase::MatchSetup | PlayPhase::PlayCall)
        || officiating.pending_decision.is_some()
    {
        return;
    }

    let is_live = cur_phase == PlayPhase::LivePlay;
    let is_presnap = cur_phase == PlayPhase::PreSnap && !huddle_break.active;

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
                "FINAL SCORE: {} {} - {} {} — PRESS [ENTER] FOR NEW MATCH",
                match_state.team_abbr(TeamSide::Home),
                match_state.rules.home_score,
                match_state.rules.away_score,
                match_state.team_abbr(TeamSide::Away),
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
    mut cpu_coord: ResMut<CpuCoordinatorState>,
    mut huddle_break: ResMut<HuddleBreakState>,
    mut stat_tracker: ResMut<LivePlayStatTracker>,
    mut rig: ResMut<CameraRig>,
    preferred: Res<PreferredControlSlot>,
    existing_players: Query<Entity, With<FootballPlayer>>,
) {
    if reader.read().count() == 0 {
        return;
    }

    huddle_break.active = false;
    huddle_break.pending_break_from_huddle = false;
    huddle_break.elapsed = 0.0;

    for entity in &existing_players {
        commands.entity(entity).despawn();
    }

    *ball_state = BallState::OnTeePreSnap;
    *throw_charge = ThrowChargeState::default();
    play_clock.live_elapsed = 0.0;

    let possession = match_state.rules.possession;
    let defense_team = possession.opponent();
    let user_on_offense = control.user_team.is_none_or(|t| t == possession);
    let cpu_calls_offense =
        control.ai_takes_over_controlled || control.user_team != Some(possession);
    let cpu_calls_defense =
        control.ai_takes_over_controlled || control.user_team != Some(defense_team);

    // Let CPU coordinators make situational calls once per new snap (never mid-audible!)
    if !cpu_coord.play_called_for_snap {
        let mut rng = rand::rng();
        if cpu_calls_offense
            && matches!(
                match_state.rules.snap_kind,
                SnapKind::Scrimmage | SnapKind::TwoPointConversion
            )
        {
            let off_plays = match_state.playbooks.scrimmage_offense();
            let (snap_override, play_idx) =
                choose_cpu_offense_call(&match_state.rules, &off_plays, rng.random::<f32>());
            match_state.offensive_play_idx = play_idx;
            if let Some(new_snap) = snap_override {
                match_state.rules.snap_kind = new_snap;
            }
        }
        if cpu_calls_defense
            && matches!(
                match_state.rules.snap_kind,
                SnapKind::Scrimmage | SnapKind::TwoPointConversion
            )
        {
            let def_plays = match_state.playbooks.scrimmage_defense();
            match_state.defensive_play_idx =
                choose_cpu_defense_call(&match_state.rules, &def_plays, rng.random::<f32>());
        }

        cpu_coord.play_called_for_snap = true;
        cpu_coord.presnap_elapsed = 0.0;
        cpu_coord.snap_timer = if match_state.rules.snap_kind == SnapKind::ExtraPointChoice {
            1.2
        } else if control.user_team.is_some() && !user_on_offense {
            // Give human defender plenty of time to read the formation, pick [1-5] defense, & shift!
            4.2
        } else {
            1.6
        };
    } else if cpu_calls_offense {
        // User changed their defensive call pre-snap -> ensure CPU doesn't snap mid-audible!
        cpu_coord.snap_timer = cpu_coord.snap_timer.max(2.0);
    }

    officiating.reset_for_snap(&match_state.rules);
    stat_tracker.reset_for_snap(&match_state.rules);

    let snap_kind = match_state.rules.snap_kind;
    let los_yd = match_state.rules.line_of_scrimmage_yd;
    let drive_z = drive_direction(possession);
    let off_yaw = horizontal_dir_to_yaw(Vec3::new(0.0, 0.0, drive_z));
    let def_yaw = horizontal_dir_to_yaw(Vec3::new(0.0, 0.0, -drive_z));

    match_state.last_headline = compute_presnap_headline(&match_state, &control);

    let off_form = match_state.active_offensive_play().formation.clone();
    let def_form = match_state.active_defensive_play().formation.clone();
    let off_team_def = match_state.team(possession).clone();
    let def_team_def = match_state.team(defense_team).clone();

    let mut chosen_controlled: Option<Entity> = None;
    let mut qb_fallback: Option<Entity> = None;
    let mut kicker_fallback: Option<Entity> = None;
    let mut returner_fallback: Option<Entity> = None;
    let mut defense_fallback: Option<Entity> = None;

    let mut off_pos_counts: HashMap<Position, usize> = HashMap::new();
    for (idx, slot) in off_form.slots.iter().enumerate() {
        let occ = off_pos_counts.entry(slot.position).or_insert(0);
        let resolved = off_team_def.resolve_slot(slot.position, *occ, slot.jersey);
        *occ += 1;

        let (wx, wz) =
            offense_local_to_world(los_yd, possession, slot.offset_yards.0, slot.offset_yards.1);
        let entity = spawn_player_entity(
            &mut commands,
            &mut meshes,
            &visuals,
            possession,
            idx,
            slot,
            &resolved,
            Vec3::new(wx, 0.0, wz),
            off_yaw,
        );
        if slot.position == Position::Qb {
            qb_fallback = Some(entity);
        }
        if matches!(slot.assignment, PlayAssignment::Kicker { .. }) {
            kicker_fallback = Some(entity);
            stat_tracker.kicker = Some(StatPlayerRef {
                team: possession,
                name: resolved.name.clone(),
                jersey: resolved.jersey,
                position: resolved.position,
            });
        }
        if user_on_offense && preferred.offense_slot == idx {
            chosen_controlled = Some(entity);
        }
    }

    let mut def_pos_counts: HashMap<Position, usize> = HashMap::new();
    for (idx, slot) in def_form.slots.iter().enumerate() {
        let occ = def_pos_counts.entry(slot.position).or_insert(0);
        let resolved = def_team_def.resolve_slot(slot.position, *occ, slot.jersey);
        *occ += 1;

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
            &resolved,
            Vec3::new(wx, 0.0, wz),
            def_yaw,
        );
        if matches!(slot.assignment, PlayAssignment::KickReturner) {
            returner_fallback = Some(entity);
        }
        if defense_fallback.is_none() || slot.position == Position::Ilb {
            defense_fallback = Some(entity);
        }
        if !user_on_offense && preferred.defense_slot == idx {
            chosen_controlled = Some(entity);
        }
    }

    // Put player cleanly on their chosen team's natural role (QB/Kicker on Offense, MLB/Returner on Defense)
    if snap_kind.is_kick_play() {
        if user_on_offense {
            control.controlled = kicker_fallback.or(chosen_controlled).or(qb_fallback);
        } else {
            control.controlled = returner_fallback
                .or(chosen_controlled)
                .or(defense_fallback);
        }
    } else if user_on_offense {
        control.controlled = chosen_controlled.or(qb_fallback);
    } else {
        control.controlled = chosen_controlled.or(defense_fallback);
    }

    // Re-orient camera toward the line of scrimmage whenever switching between Offense & Defense!
    if !rig.initialized || cpu_coord.last_viewer_on_offense != Some(user_on_offense) {
        align_camera_for_side(&mut rig, possession, control.user_team);
        cpu_coord.last_viewer_on_offense = Some(user_on_offense);
    }
}

fn handle_snap_ball_message(
    mut reader: MessageReader<SnapBallMessage>,
    phase: Res<State<PlayPhase>>,
    mut next_phase: ResMut<NextState<PlayPhase>>,
    mut match_state: ResMut<MatchState>,
    mut officiating: ResMut<OfficiatingState>,
    huddle_break: Res<HuddleBreakState>,
    mut off_writer: MessageWriter<OfficiatingEventMessage>,
    mut ball_state: ResMut<BallState>,
    mut play_clock: ResMut<PlayClock>,
    players: Query<(Entity, &FootballPlayer, &Transform)>,
) {
    if reader.read().count() == 0 || *phase.get() != PlayPhase::PreSnap || huddle_break.active {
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
    stat_tracker: Res<LivePlayStatTracker>,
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
            control.user_team.or_else(|| {
                control
                    .controlled
                    .and_then(|e| players.get(e).ok())
                    .map(|p| p.team)
            })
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
                commit_resolved_play_stats(&mut match_state, &stat_tracker, msg.outcome, &resolution);
                let q_ev = match_state.rules.check_quarter_expiration_after_play();
                let raw_hl = match q_ev {
                    ClockEvent::TwoMinuteWarning => {
                        format!("{} — TWO-MINUTE WARNING!", resolution.headline)
                    }
                    ClockEvent::HalftimeReached => format!("{} — HALFTIME!", resolution.headline),
                    ClockEvent::GameEnded => format!("{} — FINAL!", resolution.headline),
                    ClockEvent::QuarterEnded(q) => format!("{} — END OF Q{q}!", resolution.headline),
                    _ => resolution.headline,
                };
                match_state.last_headline = match_state.format_headline(raw_hl);
                match_state.play_dead_timer = 2.6;
            }
            PenaltyResolutionPlan::Offsetting => {
                let resolution = apply_penalty_decision(
                    &mut match_state.rules,
                    msg.outcome,
                    &officiating.ledger.flags,
                    true,
                );
                match_state.last_headline = match_state.format_headline(resolution.headline);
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
                        match_state.team_abbr(primary_flag.against),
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
                    if recommended_accept {
                        match_state
                            .stats
                            .record_penalty(primary_flag.against, primary_flag.kind.yards() as u32);
                    } else {
                        commit_resolved_play_stats(
                            &mut match_state,
                            &stat_tracker,
                            msg.outcome,
                            &resolution,
                        );
                    }
                    let q_ev = match_state.rules.check_quarter_expiration_after_play();
                    let raw_hl = match q_ev {
                        ClockEvent::HalftimeReached => {
                            format!("{} — HALFTIME!", resolution.headline)
                        }
                        ClockEvent::GameEnded => format!("{} — FINAL!", resolution.headline),
                        ClockEvent::QuarterEnded(q) => {
                            format!("{} — END OF Q{q}!", resolution.headline)
                        }
                        _ => resolution.headline,
                    };
                    match_state.last_headline = match_state.format_headline(raw_hl);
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
    mut cpu_coord: ResMut<CpuCoordinatorState>,
    control: Res<ControlState>,
    officiating: Res<OfficiatingState>,
) {
    if *phase.get() != PlayPhase::PlayDead || officiating.pending_decision.is_some() {
        return;
    }

    match_state.play_dead_timer -= time.delta_secs();
    if match_state.play_dead_timer <= 0.0 {
        match_state.defensive_st_call = DefensiveStCall::Auto;
        cpu_coord.play_called_for_snap = false;

        let possession = match_state.rules.possession;
        let cpu_controls_offense =
            control.ai_takes_over_controlled || control.user_team != Some(possession);
        let can_open_playbook = matches!(
            match_state.rules.snap_kind,
            SnapKind::Scrimmage
                | SnapKind::TwoPointConversion
                | SnapKind::Punt
                | SnapKind::FieldGoal
        ) && control.user_team.is_some()
            && !control.ai_takes_over_controlled;

        // If CPU is on offense (e.g. 4th down!), commit its Punt / FG / Scrimmage personnel call
        // BEFORE opening the defensive playbook so the user sees "OFFENSE IN PUNT FORMATION" and
        // can call Punt Return, Punt Block, or Safe Defense!
        if can_open_playbook
            && cpu_controls_offense
            && matches!(
                match_state.rules.snap_kind,
                SnapKind::Scrimmage | SnapKind::TwoPointConversion
            )
        {
            let mut rng = rand::rng();
            let off_plays = match_state.playbooks.scrimmage_offense();
            let (snap_override, play_idx) =
                choose_cpu_offense_call(&match_state.rules, &off_plays, rng.random::<f32>());
            match_state.offensive_play_idx = play_idx;
            if let Some(new_snap) = snap_override {
                match_state.rules.snap_kind = new_snap;
            }
            cpu_coord.play_called_for_snap = true;
        }

        if can_open_playbook {
            match_state.last_headline.clear();
            next_phase.set(PlayPhase::PlayCall);
        } else {
            if match_state.rules.snap_kind == SnapKind::Scrimmage {
                match_state.last_headline = "PRESS SPACE TO SNAP".to_string();
            }
            next_phase.set(PlayPhase::PreSnap);
        }
    }
}

/// Adjusts an AI defender's movement intent once the QB has released the ball so pass rushers
/// and pursuit defenders pull up and peel cleanly around the unprotected passer instead of
/// barreling into him for Roughing the Passer.
pub fn apply_post_throw_qb_peel_off(
    defender_pos: Vec3,
    defender_vel: Vec3,
    qb_pos: Vec3,
    intent: &mut PlayerControlIntent,
) {
    let from_qb = Vec3::new(defender_pos.x - qb_pos.x, 0.0, defender_pos.z - qb_pos.z);
    let dist_qb = from_qb.length();
    if dist_qb >= 3.8 {
        return;
    }
    let away_qb = if dist_qb > 0.01 {
        from_qb / dist_qb
    } else {
        Vec3::X
    };
    let to_qb = -away_qb;
    let heading_into_qb = intent.move_dir.dot(to_qb);
    let vel_into_qb = Vec3::new(defender_vel.x, 0.0, defender_vel.z).dot(to_qb);

    if heading_into_qb > 0.10 || vel_into_qb > 1.0 || dist_qb < 1.8 {
        let tangent = Vec3::new(-away_qb.z, 0.0, away_qb.x);
        let side = if tangent.dot(intent.move_dir) >= 0.0 {
            1.0
        } else {
            -1.0
        };
        if dist_qb < 2.2 {
            // Immediate pull-up & peel away from the unprotected passer
            intent.move_dir =
                (away_qb * 0.78 + tangent * side * 0.62).normalize_or_zero() * 0.45;
        } else {
            // Smoothly arc around the QB while decelerating
            intent.move_dir =
                (tangent * side * 0.78 + away_qb * 0.45).normalize_or_zero() * 0.65;
        }
        intent.sprint = false;
        intent.low_pad_stance = false;
        intent.action_shove_or_tackle = false;
        intent.action_dive = false;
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
    let kick_bounced = matches!(*ball_state, BallState::KickInFlight { bounced: true, .. });
    let ball_is_fumble = matches!(*ball_state, BallState::LooseFumble { .. });

    // Predict approximate landing spot when ball is airborne (or live rolling spot after kick bounce)
    let predicted_ball_spot = if kick_bounced {
        Vec3::new(
            (ball_pos.x + ball_vel.x * 0.16)
                .clamp(-FIELD_HALF_WIDTH_M + 1.0, FIELD_HALF_WIDTH_M - 1.0),
            0.0,
            (ball_pos.z + ball_vel.z * 0.16)
                .clamp(-FIELD_HALF_LENGTH_M + 1.0, FIELD_HALF_LENGTH_M - 1.0),
        )
    } else if ball_in_flight || kick_in_flight {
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
        has_thrown_or_handed_off: bool,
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
            has_thrown_or_handed_off: p.has_thrown_or_handed_off,
        })
        .collect();

    let carrier_snap = carrier_entity.and_then(|ce| snaps.iter().find(|s| s.entity == ce));
    let qb_snap = snaps
        .iter()
        .find(|s| s.team == possession && s.pos == Position::Qb);
    let qb_has_thrown = ball_in_flight
        || qb_snap.is_some_and(|q| q.has_thrown_or_handed_off && carrier_entity != Some(q.entity));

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
                                    let origin = [pos.x, pos.y + 0.90, pos.z];
                                    let target = [
                                        wr.world_pos.x,
                                        wr.world_pos.y + 0.45,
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

        // --- 2. BALL IS IN FLIGHT (FORWARD PASS): Track catch point, jump to high-point/bat, or lay out! ---
        if ball_in_flight {
            let to_spot =
                Vec3::new(predicted_ball_spot.x - pos.x, 0.0, predicted_ball_spot.z - pos.z);
            let dist_to_ball = pos.distance(ball_pos);
            let horiz_to_ball = Vec2::new(ball_pos.x - pos.x, ball_pos.z - pos.z).length();
            let approaching = (ball_pos - pos).dot(ball_vel) < 0.0;
            let time_to_pass = if approaching && ball_vel.length() > 2.0 {
                (horiz_to_ball / Vec2::new(ball_vel.x, ball_vel.z).length().max(1.0)).clamp(0.0, 2.0)
            } else {
                9.9
            };
            let projected_y_at_player = if time_to_pass < 0.55 {
                ball_pos.y + ball_vel.y * time_to_pass - 0.5 * 9.81 * time_to_pass * time_to_pass
            } else {
                ball_pos.y
            };

            // Pass-rusher or defender jumping to bat/high-point a pass flying just above standing reach!
            if !p.is_engaged_blocking
                && p.action_cooldown <= 0.0
                && p.dive_kind.is_none()
                && (p.position.is_eligible_receiver() || !is_offense)
                && time_to_pass <= 0.34
                && horiz_to_ball < 5.5
                && (2.15..=3.25).contains(&projected_y_at_player)
            {
                let to_b = Vec3::new(ball_pos.x - pos.x, 0.0, ball_pos.z - pos.z).normalize_or_zero();
                intent.look_dir = to_b;
                intent.action_jump = true;
            }

            if to_spot.length() < 18.0 && (p.position.is_eligible_receiver() || !is_offense) {
                intent.move_dir = to_spot.normalize_or_zero();
                let to_b =
                    Vec3::new(ball_pos.x - pos.x, 0.0, ball_pos.z - pos.z).normalize_or_zero();
                intent.look_dir = if intent.action_jump || dist_to_ball < 6.0 {
                    to_b
                } else {
                    intent.move_dir
                };
                intent.sprint = true;
                // Lay out into a diving CatchDive if ball is descending just ahead/out of reach!
                if p.position.is_eligible_receiver()
                    && !intent.action_jump
                    && p.action_cooldown <= 0.0
                    && p.dive_kind.is_none()
                    && ball_vel.y < -1.0
                    && ball_pos.y < 2.05
                    && (1.7..=3.1).contains(&dist_to_ball)
                {
                    intent.move_dir = to_b;
                    intent.action_dive = true;
                    intent.requested_dive_kind = Some(crate::player::DiveKind::Catch);
                }
                if !is_offense {
                    if let Some(qb) = qb_snap {
                        apply_post_throw_qb_peel_off(pos, my_vel.0, qb.world_pos, &mut intent);
                    }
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
                if !is_offense && qb_has_thrown {
                    if let Some(qb) = qb_snap {
                        apply_post_throw_qb_peel_off(pos, my_vel.0, qb.world_pos, &mut intent);
                    }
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
                    let gunner_near_bounced_ball = kick_bounced
                        && snaps.iter().any(|s| {
                            s.team != p.team
                                && !s.knocked_down
                                && s.world_pos.distance(ball_pos) < 4.0
                        });
                    if gunner_near_bounced_ball {
                        // Smart NFL punt returner backs away from a bouncing punt surrounded by gunners!
                        let away = Vec3::new(pos.x - ball_pos.x, 0.0, pos.z - ball_pos.z);
                        intent.move_dir = if away.length() < 4.5 {
                            away.normalize_or_zero() * 0.65
                        } else {
                            Vec3::ZERO
                        };
                        intent.look_dir =
                            Vec3::new(ball_pos.x - pos.x, 0.0, ball_pos.z - pos.z).normalize_or_zero();
                        intent.sprint = false;
                    } else {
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
                        intent.look_dir =
                            Vec3::new(ball_pos.x - pos.x, 0.0, ball_pos.z - pos.z).normalize_or_zero();
                        intent.sprint = to_land.length() > 1.5;
                    }
                }
            }

            PlayAssignment::KickCoverage { lane_right_yd } => {
                let (lane_x, _) = offense_local_to_world(los_yd, possession, lane_right_yd, 0.0);
                // Once a punt bounces on the turf, gunners sprint directly to the rolling football to stop/down it!
                let target = if kick_bounced {
                    predicted_ball_spot
                } else if kick_in_flight {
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
                if qb_has_thrown {
                    // QB has already released the ball (forward pass, lateral, or handoff):
                    // immediately abort the QB rush so DL/edge rushers never hit him late!
                    // Pursue a live non-QB carrier if one exists, otherwise trail the thrown ball.
                    intent.low_pad_stance = false;
                    intent.action_shove_or_tackle = false;
                    let live_target = carrier_snap
                        .filter(|c| c.team != p.team && qb_snap.is_none_or(|q| c.entity != q.entity))
                        .map(|c| c.world_pos)
                        .unwrap_or(predicted_ball_spot);
                    let to_target = Vec3::new(live_target.x - pos.x, 0.0, live_target.z - pos.z);
                    let dist_target = to_target.length();
                    intent.move_dir = if dist_target > 1.2 {
                        to_target.normalize() * if ball_in_flight { 0.72 } else { 1.0 }
                    } else {
                        Vec3::ZERO
                    };
                    intent.look_dir = to_target.normalize_or_zero();
                    intent.sprint = !ball_in_flight && dist_target > 2.5;
                } else {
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

        if !is_offense && qb_has_thrown {
            if let Some(qb) = qb_snap {
                apply_post_throw_qb_peel_off(pos, my_vel.0, qb.world_pos, &mut intent);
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

/// Draws clean 3D field-projected route/run/zone/blitz play art pre-snap (toggleable with `G`).
/// When locked to a single team, only reveals YOUR team's assignments (never leaks the CPU's play!).
fn draw_presnap_play_art(
    mut gizmos: Gizmos,
    phase: Res<State<PlayPhase>>,
    match_state: Res<MatchState>,
    control: Res<ControlState>,
    huddle_break: Res<HuddleBreakState>,
    players: Query<&FootballPlayer>,
) {
    if *phase.get() != PlayPhase::PreSnap || huddle_break.active || !match_state.show_play_art {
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

    let off_positions: Vec<(usize, Vec3)> = players
        .iter()
        .filter(|p| p.team == possession)
        .map(|p| (p.slot_index, p.start_world_pos))
        .collect();

    for p in &players {
        if let Some(my_team) = control.user_team {
            if p.team != my_team {
                continue;
            }
        }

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
        } else {
            let start = Vec3::new(p.start_world_pos.x, y, p.start_world_pos.z);
            match &p.assignment {
                PlayAssignment::ZoneCoverage {
                    anchor_yards,
                    radius_yards,
                } => {
                    let (ax, az) =
                        offense_local_to_world(los_yd, possession, anchor_yards.0, anchor_yards.1);
                    let center = Vec3::new(ax, 0.06, az);
                    gizmos.line(start, center, Color::srgba(0.28, 0.72, 1.0, 0.50));
                    gizmos.circle(
                        Isometry3d::new(center, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)),
                        yards_to_meters(*radius_yards) * 0.55,
                        Color::srgba(0.25, 0.65, 1.0, 0.55),
                    );
                }
                PlayAssignment::PassRush { lane_offset_yards } => {
                    let (tx, tz) =
                        offense_local_to_world(los_yd, possession, *lane_offset_yards, -3.5);
                    let target = Vec3::new(tx, y, tz);
                    gizmos.line(start, target, Color::srgba(0.98, 0.32, 0.22, 0.80));
                    gizmos.circle(
                        Isometry3d::new(target, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)),
                        0.26,
                        Color::srgba(0.98, 0.32, 0.22, 0.80),
                    );
                }
                PlayAssignment::ManCoverage {
                    target_offense_slot,
                    ..
                } => {
                    if let Some((_, target_pos)) = off_positions
                        .iter()
                        .find(|(slot, _)| *slot == *target_offense_slot)
                    {
                        let end = Vec3::new(target_pos.x, y, target_pos.z);
                        gizmos.line(start, end, Color::srgba(0.90, 0.42, 0.96, 0.72));
                        gizmos.circle(
                            Isometry3d::new(end, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)),
                            0.36,
                            Color::srgba(0.90, 0.42, 0.96, 0.72),
                        );
                    }
                }
                PlayAssignment::RunFitSpy { anchor_yards } => {
                    let (ax, az) =
                        offense_local_to_world(los_yd, possession, anchor_yards.0, anchor_yards.1);
                    let center = Vec3::new(ax, 0.06, az);
                    gizmos.line(start, center, Color::srgba(1.0, 0.76, 0.22, 0.70));
                    gizmos.circle(
                        Isometry3d::new(center, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)),
                        0.75,
                        Color::srgba(1.0, 0.76, 0.22, 0.70),
                    );
                }
                _ => {}
            }
        }
    }
}

/// Draws a crisp pulsing on-turf target ring + guide line showing the human-controlled player
/// exactly where to walk to line up after breaking the huddle!
fn draw_huddle_spot_marker(
    mut gizmos: Gizmos,
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    huddle_break: Res<HuddleBreakState>,
    control: Res<ControlState>,
    targets: Query<(&Transform, &HuddleBreakTarget)>,
) {
    if *phase.get() != PlayPhase::PreSnap
        || !huddle_break.active
        || control.ai_takes_over_controlled
    {
        return;
    }
    let Some(ctrl_e) = control.controlled else {
        return;
    };
    let Ok((tf, bt)) = targets.get(ctrl_e) else {
        return;
    };

    let y = 0.09;
    let center = Vec3::new(bt.dest.x, y, bt.dest.z);
    let feet = Vec3::new(tf.translation.x, y, tf.translation.z);
    let pulse = 0.5 + 0.5 * (time.elapsed_secs() * 5.2).sin();

    let ring_col = if bt.arrived {
        Color::srgba(0.22, 0.96, 0.45, 0.92)
    } else {
        Color::srgba(0.18, 0.88, 1.0, 0.72 + 0.24 * pulse)
    };
    let inner_col = if bt.arrived {
        Color::srgba(0.30, 1.0, 0.55, 0.85)
    } else {
        Color::srgba(1.0, 0.86, 0.22, 0.85)
    };

    let flat_rot = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    // Outer arrival ring (matches the 0.85m arrival radius!)
    gizmos.circle(Isometry3d::new(center, flat_rot), 0.85, ring_col);
    // Inner pulsing bullseye
    gizmos.circle(
        Isometry3d::new(center, flat_rot),
        0.30 + 0.16 * pulse,
        inner_col,
    );

    // Forward-facing chevron showing which way to line up
    let fwd = Vec3::new(-bt.final_yaw.sin(), 0.0, -bt.final_yaw.cos());
    let right = Vec3::new(bt.final_yaw.cos(), 0.0, -bt.final_yaw.sin());
    let tip = center + fwd * 1.15;
    gizmos.line(tip, center + fwd * 0.75 + right * 0.34, inner_col);
    gizmos.line(tip, center + fwd * 0.75 - right * 0.34, inner_col);

    // Subtle turf guide line from the player's feet to their spot while walking up
    if !bt.arrived && feet.distance(center) > 0.95 {
        let dir = (center - feet).normalize_or_zero();
        let line_start = feet + dir * 0.45;
        let line_end = center - dir * 0.88;
        gizmos.line(line_start, line_end, Color::srgba(0.25, 0.88, 1.0, 0.45));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_coordinator_makes_smart_fourth_down_and_two_point_calls() {
        let lib = PlaybookLibrary::load_or_embedded();
        let off_plays = lib.scrimmage_offense();
        let def_plays = lib.scrimmage_defense();

        // 4th & 8 from own 30 -> Punt
        let mut rules = GameRulesState::scrimmage_at(TeamSide::Away, 30.0);
        rules.down = 4;
        rules.first_down_line_yd = 38.0;
        let (snap, _) = choose_cpu_offense_call(&rules, &off_plays, 0.5);
        assert_eq!(snap, Some(SnapKind::Punt));

        // 4th & 6 from opponent 28 (los = 72) -> Field Goal
        let mut rules_fg = GameRulesState::scrimmage_at(TeamSide::Away, 72.0);
        rules_fg.down = 4;
        rules_fg.first_down_line_yd = 78.0;
        let (snap_fg, _) = choose_cpu_offense_call(&rules_fg, &off_plays, 0.5);
        assert_eq!(snap_fg, Some(SnapKind::FieldGoal));

        // 4th & 10 trailing late in Q4 -> Go For It!
        let mut rules_desp = GameRulesState::scrimmage_at(TeamSide::Away, 35.0);
        rules_desp.down = 4;
        rules_desp.first_down_line_yd = 45.0;
        rules_desp.clock.quarter = 4;
        rules_desp.clock.quarter_secs = 45.0;
        rules_desp.home_score = 14;
        rules_desp.away_score = 7;
        let (snap_desp, _) = choose_cpu_offense_call(&rules_desp, &off_plays, 0.5);
        assert_eq!(snap_desp, None);

        // Trailing by 2 in Q4 -> Go for 2; tied in Q1 -> Kick PAT
        let mut try_rules = GameRulesState::scrimmage_at(TeamSide::Away, 98.0);
        try_rules.clock.quarter = 4;
        try_rules.home_score = 14;
        try_rules.away_score = 12;
        assert!(choose_cpu_should_go_for_two(&try_rules));
        try_rules.clock.quarter = 1;
        assert!(!choose_cpu_should_go_for_two(&try_rules));

        // Defense selects heavy run stack on goal-line short yardage with low roll
        let mut gl = GameRulesState::scrimmage_at(TeamSide::Home, 97.0);
        gl.first_down_line_yd = 99.0;
        let def_idx = choose_cpu_defense_call(&gl, &def_plays, 0.2);
        assert_eq!(def_plays[def_idx].id, "goal_line_stack");
    }

    #[test]
    fn post_throw_qb_peel_off_aborts_rush_and_steers_away_from_passer() {
        let qb_pos = Vec3::new(0.0, 0.94, 0.0);
        let de_pos = Vec3::new(0.0, 0.94, 2.0);
        let de_vel = Vec3::new(0.0, 0.0, -6.5); // Sprinting straight at the QB

        let mut intent = PlayerControlIntent {
            move_dir: Vec3::NEG_Z,
            sprint: true,
            low_pad_stance: true,
            action_shove_or_tackle: true,
            action_dive: true,
            ..default()
        };

        apply_post_throw_qb_peel_off(de_pos, de_vel, qb_pos, &mut intent);

        assert!(
            !intent.sprint && !intent.action_shove_or_tackle && !intent.action_dive && !intent.low_pad_stance,
            "Defender peeling off post-throw QB must cancel sprint, shove, dive, and low-pad stance"
        );
        let to_qb = Vec3::new(qb_pos.x - de_pos.x, 0.0, qb_pos.z - de_pos.z).normalize();
        assert!(
            intent.move_dir.dot(to_qb) < 0.0,
            "Defender inside 2.2m of QB after throw must peel away from the passer, got {:?}",
            intent.move_dir
        );
    }

    #[test]
    fn huddle_layout_places_qb_facing_teammates_with_clean_spacing() {
        let lib = PlaybookLibrary::load_or_embedded();
        let off_play = lib.scrimmage_offense()[0];
        let def_play = lib.scrimmage_defense()[0];

        for poss in [TeamSide::Home, TeamSide::Away] {
            for los_yd in [1.0_f32, 25.0, 50.0, 98.0] {
                let off_poses = compute_huddle_layout(&off_play.formation.slots, los_yd, poss, true);
                assert_eq!(off_poses.len(), 11);

                let qb_idx = off_play
                    .formation
                    .slots
                    .iter()
                    .position(|s| s.position == Position::Qb)
                    .unwrap();
                let (qb_pos, qb_yaw) = off_poses[qb_idx];
                let qb_fwd = Vec3::new(-qb_yaw.sin(), 0.0, -qb_yaw.cos());
                assert!(
                    qb_fwd.z * drive_direction(poss) > 0.95,
                    "QB in huddle must face downfield toward the LOS"
                );

                // Every teammate must stand in front of the QB and face toward the QB!
                for (i, &(pos, yaw)) in off_poses.iter().enumerate() {
                    assert!(
                        !is_out_of_bounds(pos.x, pos.z),
                        "Huddle player must remain inside field bounds"
                    );
                    if i == qb_idx {
                        continue;
                    }
                    let from_qb = Vec3::new(pos.x - qb_pos.x, 0.0, pos.z - qb_pos.z);
                    assert!(
                        from_qb.normalize().dot(qb_fwd) > 0.45,
                        "Teammate {i} must be visible in front of the QB in the huddle"
                    );
                    let mate_fwd = Vec3::new(-yaw.sin(), 0.0, -yaw.cos());
                    let to_qb = (-from_qb).normalize();
                    assert!(
                        mate_fwd.dot(to_qb) > 0.95,
                        "Teammate {i} must face toward the QB in the huddle"
                    );
                }

                // Pairwise spacing check (no overlapping capsules!)
                for i in 0..off_poses.len() {
                    for j in (i + 1)..off_poses.len() {
                        let d = off_poses[i].0.distance(off_poses[j].0);
                        assert!(
                            d >= 0.88,
                            "Huddle players {i} and {j} must not overlap (dist = {d:.2}m)"
                        );
                    }
                }

                // Defense huddle also lays out cleanly inside bounds
                let def_poses =
                    compute_huddle_layout(&def_play.formation.slots, los_yd, poss, false);
                assert_eq!(def_poses.len(), 11);
                for &(pos, _) in &def_poses {
                    assert!(!is_out_of_bounds(pos.x, pos.z));
                }
            }
        }
    }
}
