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
    horizontal_dir_to_yaw, ControlState, DlRushStyle, FootballPlayer, HuddleBreakTarget, PlayPhase,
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
            .init_resource::<PreSnapChessState>()
            .init_resource::<LivePlayStatTracker>()
            .add_message::<SnapBallMessage>()
            .add_message::<ResetFormationMessage>()
            .add_message::<BreakHuddleMessage>()
            .add_message::<SkipHuddleBreakMessage>()
            .add_message::<FlipPlayMessage>()
            .add_message::<QuickAudibleMessage>()
            .add_message::<ApplyHotRouteMessage>()
            .add_message::<TriggerMotionMessage>()
            .add_message::<ApplyDefenseAdjustMessage>()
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
                        handle_presnap_chess_messages,
                        tick_presnap_motion,
                        tick_huddle_break_completion,
                        tick_cpu_presnap_coordinator,
                        handle_snap_ball_message,
                    )
                        .chain(),
                    tick_clock_plays_live,
                    track_live_carrier_for_stats,
                    handle_play_dead_messages,
                    tick_play_dead_timer,
                    draw_presnap_play_art
                        .run_if(in_state(crate::replay::GamePauseState::Running)),
                    draw_huddle_spot_marker
                        .run_if(in_state(crate::replay::GamePauseState::Running)),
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

#[derive(Message, Debug, Clone, Copy)]
pub struct FlipPlayMessage;

#[derive(Message, Debug, Clone, Copy)]
pub struct QuickAudibleMessage {
    pub is_offense: bool,
    pub play_idx: usize,
}

#[derive(Message, Debug, Clone, Copy)]
pub struct ApplyHotRouteMessage {
    pub slot_index: usize,
    pub route: HotRouteKind,
}

#[derive(Message, Debug, Clone, Copy)]
pub struct TriggerMotionMessage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefenseAdjustKind {
    Press,
    OffCoverage,
    ShowBlitz,
    PassCommit,
    ShiftDlLeft,
    ShiftDlRight,
}

impl DefenseAdjustKind {
    pub fn label(self) -> &'static str {
        match self {
            DefenseAdjustKind::Press => "PRESS COVERAGE",
            DefenseAdjustKind::OffCoverage => "OFF CUSHION",
            DefenseAdjustKind::ShowBlitz => "SHOW BLITZ",
            DefenseAdjustKind::PassCommit => "PASS COMMIT",
            DefenseAdjustKind::ShiftDlLeft => "SHIFT DL LEFT",
            DefenseAdjustKind::ShiftDlRight => "SHIFT DL RIGHT",
        }
    }
}

#[derive(Message, Debug, Clone, Copy)]
pub struct ApplyDefenseAdjustMessage {
    pub kind: DefenseAdjustKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PreSnapMenuMode {
    #[default]
    None,
    Audibles,
    HotRouteSelectReceiver,
    HotRouteSelectRoute(usize),
    DefenseAdjust,
}

/// Live pre-snap chess state (audibles, hot routes, motion, defensive shells).
#[derive(Resource, Default, Debug, Clone)]
pub struct PreSnapChessState {
    pub menu_mode: PreSnapMenuMode,
    pub motion_entity: Option<Entity>,
    pub motion_slot_idx: Option<usize>,
    pub motion_target_x: f32,
    pub motion_mirror_defender: Option<Entity>,
    pub motion_defender_target_x: f32,
    pub motion_cycle_idx: usize,
    pub last_adjustment_label: String,
}

impl PreSnapChessState {
    pub fn reset_for_play(&mut self) {
        self.menu_mode = PreSnapMenuMode::None;
        self.motion_entity = None;
        self.motion_slot_idx = None;
        self.motion_mirror_defender = None;
        self.last_adjustment_label.clear();
    }
}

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
    /// Seconds elapsed since the live ball carrier crossed the line of scrimmage (or turnover return began).
    pub carrier_past_los_time: f32,
}

impl PlayClock {
    pub fn reset(&mut self) {
        self.live_elapsed = 0.0;
        self.carrier_past_los_time = 0.0;
    }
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
    pub assist_tacklers: Vec<StatPlayerRef>,
    pub forced_fumble_by: Option<StatPlayerRef>,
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

    if let Some(ref ff) = tracker.forced_fumble_by {
        match_state
            .stats
            .record_forced_fumble(ff.team, ff.as_tuple());
    }

    if snap_kind != SnapKind::Scrimmage {
        // Still credit defensive/special-teams tackles on kickoffs & punts
        if let Some(ref tackler) = tracker.tackler {
            let is_solo = tracker.assist_tacklers.is_empty();
            match_state
                .stats
                .record_tackle_detailed(tackler.team, tackler.as_tuple(), is_solo, false);
            for ast in &tracker.assist_tacklers {
                match_state
                    .stats
                    .record_tackle_detailed(ast.team, ast.as_tuple(), false, false);
            }
        }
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
            | PlayOutcome::SackedAt { .. }
            | PlayOutcome::OutOfBoundsAt { .. }
            | PlayOutcome::Touchdown
            | PlayOutcome::Safety
    ) {
        if let Some(ref carrier) = tracker.last_off_carrier {
            let is_sack = matches!(outcome, PlayOutcome::SackedAt { .. })
                || (carrier.position == Position::Qb && yds < 0);
            match_state
                .stats
                .record_rush_play(off_team, carrier.as_tuple(), yds, is_off_td);
            if let Some(ref tackler) = tracker.tackler {
                let is_solo = tracker.assist_tacklers.is_empty();
                match_state.stats.record_tackle_detailed(
                    tackler.team,
                    tackler.as_tuple(),
                    is_solo,
                    is_sack,
                );
                for ast in &tracker.assist_tacklers {
                    match_state.stats.record_tackle_detailed(
                        ast.team,
                        ast.as_tuple(),
                        false,
                        false,
                    );
                }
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
        let is_solo = tracker.assist_tacklers.is_empty();
        match_state
            .stats
            .record_tackle_detailed(tackler.team, tackler.as_tuple(), is_solo, false);
        for ast in &tracker.assist_tacklers {
            match_state
                .stats
                .record_tackle_detailed(ast.team, ast.as_tuple(), false, false);
        }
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

    // Late-game Victory Kneel (leading inside 1:15 in Q4 with opponent out of timeouts)
    if rules.snap_kind == SnapKind::Scrimmage && rules.clock.quarter == 4 {
        let cpu_score = match rules.possession {
            TeamSide::Home => rules.home_score,
            TeamSide::Away => rules.away_score,
        };
        let opp_score = match rules.possession {
            TeamSide::Home => rules.away_score,
            TeamSide::Away => rules.home_score,
        };
        let opp_tos = rules.timeouts_for(rules.possession.opponent());
        if cpu_score > opp_score && rules.clock.quarter_secs <= 75.0 && opp_tos == 0 && rules.down <= 3 {
            return (None, idx_by_id("qb_kneel"));
        }
        // Trailing with running clock and <24s left -> Clock Spike on 1st/2nd down!
        if cpu_score < opp_score
            && rules.clock.clock_running
            && rules.clock.quarter_secs <= 24.0
            && rules.down <= 2
            && rules.line_of_scrimmage_yd >= 45.0
        {
            return (None, idx_by_id("clock_spike"));
        }
    }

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
        let pick = if r < 0.22 {
            "goal_line_fb_dive"
        } else if r < 0.38 {
            "power_dive"
        } else if r < 0.54 {
            "red_zone_fade"
        } else if r < 0.68 {
            "inside_zone"
        } else if r < 0.82 {
            "quick_slants"
        } else {
            "rpo_slant"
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
        let pick = if r < 0.14 {
            "quick_slants"
        } else if r < 0.26 {
            "mesh_cross"
        } else if r < 0.38 {
            "hb_screen"
        } else if r < 0.50 {
            "te_seam_stick"
        } else if r < 0.62 {
            "curl_flats"
        } else if r < 0.74 {
            "corner_flood"
        } else if r < 0.86 {
            "pa_deep_cross"
        } else {
            "four_verticals"
        };
        return (None, idx_by_id(pick));
    }

    // Standard down: balanced mix across the expanded 20+ scrimmage playbook
    let pick = if r < 0.09 {
        "inside_zone"
    } else if r < 0.17 {
        "sweep_right"
    } else if r < 0.24 {
        "counter_left"
    } else if r < 0.31 {
        "hb_draw"
    } else if r < 0.37 {
        "jet_sweep"
    } else if r < 0.43 {
        "power_dive"
    } else if r < 0.50 {
        "rpo_slant"
    } else if r < 0.57 {
        "quick_slants"
    } else if r < 0.63 {
        "wr_screen"
    } else if r < 0.69 {
        "hb_screen"
    } else if r < 0.75 {
        "mesh_cross"
    } else if r < 0.80 {
        "pa_boot_right"
    } else if r < 0.85 {
        "te_seam_stick"
    } else if r < 0.90 {
        "curl_flats"
    } else if r < 0.95 {
        "corner_flood"
    } else {
        "pa_deep_cross"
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

    // End-of-half / end-of-game Hail Mary defense!
    if (rules.clock.quarter == 2 || rules.clock.quarter >= 4)
        && rules.clock.quarter_secs < 16.0
        && rules.line_of_scrimmage_yd < 72.0
    {
        return idx_by_id("prevent_hail_mary");
    }

    if rules.down >= 3 && rules.yards_to_go() >= 11.0 {
        let pick = if r < 0.28 {
            "cover_4_prevent"
        } else if r < 0.50 {
            "dime_cover_2_man"
        } else if r < 0.70 {
            "nickel_cover_3"
        } else if r < 0.86 {
            "tampa_2"
        } else {
            "zone_blitz"
        };
        return idx_by_id(pick);
    }

    if rules.down >= 3 && rules.yards_to_go() >= 7.0 {
        let pick = if r < 0.20 {
            "nickel_cover_3"
        } else if r < 0.38 {
            "cover_6_split"
        } else if r < 0.54 {
            "dime_cover_2_man"
        } else if r < 0.68 {
            "tampa_2"
        } else if r < 0.80 {
            "edge_corner_blitz"
        } else if r < 0.90 {
            "zone_blitz"
        } else {
            "double_agap_blitz"
        };
        return idx_by_id(pick);
    }

    let pick = if r < 0.14 {
        "cover_2_zone"
    } else if r < 0.27 {
        "cover_3_sky"
    } else if r < 0.39 {
        "nickel_cover_3"
    } else if r < 0.50 {
        "cover_6_split"
    } else if r < 0.60 {
        "tampa_2"
    } else if r < 0.70 {
        "cover_1_man"
    } else if r < 0.78 {
        "qb_spy_contain"
    } else if r < 0.85 {
        "zone_blitz"
    } else if r < 0.91 {
        "edge_corner_blitz"
    } else if r < 0.96 {
        "double_agap_blitz"
    } else {
        "cover_0_blitz"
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
    play_clock.reset();
    huddle_break.active = false;
    huddle_break.pending_break_from_huddle = false;
    huddle_break.elapsed = 0.0;

    let possession = match_state.rules.possession;
    let defense_team = possession.opponent();
    let user_on_offense = control.user_team.is_none_or(|t| t == possession);
    let los_yd = match_state.rules.line_of_scrimmage_yd;

    let off_form = match_state.active_offensive_play_resolved().formation;
    let def_form = match_state.active_defensive_play_resolved().formation;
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
    mut match_state: ResMut<MatchState>,
    mut chess: ResMut<PreSnapChessState>,
    mut cpu_coord: ResMut<CpuCoordinatorState>,
    mut huddle_break: ResMut<HuddleBreakState>,
    mut reset_writer: MessageWriter<ResetFormationMessage>,
    mut break_writer: MessageWriter<BreakHuddleMessage>,
    existing_players: Query<Entity, With<FootballPlayer>>,
) {
    chess.reset_for_play();
    match_state.play_flipped = false;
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
    play_clock.reset();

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

    let off_form = match_state.active_offensive_play_resolved().formation;
    let def_form = match_state.active_defensive_play_resolved().formation;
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
        let slot_yaw = if matches!(slot.assignment, PlayAssignment::Holder)
            || matches!(slot.assignment, PlayAssignment::Kicker { is_punt: false })
        {
            crate::kicking::kick_ball_spot_xz(match_state.rules.snap_kind, los_yd, possession)
                .map(|spot| {
                    let to_ball = Vec3::new(spot.x - dest_xz.x, 0.0, spot.z - dest_xz.z);
                    if to_ball.length_squared() > 0.01 {
                        horizontal_dir_to_yaw(to_ball.normalize())
                    } else {
                        off_yaw
                    }
                })
                .unwrap_or(off_yaw)
        } else {
            off_yaw
        };
        let jog_speed = (dist / 1.85).clamp(4.6, 8.2);
        target_by_entity.insert(entity, (dest_xz, slot_yaw));
        commands.entity(entity).insert((
            HuddleBreakTarget {
                dest: dest_xz,
                final_yaw: slot_yaw,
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

/// Applies smooth in-place Pre-Snap Chess adjustments (Flip Play, Quick Audibles, Hot Routes,
/// Pre-Snap Motion with Man-Coverage Mirroring, and Defensive Coverage/Front Shifts).
fn handle_presnap_chess_messages(
    mut commands: Commands,
    phase: Res<State<PlayPhase>>,
    mut match_state: ResMut<MatchState>,
    mut chess: ResMut<PreSnapChessState>,
    mut huddle_break: ResMut<HuddleBreakState>,
    mut flip_reader: MessageReader<FlipPlayMessage>,
    mut audible_reader: MessageReader<QuickAudibleMessage>,
    mut hot_reader: MessageReader<ApplyHotRouteMessage>,
    mut motion_reader: MessageReader<TriggerMotionMessage>,
    mut def_reader: MessageReader<ApplyDefenseAdjustMessage>,
    mut players: Query<(Entity, &mut FootballPlayer, &mut Transform)>,
) {
    if *phase.get() != PlayPhase::PreSnap {
        flip_reader.clear();
        audible_reader.clear();
        hot_reader.clear();
        motion_reader.clear();
        def_reader.clear();
        return;
    }

    let possession = match_state.rules.possession;
    let defense_team = possession.opponent();
    let los_yd = match_state.rules.line_of_scrimmage_yd;
    let drive_z = drive_direction(possession);
    let off_yaw = horizontal_dir_to_yaw(Vec3::new(0.0, 0.0, drive_z));
    let def_yaw = horizontal_dir_to_yaw(Vec3::new(0.0, 0.0, -drive_z));
    let no_player_collide = CollisionLayers::new(GameLayer::Player, [GameLayer::World]);

    // 1. Flip Play (smooth in-place mirror!)
    if flip_reader.read().count() > 0 && !match_state.rules.snap_kind.is_kick_play() {
        match_state.play_flipped = !match_state.play_flipped;
        let off_form = match_state.active_offensive_play_resolved().formation;
        let def_form = match_state.active_defensive_play_resolved().formation;

        for (e, mut fp, tf) in &mut players {
            let slot_opt = if fp.team == possession {
                off_form.slots.get(fp.slot_index)
            } else {
                def_form.slots.get(fp.slot_index)
            };
            if let Some(slot) = slot_opt {
                fp.assignment = slot.assignment.clone();
                fp.route_waypoint_idx = 0;
                let (wx, raw_wz) = offense_local_to_world(
                    los_yd,
                    possession,
                    slot.offset_yards.0,
                    slot.offset_yards.1,
                );
                let wz = raw_wz.clamp(-FIELD_HALF_LENGTH_M + 2.0, FIELD_HALF_LENGTH_M - 2.0);
                let dest = Vec3::new(wx, tf.translation.y, wz);
                fp.start_world_pos = dest;
                commands.entity(e).insert((
                    no_player_collide,
                    HuddleBreakTarget {
                        dest,
                        final_yaw: if fp.team == possession { off_yaw } else { def_yaw },
                        start_delay: 0.0,
                        elapsed: 0.0,
                        jog_speed: 7.4,
                        arrived: false,
                        user_controlled: false,
                    },
                ));
            }
        }
        huddle_break.active = true;
        huddle_break.elapsed = 0.0;
        chess.motion_entity = None;
        chess.motion_mirror_defender = None;
        let tag = if match_state.play_flipped { "FLIPPED" } else { "BASE" };
        chess.last_adjustment_label = format!("PLAY {tag}");
        match_state.last_headline = format!(
            "PLAY FLIPPED ({tag}): {}",
            match_state.active_offensive_play().name.to_uppercase()
        );
    }

    // 2. Smooth In-Place Quick Audibles
    for aud in audible_reader.read() {
        if aud.is_offense {
            match_state.offensive_play_idx = aud.play_idx;
            if matches!(match_state.rules.snap_kind, SnapKind::Punt | SnapKind::FieldGoal) {
                match_state.rules.snap_kind = SnapKind::Scrimmage;
            }
            let play = match_state.active_offensive_play_resolved();
            for (e, mut fp, tf) in &mut players {
                if fp.team == possession {
                    if let Some(slot) = play.formation.slots.get(fp.slot_index) {
                        fp.assignment = slot.assignment.clone();
                        fp.route_waypoint_idx = 0;
                        let (wx, wz) = offense_local_to_world(
                            los_yd,
                            possession,
                            slot.offset_yards.0,
                            slot.offset_yards.1,
                        );
                        let dest = Vec3::new(wx, tf.translation.y, wz);
                        fp.start_world_pos = dest;
                        commands.entity(e).insert((
                            no_player_collide,
                            HuddleBreakTarget {
                                dest,
                                final_yaw: off_yaw,
                                start_delay: 0.0,
                                elapsed: 0.0,
                                jog_speed: 7.2,
                                arrived: false,
                                user_controlled: false,
                            },
                        ));
                    }
                }
            }
            huddle_break.active = true;
            huddle_break.elapsed = 0.0;
            chess.menu_mode = PreSnapMenuMode::None;
            chess.last_adjustment_label = format!("AUDIBLE: {}", play.name.to_uppercase());
            match_state.last_headline = format!("AUDIBLE CALLED: {}", play.name.to_uppercase());
        } else {
            match_state.defensive_play_idx = aud.play_idx;
            match_state.defensive_st_call = DefensiveStCall::BaseDefense;
            let play = match_state.active_defensive_play_resolved();
            for (e, mut fp, tf) in &mut players {
                if fp.team == defense_team {
                    if let Some(slot) = play.formation.slots.get(fp.slot_index) {
                        fp.assignment = slot.assignment.clone();
                        fp.route_waypoint_idx = 0;
                        let (wx, raw_wz) = offense_local_to_world(
                            los_yd,
                            possession,
                            slot.offset_yards.0,
                            slot.offset_yards.1,
                        );
                        let wz = raw_wz.clamp(-FIELD_HALF_LENGTH_M + 2.0, FIELD_HALF_LENGTH_M - 2.0);
                        let dest = Vec3::new(wx, tf.translation.y, wz);
                        fp.start_world_pos = dest;
                        commands.entity(e).insert((
                            no_player_collide,
                            HuddleBreakTarget {
                                dest,
                                final_yaw: def_yaw,
                                start_delay: 0.0,
                                elapsed: 0.0,
                                jog_speed: 7.2,
                                arrived: false,
                                user_controlled: false,
                            },
                        ));
                    }
                }
            }
            huddle_break.active = true;
            huddle_break.elapsed = 0.0;
            chess.menu_mode = PreSnapMenuMode::None;
            chess.last_adjustment_label = format!("DEF AUDIBLE: {}", play.name.to_uppercase());
            match_state.last_headline = format!("DEFENSE AUDIBLE: {}", play.name.to_uppercase());
        }
    }

    // 3. Hot Routes (mutates receiver assignment in-place -> 3D play art & AI update immediately!)
    for hr in hot_reader.read() {
        let right_sign = offense_right_x(possession);
        for (_, mut fp, tf) in &mut players {
            if fp.team == possession && fp.slot_index == hr.slot_index && fp.position.is_eligible_receiver() {
                let slot_right_yd = (tf.translation.x / 0.9144_f32) * right_sign;
                fp.assignment = hr.route.to_assignment(slot_right_yd);
                fp.route_waypoint_idx = 0;
                chess.menu_mode = PreSnapMenuMode::None;
                chess.last_adjustment_label =
                    format!("HOT ROUTE: #{} {}", fp.jersey, hr.route.label());
                match_state.last_headline = format!(
                    "HOT ROUTE: {} #{} -> {}",
                    fp.position.short_name(),
                    fp.jersey,
                    hr.route.label()
                );
                break;
            }
        }
    }

    // 4. Pre-Snap Motion (WR/TE/RB glides laterally; Man defenders mirror across!)
    if motion_reader.read().count() > 0 && !match_state.rules.snap_kind.is_kick_play() {
        let motion_candidates = [10usize, 8, 9, 7, 6];
        let mut picked: Option<(Entity, usize, f32, String)> = None;
        for offset in 0..motion_candidates.len() {
            let slot_idx = motion_candidates[(chess.motion_cycle_idx + offset) % motion_candidates.len()];
            if let Some((e, fp, tf)) = players.iter().find(|(_, p, _)| {
                p.team == possession && p.slot_index == slot_idx && p.position.is_eligible_receiver()
            }) {
                let target_x = if tf.translation.x.abs() > 3.5 {
                    (-tf.translation.x * 0.72).clamp(-FIELD_HALF_WIDTH_M + 3.0, FIELD_HALF_WIDTH_M - 3.0)
                } else {
                    let sign: f32 = if chess.motion_cycle_idx % 2 == 0 { 1.0 } else { -1.0 };
                    (sign * 9.5_f32).clamp(-FIELD_HALF_WIDTH_M + 3.0, FIELD_HALF_WIDTH_M - 3.0)
                };
                picked = Some((e, slot_idx, target_x, format!("{} #{}", fp.position.short_name(), fp.jersey)));
                chess.motion_cycle_idx = (chess.motion_cycle_idx + offset + 1) % motion_candidates.len();
                break;
            }
        }
        if let Some((mot_e, slot_idx, target_x, label)) = picked {
            chess.motion_entity = Some(mot_e);
            chess.motion_slot_idx = Some(slot_idx);
            chess.motion_target_x = target_x;

            // Check if a ManCoverage defender is assigned to this receiver -> authentic Man vs. Zone tell!
            let mirror_def = players.iter().find_map(|(de, dp, _)| {
                if dp.team == defense_team {
                    if let PlayAssignment::ManCoverage { target_offense_slot, .. } = dp.assignment {
                        if target_offense_slot == slot_idx {
                            return Some(de);
                        }
                    }
                }
                None
            });
            chess.motion_mirror_defender = mirror_def;
            chess.motion_defender_target_x = target_x;
            chess.last_adjustment_label = format!("MOTION: {label}");
            match_state.last_headline = format!("PRE-SNAP MOTION: {label}");
        }
    }

    // 5. Defensive Coverage Shells & DL Front Shifts
    for adj in def_reader.read() {
        let right_x = offense_right_x(possession);
        match adj.kind {
            DefenseAdjustKind::Press => {
                for (_, mut fp, mut tf) in &mut players {
                    if fp.team == defense_team && matches!(fp.position, Position::Cb) {
                        if let PlayAssignment::ManCoverage { ref mut cushion_yards, .. } = fp.assignment {
                            *cushion_yards = 1.6;
                        }
                        let cur_yd = z_to_offense_yard(tf.translation.z, possession);
                        let pressed_yd = (cur_yd - 2.2).max(los_yd + 1.15);
                        tf.translation.z = offense_yard_to_z(pressed_yd, possession);
                        fp.start_world_pos = tf.translation;
                    }
                }
            }
            DefenseAdjustKind::OffCoverage => {
                for (_, mut fp, mut tf) in &mut players {
                    if fp.team == defense_team && matches!(fp.position, Position::Cb) {
                        if let PlayAssignment::ManCoverage { ref mut cushion_yards, .. } = fp.assignment {
                            *cushion_yards = 6.5;
                        }
                        let cur_yd = z_to_offense_yard(tf.translation.z, possession);
                        let off_yd = (cur_yd + 2.5).min(los_yd + 9.0);
                        tf.translation.z = offense_yard_to_z(off_yd, possession);
                        fp.start_world_pos = tf.translation;
                    }
                }
            }
            DefenseAdjustKind::ShowBlitz => {
                for (_, mut fp, mut tf) in &mut players {
                    if fp.team == defense_team
                        && matches!(fp.position, Position::Ss | Position::Ilb | Position::Olb)
                    {
                        let cur_yd = z_to_offense_yard(tf.translation.z, possession);
                        let tight_yd = (cur_yd - 2.8).max(los_yd + 1.4);
                        tf.translation.z = offense_yard_to_z(tight_yd, possession);
                        fp.start_world_pos = tf.translation;
                    }
                }
            }
            DefenseAdjustKind::PassCommit => {
                for (_, mut fp, mut tf) in &mut players {
                    if fp.team == defense_team && matches!(fp.position, Position::Fs | Position::Ss) {
                        let cur_yd = z_to_offense_yard(tf.translation.z, possession);
                        let deep_yd = (cur_yd + 3.0).min(los_yd + 18.0);
                        tf.translation.z = offense_yard_to_z(deep_yd, possession);
                        fp.start_world_pos = tf.translation;
                    }
                }
            }
            DefenseAdjustKind::ShiftDlLeft | DefenseAdjustKind::ShiftDlRight => {
                let shift_m = if adj.kind == DefenseAdjustKind::ShiftDlLeft {
                    -1.25 * right_x
                } else {
                    1.25 * right_x
                };
                for (_, mut fp, mut tf) in &mut players {
                    if fp.team == defense_team && fp.position.is_defensive_line() {
                        tf.translation.x = (tf.translation.x + shift_m)
                            .clamp(-FIELD_HALF_WIDTH_M + 3.0, FIELD_HALF_WIDTH_M - 3.0);
                        fp.start_world_pos = tf.translation;
                    }
                }
            }
        }
        chess.menu_mode = PreSnapMenuMode::None;
        chess.last_adjustment_label = adj.kind.label().to_string();
        match_state.last_headline = format!("DEFENSE ADJUST: {}", adj.kind.label());
    }
}

/// Smoothly glides the pre-snap motion receiver (and any mirroring Man-Coverage defender) across formation.
fn tick_presnap_motion(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    mut chess: ResMut<PreSnapChessState>,
    mut players: Query<(&mut FootballPlayer, &mut Transform, &mut LinearVelocity)>,
) {
    if *phase.get() != PlayPhase::PreSnap {
        return;
    }
    let dt = time.delta_secs();
    if let Some(mot_e) = chess.motion_entity {
        let mut arrived = false;
        if let Ok((mut fp, mut tf, mut vel)) = players.get_mut(mot_e) {
            let dx = chess.motion_target_x - tf.translation.x;
            let step = 5.4 * dt;
            if dx.abs() <= step.max(0.12) {
                tf.translation.x = chess.motion_target_x;
                vel.0 = Vec3::ZERO;
                arrived = true;
            } else {
                let dir_x = dx.signum();
                tf.translation.x += dir_x * step;
                vel.0 = Vec3::new(dir_x * 5.4, 0.0, 0.0);
                fp.facing_yaw = horizontal_dir_to_yaw(Vec3::new(dir_x, 0.0, 0.0));
                tf.rotation = Quat::from_rotation_y(fp.facing_yaw);
            }
            fp.start_world_pos = tf.translation;
        } else {
            arrived = true;
        }

        if let Some(def_e) = chess.motion_mirror_defender {
            if let Ok((mut dfp, mut dtf, mut dvel)) = players.get_mut(def_e) {
                let dx = chess.motion_defender_target_x - dtf.translation.x;
                let step = 5.1 * dt;
                if dx.abs() <= step.max(0.15) {
                    dtf.translation.x = chess.motion_defender_target_x;
                    dvel.0 = Vec3::ZERO;
                } else {
                    dtf.translation.x += dx.signum() * step;
                    dvel.0 = Vec3::new(dx.signum() * 5.1, 0.0, 0.0);
                }
                dfp.start_world_pos = dtf.translation;
            }
        }

        if arrived {
            chess.motion_entity = None;
            chess.motion_mirror_defender = None;
        }
    }
}

/// Automatically resolves dedicated clock plays (`clock_spike` & `qb_kneel`) immediately after the snap reaches the QB.
fn tick_clock_plays_live(
    phase: Res<State<PlayPhase>>,
    match_state: Res<MatchState>,
    play_clock: Res<PlayClock>,
    ball_state: Res<BallState>,
    mut play_dead_writer: MessageWriter<PlayDeadMessage>,
) {
    if *phase.get() != PlayPhase::LivePlay {
        return;
    }
    if !matches!(*ball_state, BallState::Held(_)) {
        return;
    }
    let play_id = match_state.active_offensive_play().id.as_str();
    if play_id == "clock_spike" && play_clock.live_elapsed >= 0.30 {
        play_dead_writer.write(PlayDeadMessage {
            outcome: PlayOutcome::QbSpike,
        });
    } else if play_id == "qb_kneel" && play_clock.live_elapsed >= 0.48 {
        play_dead_writer.write(PlayDeadMessage {
            outcome: PlayOutcome::VictoryKneel {
                offense_yard: (match_state.rules.line_of_scrimmage_yd - 1.0).max(1.0),
            },
        });
    }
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
    if matches!(
        cur_phase,
        PlayPhase::MatchSetup | PlayPhase::SeasonHub | PlayPhase::PlayCall
    )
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
        ClockEvent::OvertimeStarted(period) => {
            match_state.last_headline = if period <= 1 {
                "OVERTIME! SUDDEN-DEATH POSSESSION RULES — KICKOFF!".to_string()
            } else {
                format!("OVERTIME PERIOD {period} ({period}OT)!")
            };
            reset_writer.write(ResetFormationMessage);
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
    play_clock.reset();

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

    let off_form = match_state.active_offensive_play_resolved().formation;
    let def_form = match_state.active_defensive_play_resolved().formation;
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
        let slot_yaw = if matches!(slot.assignment, PlayAssignment::Holder)
            || matches!(slot.assignment, PlayAssignment::Kicker { is_punt: false })
        {
            crate::kicking::kick_ball_spot_xz(match_state.rules.snap_kind, los_yd, possession)
                .map(|spot| {
                    let to_ball = Vec3::new(spot.x - wx, 0.0, spot.z - wz);
                    if to_ball.length_squared() > 0.01 {
                        horizontal_dir_to_yaw(to_ball.normalize())
                    } else {
                        off_yaw
                    }
                })
                .unwrap_or(off_yaw)
        } else {
            off_yaw
        };
        let entity = spawn_player_entity(
            &mut commands,
            &mut meshes,
            &visuals,
            possession,
            idx,
            slot,
            &resolved,
            Vec3::new(wx, 0.0, wz),
            slot_yaw,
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
    mut players: Query<(Entity, &mut FootballPlayer, &Transform)>,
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

        // Assign distinct, position-authentic NFL pass-rush plans per snap so every DL on the
        // front attacks differently (Edge Dip-Rip / Spin vs Interior Bull-Rush / Swim)!
        let mut rng = rand::rng();
        let mut offsides_detected: Option<(TeamSide, [f32; 3])> = None;
        for (_, mut p, tf) in &mut players {
            let awr_norm = ((p.attributes.awareness - 65.0) / 34.0).clamp(0.0, 1.0);
            if p.team == possession {
                // Offense knows the snap count: crisp, near-instant launch with tiny organic stagger (~0.02-0.06s).
                p.snap_reaction_timer = if matches!(p.position, Position::C | Position::Qb) {
                    rng.random_range(0.01..0.03)
                } else {
                    rng.random_range(0.02..0.06)
                };
            } else {
                let pyd = z_to_offense_yard(tf.translation.z, possession);
                if offsides_detected.is_none() && pyd < los_yd - 0.15 {
                    offsides_detected = Some((p.team, tf.translation.to_array()));
                }
                if p.position.is_defensive_line()
                    || matches!(p.assignment, PlayAssignment::PassRush { .. })
                {
                    // Defense reacts visually to ball movement (~0.09-0.17s) for a snappy ~0.60-0.72s edge get-off.
                    let base_react = 0.15 - awr_norm * 0.04;
                    p.snap_reaction_timer = (base_react + rng.random_range(-0.02..0.025)).clamp(0.08, 0.18);
                    let roll: f32 = rng.random();
                    p.dl_rush_style = match p.position {
                        Position::De | Position::Olb => {
                            if roll < 0.44 {
                                DlRushStyle::EdgeDipRip
                            } else if roll < 0.68 {
                                DlRushStyle::CounterSpin
                            } else if roll < 0.86 {
                                DlRushStyle::PowerBull
                            } else {
                                DlRushStyle::FinesseSwim
                            }
                        }
                        Position::Nt => {
                            if roll < 0.65 {
                                DlRushStyle::PowerBull
                            } else {
                                DlRushStyle::FinesseSwim
                            }
                        }
                        _ => {
                            // 3-tech DT / interior blitzers
                            if roll < 0.42 {
                                DlRushStyle::PowerBull
                            } else if roll < 0.78 {
                                DlRushStyle::FinesseSwim
                            } else {
                                DlRushStyle::EdgeDipRip
                            }
                        }
                    };
                    // Stagger initial pass-rush move windows across the front (~1.15-1.85s) so the
                    // pocket holds cleanly for realistic NFL time-to-pressure (2.5-3.1s)!
                    p.rush_move_timer = rng.random_range(1.15..1.85);
                } else {
                    // Linebackers & DBs read keys off the snap (~0.11-0.20s visual reaction).
                    let base_react = 0.18 - awr_norm * 0.05;
                    p.snap_reaction_timer = (base_react + rng.random_range(-0.02..0.025)).clamp(0.10, 0.21);
                }
            }
        }
        if let Some((team, world_pos)) = offsides_detected {
            off_writer.write(OfficiatingEventMessage(
                PlayEvent::PreSnapNeutralZoneBreach { team, world_pos },
            ));
        }

        *ball_state = BallState::Snapped {
            target_qb: qb,
            elapsed: 0.0,
        };
        play_clock.reset();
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
                let mut resolution = match_state.rules.resolve_play(msg.outcome);
                resolution.headline = format_sack_headline(
                    resolution.headline,
                    msg.outcome,
                    stat_tracker.tackler.as_ref(),
                );
                commit_resolved_play_stats(&mut match_state, &stat_tracker, msg.outcome, &resolution);
                let q_ev = match_state.rules.check_quarter_expiration_after_play();
                let raw_hl = match q_ev {
                    ClockEvent::TwoMinuteWarning => {
                        format!("{} — TWO-MINUTE WARNING!", resolution.headline)
                    }
                    ClockEvent::HalftimeReached => format!("{} — HALFTIME!", resolution.headline),
                    ClockEvent::OvertimeStarted(p) => {
                        if p <= 1 {
                            format!("{} — OVERTIME!", resolution.headline)
                        } else {
                            format!("{} — {p}OT!", resolution.headline)
                        }
                    }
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
                    let mut resolution = apply_penalty_decision(
                        &mut match_state.rules,
                        msg.outcome,
                        &officiating.ledger.flags,
                        recommended_accept,
                    );
                    if !recommended_accept {
                        resolution.headline = format_sack_headline(
                            resolution.headline,
                            msg.outcome,
                            stat_tracker.tackler.as_ref(),
                        );
                    }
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
                        ClockEvent::OvertimeStarted(p) => {
                            if p <= 1 {
                                format!("{} — OVERTIME!", resolution.headline)
                            } else {
                                format!("{} — {p}OT!", resolution.headline)
                            }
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
        first_run_wp_world: Option<Vec2>,
    }

    let snaps: Vec<AiSnap> = players
        .iter()
        .map(|(e, p, _, tf, v)| {
            let first_run_wp_world = match &p.assignment {
                PlayAssignment::BallCarrierRun { waypoints_yards } => {
                    waypoints_yards.first().map(|&(rx, rf)| {
                        let (wx, wz) = offense_local_to_world(los_yd, possession, rx, rf);
                        Vec2::new(wx, wz)
                    })
                }
                _ => None,
            };
            AiSnap {
                entity: e,
                team: p.team,
                slot: p.slot_index,
                pos: p.position,
                world_pos: tf.translation,
                vel: v.0,
                knocked_down: p.knocked_down,
                is_diving: p.dive_kind.is_some(),
                has_thrown_or_handed_off: p.has_thrown_or_handed_off,
                first_run_wp_world,
            }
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
    if carrier_past_los {
        play_clock.carrier_past_los_time += dt;
    } else {
        play_clock.carrier_past_los_time = 0.0;
    }
    let carrier_past_los_time = play_clock.carrier_past_los_time;

    let mut queued_throw: Option<ThrowBallMessage> = None;
    let mut queued_handoff: Option<HandoffMessage> = None;
    let mut dive_claimed_by_team: [bool; 2] = [
        snaps.iter().any(|s| s.team == TeamSide::Home && s.is_diving),
        snaps.iter().any(|s| s.team == TeamSide::Away && s.is_diving),
    ];

    for (entity, mut p, mut intent, tf, my_vel) in &mut players {
        if control.controlled == Some(entity) && !control.ai_takes_over_controlled {
            p.snap_reaction_timer = 0.0;
            continue;
        }
        if p.knocked_down {
            intent.move_dir = Vec3::ZERO;
            continue;
        }
        // Authentic human snap reaction / stance-uncoil window before AI explodes off the ball!
        if p.snap_reaction_timer > 0.0 {
            p.snap_reaction_timer = (p.snap_reaction_timer - dt).max(0.0);
            intent.move_dir = Vec3::ZERO;
            intent.sprint = false;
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
                                let (lane_sign, _) = compute_run_handoff_mesh(
                                    pos,
                                    rb.world_pos,
                                    rb.first_run_wp_world,
                                    drive_z,
                                );
                                // Open up out of the RB's lane (step back & opposite the RB's mesh side)
                                // instead of running head-on into the RB's capsule!
                                intent.move_dir =
                                    Vec3::new(-lane_sign * 0.72, 0.0, -drive_z * 0.69)
                                        .normalize_or_zero();
                                intent.look_dir = to_rb.normalize_or_zero();
                                if (elapsed > 0.36 && to_rb.length() < 2.25) || elapsed > 0.85 {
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

                        if to_drop.length() > 0.65 && elapsed < 1.45 {
                            // Phase 1: Compact rhythmic dropback to set depth
                            intent.move_dir = to_drop.normalize();
                        } else if edge_pressure && can_climb_pocket && elapsed >= 1.20 {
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

                        if (elapsed > 1.75 || nearest_rusher_dist < 2.9) && elapsed < 4.0 {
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
                                if score > 4.5 || nearest_rusher_dist < 2.6 || elapsed > 2.85 {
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
                                            if nearest_rusher_dist < 2.2 { 0.16 } else { 0.26 };
                                        p.ai_pending_throw_vel = Some(vel_vec);
                                        intent.move_dir = Vec3::ZERO;
                                        intent.look_dir =
                                            Vec3::new(v[0], 0.0, v[2]).normalize_or_zero();
                                        continue;
                                    }
                                }
                            }
                        }
                        if elapsed <= 4.0 {
                            continue;
                        }
                    }
                }
            }

            // Ball carrier running toward opponent end zone with evasion!
            let target_dir_z = if is_offense { drive_z } else { -drive_z };
            let mut desired = Vec3::new(0.0, 0.0, target_dir_z);

            if is_offense {
                let mut wp_idx = p.route_waypoint_idx;
                if let PlayAssignment::BallCarrierRun {
                    ref waypoints_yards,
                } = p.assignment
                {
                    while wp_idx < waypoints_yards.len() {
                        let (rx, rf) = waypoints_yards[wp_idx];
                        let (wx, wz) = offense_local_to_world(los_yd, possession, rx, rf);
                        let to_wp = Vec3::new(wx - pos.x, 0.0, wz - pos.z);
                        let passed_wp_fwd = (pos.z - wz) * drive_z > 0.45 && (pos.x - wx).abs() < 3.6;
                        if to_wp.length() < 1.65 || passed_wp_fwd {
                            wp_idx += 1;
                        } else {
                            desired = to_wp.normalize();
                            break;
                        }
                    }
                }
                p.route_waypoint_idx = wp_idx;
            }

            // Smooth tangential teammate avoidance (especially around the QB right after a handoff!)
            // so the ball carrier always slips cleanly around a teammate's hip instead of sticking.
            let base_dir = desired.normalize_or_zero();
            let right_perp = Vec3::new(-base_dir.z, 0.0, base_dir.x);
            for mate in snaps
                .iter()
                .filter(|s| s.team == p.team && s.entity != entity && !s.knocked_down)
            {
                let to_mate = Vec3::new(mate.world_pos.x - pos.x, 0.0, mate.world_pos.z - pos.z);
                let d = to_mate.length();
                let is_qb_mate = mate.pos == Position::Qb;
                let avoid_r = if is_qb_mate { 2.05 } else { 1.35 };
                if d < avoid_r && d > 0.05 {
                    let ahead = (to_mate / d).dot(base_dir);
                    if is_qb_mate || ahead > 0.12 {
                        let w = ((avoid_r - d) / avoid_r).clamp(0.0, 1.0);
                        let side_away = if to_mate.dot(right_perp) >= 0.0 {
                            -1.0
                        } else {
                            1.0
                        };
                        let strength = if is_qb_mate { 1.65 } else { 0.85 };
                        desired += right_perp * (side_away * w * strength);
                        desired -= (to_mate / d) * (w * if is_qb_mate { 0.65 } else { 0.25 });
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
            let carrier_dist = Vec2::new(carrier.world_pos.x - pos.x, carrier.world_pos.z - pos.z).length();
            let pursue_diag_delay = (0.38 - (p.attributes.awareness / 100.0) * 0.22).clamp(0.12, 0.35);
            let diagnosed_run = match_state.rules.snap_kind.is_kick_play()
                || (carrier_past_los && (carrier_dist < 4.0 || carrier_past_los_time >= pursue_diag_delay));
            if carrier.team != p.team && diagnosed_run {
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
            PlayAssignment::Holder => {
                // Holder stays kneeling cleanly through the live snap, hold & kick, then watches the uprights!
                intent.move_dir = Vec3::ZERO;
                let kick_done = matches!(
                    *ball_state,
                    BallState::KickInFlight { flight_time, .. } if flight_time > 0.45
                );
                let to_ball = Vec3::new(ball_pos.x - pos.x, 0.0, ball_pos.z - pos.z);
                if kick_done && to_ball.length_squared() > 0.04 {
                    intent.look_dir = to_ball.normalize();
                } else {
                    intent.look_dir = Vec3::ZERO;
                }
            }

            PlayAssignment::Kicker { .. } => {
                let to_ball = Vec3::new(ball_pos.x - pos.x, 0.0, ball_pos.z - pos.z);
                let is_fg_or_pat = matches!(
                    match_state.rules.snap_kind,
                    SnapKind::FieldGoal | SnapKind::ExtraPointKick
                );
                if p.kick_anim_timer > 0.0 || is_fg_or_pat {
                    // Finish kick follow-through smoothly (and watch FG/PAT flight rather than sprinting into the line!)
                    intent.move_dir = Vec3::ZERO;
                } else if to_ball.length() > 4.0 {
                    // On Kickoff/Punt, drift downfield as safety-net coverage after completing follow-through!
                    intent.move_dir = to_ball.normalize() * 0.65;
                } else {
                    intent.move_dir = Vec3::ZERO;
                }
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
                // On a live Punt snap before the ball is kicked, gunners release immediately downfield in their lane!
                let target = if kick_bounced {
                    predicted_ball_spot
                } else if kick_in_flight {
                    Vec3::new(lane_x * 0.4 + predicted_ball_spot.x * 0.6, 0.0, predicted_ball_spot.z)
                } else if match_state.rules.snap_kind == SnapKind::Punt {
                    Vec3::new(lane_x, 0.0, pos.z + drive_z * 28.0)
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
                // Authentic NFL Horseshoe Pocket Pass Protection:
                // - Tackles (LT/RT) execute a 45-degree KICK-SLIDE set widening slightly outside to
                //   cut off the edge speed-rush hoop, then RIDE edge rushers deep past the QB!
                // - Interior OL (LG/RG/C) vertical-set to form a firm wall and slide to HELP double-team
                //   an interior DT if uncovered!
                let is_tackle = matches!(p.position, Position::Lt | Position::Rt);
                let out_sign = if p.start_world_pos.x.abs() > 0.25 {
                    p.start_world_pos.x.signum()
                } else {
                    0.0
                };
                let anchor_x = p.start_world_pos.x + if is_tackle { out_sign * 0.65 } else { 0.0 };
                let anchor_z = p.start_world_pos.z - drive_z * yards_to_meters(drop_depth_yards);
                let anchor = Vec3::new(anchor_x, 0.0, anchor_z);
                let qb_pos = qb_snap
                    .map(|q| q.world_pos)
                    .unwrap_or(Vec3::new(0.0, 0.0, anchor_z - drive_z * 3.0));

                // Score nearby pass rushers preferring unblocked threats in our protection lane!
                let threat = snaps
                    .iter()
                    .filter(|s| s.team != p.team && !s.knocked_down)
                    .min_by(|a, b| {
                        let lane_score = |r: &&AiSnap| {
                            let dx = (r.world_pos.x - anchor_x).abs();
                            let d = r.world_pos.distance(pos);
                            let already_blocked = snaps.iter().any(|tm| {
                                tm.team == p.team
                                    && tm.entity != entity
                                    && !tm.knocked_down
                                    && tm.pos.is_offensive_line()
                                    && tm.world_pos.distance(r.world_pos) < 1.25
                            });
                            // Uncovered interior OL happily slide to double-team a close DT (+1.6 penalty only)
                            // while Tackles prioritize unblocked edge rushers!
                            let blocked_pen = if already_blocked {
                                if is_tackle { 4.2 } else { 1.75 }
                            } else {
                                0.0
                            };
                            d + dx * 0.45 + blocked_pen
                        };
                        lane_score(a).total_cmp(&lane_score(b))
                    });

                if let Some(rusher) = threat.filter(|r| r.world_pos.distance(pos) < 5.6) {
                    let r_dist = rusher.world_pos.distance(pos);
                    let cur_drop = (p.start_world_pos.z - pos.z) * drive_z;
                    let target_drop = yards_to_meters(drop_depth_yards);
                    // Initial Kick-Slide / Vertical Set window: explode smoothly back into the
                    // horseshoe pocket FIRST (2-3.5 yards deep for Tackles!) before engaging!
                    let kick_set_phase = !p.is_engaged_blocking
                        && ((is_tackle
                            && elapsed < 0.98
                            && cur_drop < target_drop * 0.85
                            && r_dist > 1.12)
                            || (!is_tackle
                                && elapsed < 0.65
                                && cur_drop < target_drop * 0.75
                                && r_dist > 1.15));

                    if kick_set_phase {
                        // Explosive kick-slide out of 2-point stance (not throttled by low-pad crawl!)
                        intent.low_pad_stance = false;
                        intent.sprint = is_tackle;
                        let to_anchor = Vec3::new(anchor.x - pos.x, 0.0, anchor.z - pos.z);
                        intent.move_dir = if to_anchor.length() > 0.20 {
                            to_anchor.normalize()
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
                        // Intercept on the rusher->QB line, keeping horseshoe pocket depth!
                        let to_qb = Vec3::new(
                            qb_pos.x - rusher.world_pos.x,
                            0.0,
                            qb_pos.z - rusher.world_pos.z,
                        )
                        .normalize_or_zero();
                        let mut block_spot = rusher.world_pos + to_qb * 1.05;
                        // Tackles ride wide edge rushers outside & deep past the QB ("wash up the arc")
                        if is_tackle {
                            if (rusher.world_pos.x - qb_pos.x).abs() > 1.9 {
                                block_spot.x += out_sign * 0.30;
                            }
                            let desired_edge_z = p.start_world_pos.z - drive_z * (target_drop * 0.65);
                            if (block_spot.z - desired_edge_z) * drive_z > 0.0 {
                                block_spot.z = block_spot.z * 0.45 + desired_edge_z * 0.55;
                            }
                        }
                        // Never step forward ahead of our starting LOS line in pass pro!
                        let max_fwd_z = p.start_world_pos.z - drive_z * 0.45;
                        if (block_spot.z - max_fwd_z) * drive_z > 0.0 {
                            block_spot.z = max_fwd_z;
                        }
                        let to_spot = Vec3::new(block_spot.x - pos.x, 0.0, block_spot.z - pos.z);
                        intent.move_dir = if to_spot.length() > 0.20 {
                            to_spot.normalize() * (to_spot.length() / 0.75).clamp(0.50, 1.0)
                        } else {
                            Vec3::ZERO
                        };
                        intent.look_dir = Vec3::new(
                            rusher.world_pos.x - pos.x,
                            0.0,
                            rusher.world_pos.z - pos.z,
                        )
                        .normalize_or_zero();
                    }
                } else {
                    let to_anchor = Vec3::new(anchor.x - pos.x, 0.0, anchor.z - pos.z);
                    intent.move_dir = if to_anchor.length() > 0.25 {
                        to_anchor.normalize() * 0.72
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

                // Real NFL Zone/Gap Run Blocking with Combo Double-Team -> 2nd-Level LB Climb!
                // - Covered OL fires low into playside shoulder of their DL to wash them out.
                // - Uncovered OL chips/combos on an adjacent DT for ~0.48s to generate double-team
                //   displacement, then peels off to climb onto the 2nd-level Linebacker!
                let search_anchor = pos + world_push * 2.2;
                let combo_window = elapsed < 0.72;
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
                                    && tm.world_pos.distance(d.world_pos) < 1.38
                            });
                            let is_lb = matches!(d.pos, Position::Ilb | Position::Olb);
                            // During initial combo_window, allow brief double-team on close DT;
                            // after 0.48s, strongly prioritize climbing to unblocked 2nd-level LB!
                            let blocked_pen = if teammate_already_on {
                                if combo_window && d.world_pos.distance(pos) < 1.85 {
                                    0.85
                                } else {
                                    5.8
                                }
                            } else {
                                0.0
                            };
                            let lb_climb_bonus = if !combo_window && is_lb && !teammate_already_on {
                                -1.35
                            } else {
                                0.0
                            };
                            base_d + blocked_pen + lb_climb_bonus
                        };
                        score(a).total_cmp(&score(b))
                    });

                if let Some(def) = target_def.filter(|d| d.world_pos.distance(pos) < 11.5) {
                    let to_def = Vec3::new(def.world_pos.x - pos.x, 0.0, def.world_pos.z - pos.z);
                    let d = to_def.length();
                    // Aim for the defender's playside shoulder so we SEAL/TURN them out of the lane!
                    let lateral_reach = push_dir.0.abs() > 0.50;
                    let aim_target = if lateral_reach && d > 1.15 {
                        def.world_pos + world_push * 0.55
                    } else {
                        def.world_pos
                    };
                    let to_aim = Vec3::new(aim_target.x - pos.x, 0.0, aim_target.z - pos.z);
                    intent.move_dir = if d < 1.55 {
                        (to_def.normalize_or_zero() * 0.42 + world_push * 0.78).normalize_or_zero()
                    } else {
                        (to_aim.normalize_or_zero() * 0.78 + world_push * 0.30).normalize_or_zero()
                    };
                    intent.look_dir = to_def.normalize_or_zero();
                    intent.sprint = d > 1.25;
                    if d < 1.25 && p.action_cooldown <= 0.0 && elapsed < 1.65 {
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
                    let first_wp_world = waypoints_yards.first().map(|&(rx, rf)| {
                        let (wx, wz) = offense_local_to_world(los_yd, possession, rx, rf);
                        Vec2::new(wx, wz)
                    });
                    let (_, mesh) =
                        compute_run_handoff_mesh(qb.world_pos, pos, first_wp_world, drive_z);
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

            PlayAssignment::QbDropback {
                is_run_handoff,
                handoff_slot,
                ..
            } => {
                // Post-handoff / post-throw QB clear-out: NEVER freeze like a pillar in the RB's lane!
                let mut clear_dir = Vec3::ZERO;
                if let Some(c) = carrier_snap.filter(|c| c.team == p.team && c.entity != entity) {
                    let from_c = Vec3::new(pos.x - c.world_pos.x, 0.0, pos.z - c.world_pos.z);
                    let dist = from_c.length();
                    if dist < 2.6 {
                        let c_vel_h = Vec3::new(c.vel.x, 0.0, c.vel.z);
                        let c_dir = if c_vel_h.length_squared() > 0.25 {
                            c_vel_h.normalize()
                        } else {
                            Vec3::new(0.0, 0.0, drive_z)
                        };
                        let right = Vec3::new(-c_dir.z, 0.0, c_dir.x);
                        let side = if from_c.dot(right) >= 0.0 { 1.0 } else { -1.0 };
                        clear_dir = (right * side * 0.85 - c_dir * 0.55).normalize_or_zero();
                    } else if is_run_handoff && elapsed < 1.85 {
                        // Authentic opposite-side bootleg fake to vacate the backfield cleanly
                        let rb_wp = handoff_slot.and_then(|slot| {
                            snaps
                                .iter()
                                .find(|s| s.team == possession && s.slot == slot)
                                .and_then(|s| s.first_run_wp_world)
                        });
                        let (lane_sign, _) =
                            compute_run_handoff_mesh(pos, c.world_pos, rb_wp, drive_z);
                        clear_dir = Vec3::new(-lane_sign * 0.88, 0.0, -drive_z * 0.48)
                            .normalize_or_zero();
                    }
                }
                intent.move_dir = clear_dir;
                intent.look_dir =
                    Vec3::new(ball_pos.x - pos.x, 0.0, ball_pos.z - pos.z).normalize_or_zero();
            }

            PlayAssignment::PassRush { lane_offset_yards } => {
                if qb_has_thrown || kick_in_flight {
                    // QB has released the pass OR the FG/Punt has already been kicked:
                    // immediately abort the rush so defenders don't smash the QB/Kicker/Holder late!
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

                    // Authentic NFL Rush Lanes:
                    // - Edge Rushers (DE / OLB): wide SPEED-RUSH HOOP ARC around OT's outside shoulder
                    //   (or inside counter lane if `CounterSpin`!), forcing OT to kick-slide deep!
                    // - Interior Tackles (DT / NT): attack HALF-MAN GAP SHOULDER (`A/B-gap`) rather
                    //   than blindly running dead-center into the Guard's chest!
                    let is_edge = matches!(p.position, Position::De | Position::Olb)
                        || lane_offset_yards.abs() >= 2.2;
                    let rb_is_live_carrier = carrier_snap
                        .is_some_and(|c| c.team != p.team && c.pos != Position::Qb);

                    let target_pos = if rb_is_live_carrier {
                        // Immediate run-play recognition: pursue the RB's gap!
                        qb_or_carrier
                    } else if is_edge && elapsed < 1.85 && p.shed_timer <= 0.0 {
                        let edge_sign = if lane_offset_yards >= 0.0 { 1.0 } else { -1.0 };
                        let arc_width = if p.dl_rush_style == DlRushStyle::PowerBull {
                            1.15
                        } else {
                            2.25
                        };
                        let (ax, az) = offense_local_to_world(
                            los_yd,
                            possession,
                            lane_offset_yards + edge_sign * arc_width,
                            -4.2,
                        );
                        Vec3::new(ax, 0.0, az)
                    } else if !is_edge && elapsed < 1.15 && p.shed_timer <= 0.0 {
                        // Interior half-man gap attack (shoot A/B gap shoulder, not center mass!)
                        let gap_nudge = if p.dl_rush_style == DlRushStyle::PowerBull {
                            0.0
                        } else if lane_offset_yards >= 0.0 {
                            0.55
                        } else {
                            -0.55
                        };
                        let (gx, gz) = offense_local_to_world(
                            los_yd,
                            possession,
                            lane_offset_yards + gap_nudge,
                            -3.2,
                        );
                        Vec3::new(gx, 0.0, gz)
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

                    if p.is_engaged_blocking && p.action_cooldown <= 0.0 && elapsed > 1.15 {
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
                        elapsed > 1.15 && carrier.pos != Position::Qb && carrier_yd > los_yd - 3.5;
                    // Delayed QB blitz / contain if QB holds ball > 3.6s OR scrambles outside tackle box!
                    let qb_blitz_triggered = carrier.pos == Position::Qb
                        && (elapsed > 3.6 || carrier.world_pos.x.abs() > 4.8);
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

/// Enriches a sack headline with the defender who brought down the QB (e.g. `SACKED BY #97 M. VANCE! (-7 YDS)`).
fn format_sack_headline(
    headline: String,
    outcome: PlayOutcome,
    tackler: Option<&StatPlayerRef>,
) -> String {
    if !matches!(outcome, PlayOutcome::SackedAt { .. }) {
        return headline;
    }
    let Some(t) = tackler else {
        return headline;
    };
    let who = format!("#{} {}", t.jersey, t.name.to_uppercase());
    if headline.starts_with("SACKED IN THE END ZONE") {
        headline.replacen(
            "SACKED IN THE END ZONE",
            &format!("SACKED IN THE END ZONE BY {who}"),
            1,
        )
    } else if headline.starts_with("SACKED!") {
        headline.replacen("SACKED!", &format!("SACKED BY {who}!"), 1)
    } else if headline.contains("(SACKED)") {
        headline.replacen("(SACKED)", &format!("(SACKED BY {who})"), 1)
    } else {
        headline
    }
}

/// Computes the lateral world-X side (`+1.0` or `-1.0`) the RB will pass the QB on during a run
/// handoff, plus the clean pre-handoff mesh target point that avoids head-on QB/RB collisions.
fn compute_run_handoff_mesh(
    qb_pos: Vec3,
    rb_pos: Vec3,
    first_wp_world: Option<Vec2>,
    drive_z: f32,
) -> (f32, Vec3) {
    let lane_sign = if let Some(wp) = first_wp_world {
        let dx_wp = wp.x - qb_pos.x;
        if dx_wp.abs() > 0.10 {
            dx_wp.signum()
        } else {
            let dx_rb = rb_pos.x - qb_pos.x;
            if dx_rb.abs() > 0.15 {
                dx_rb.signum()
            } else {
                1.0
            }
        }
    } else {
        let dx_rb = rb_pos.x - qb_pos.x;
        if dx_rb.abs() > 0.15 {
            dx_rb.signum()
        } else {
            1.0
        }
    };

    let rb_fwd_rel_qb = (rb_pos.z - qb_pos.z) * drive_z;
    let rb_side_rel_qb = (rb_pos.x - qb_pos.x) * lane_sign;

    // 1. Jet sweep / motion runner already well in front of QB: cross cleanly in front of QB's face.
    // 2. Shotgun opposite-side RB (e.g. Inside Zone) still behind/level with QB: step forward past
    //    the QB's near hip FIRST (avoiding a diagonal straight through the QB's torso) before crossing.
    // 3. Under-center / I-Form / Pistol / same-side shotgun: pass cleanly BESIDE the QB's hip on
    //    `lane_sign` with 1.20 m lateral clearance.
    let mesh = if rb_fwd_rel_qb > 0.45 {
        Vec3::new(
            qb_pos.x + lane_sign * 0.65,
            0.0,
            qb_pos.z + drive_z * 1.15,
        )
    } else if rb_fwd_rel_qb > -1.35 && rb_side_rel_qb < -0.55 {
        Vec3::new(
            qb_pos.x - lane_sign * 0.95,
            0.0,
            qb_pos.z + drive_z * 1.15,
        )
    } else {
        Vec3::new(
            qb_pos.x + lane_sign * 1.20,
            0.0,
            qb_pos.z + drive_z * 0.45,
        )
    };
    (lane_sign, mesh)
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

    #[test]
    fn run_handoff_mesh_clears_qb_capsule_on_every_run_play() {
        let lib = PlaybookLibrary::load_or_embedded();
        let los_yd = 35.0;
        let run_plays: Vec<_> = lib
            .scrimmage_offense()
            .into_iter()
            .filter(|p| p.category == PlayCategory::Run)
            .collect();
        assert!(!run_plays.is_empty());

        for base_play in run_plays {
            for flipped in [false, true] {
                let play = if flipped {
                    base_play.flipped()
                } else {
                    base_play.clone()
                };
                for poss in [TeamSide::Home, TeamSide::Away] {
                    let drive_z = drive_direction(poss);
                    let qb_slot = play
                        .formation
                        .slots
                        .iter()
                        .find(|s| s.position == Position::Qb)
                        .unwrap();
                    let PlayAssignment::QbDropback {
                        is_run_handoff: true,
                        handoff_slot: Some(rb_idx),
                        ..
                    } = qb_slot.assignment
                    else {
                        continue;
                    };
                    let rb_slot = &play.formation.slots[rb_idx];
                    let (qbx, qbz) = offense_local_to_world(
                        los_yd,
                        poss,
                        qb_slot.offset_yards.0,
                        qb_slot.offset_yards.1,
                    );
                    let (rbx, rbz) = offense_local_to_world(
                        los_yd,
                        poss,
                        rb_slot.offset_yards.0,
                        rb_slot.offset_yards.1,
                    );
                    let qb_pos = Vec3::new(qbx, 0.0, qbz);
                    let rb_pos = Vec3::new(rbx, 0.0, rbz);
                    let first_wp = match &rb_slot.assignment {
                        PlayAssignment::BallCarrierRun { waypoints_yards } => {
                            waypoints_yards.first().map(|&(rx, rf)| {
                                let (wx, wz) = offense_local_to_world(los_yd, poss, rx, rf);
                                Vec2::new(wx, wz)
                            })
                        }
                        _ => None,
                    };

                    let (lane_sign, mesh) =
                        compute_run_handoff_mesh(qb_pos, rb_pos, first_wp, drive_z);

                    // Closest distance from QB center to the RB -> mesh segment must clear both capsules!
                    let seg = Vec2::new(mesh.x - rb_pos.x, mesh.z - rb_pos.z);
                    let to_qb = Vec2::new(qb_pos.x - rb_pos.x, qb_pos.z - rb_pos.z);
                    let t = if seg.length_squared() > 1e-4 {
                        (to_qb.dot(seg) / seg.length_squared()).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let closest = Vec2::new(rb_pos.x, rb_pos.z) + seg * t;
                    let clearance = closest.distance(Vec2::new(qb_pos.x, qb_pos.z));
                    assert!(
                        clearance >= 0.72,
                        "Play '{}' (flipped={flipped}, poss={poss:?}) RB->mesh path clips QB (clearance={clearance:.2}m, lane_sign={lane_sign})",
                        play.id
                    );
                }
            }
        }
    }
}
