use serde::{Deserialize, Serialize};

use crate::{format_yard_line, GameRulesState, PlayOutcome, PlayResolution, SnapKind, TeamSide};

/// Controls how strictly the rulebook is enforced and whether illegal throw attempts are allowed & flagged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum OfficiatingMode {
    /// Authentic physics sim: you can attempt illegal throws/hits and referees throw yellow flags!
    #[default]
    AuthenticFlags,
    /// Guardrails: blocks accidental illegal forward throws on input while still flagging physics fouls.
    Guardrails,
    /// Sandboxed arcade mode: officiating flags disabled (backward laterals still legal).
    Off,
}

impl OfficiatingMode {
    pub const ALL: [OfficiatingMode; 3] = [
        OfficiatingMode::AuthenticFlags,
        OfficiatingMode::Guardrails,
        OfficiatingMode::Off,
    ];

    pub fn label(self) -> &'static str {
        match self {
            OfficiatingMode::AuthenticFlags => "AUTHENTIC (ALLOW & FLAG)",
            OfficiatingMode::Guardrails => "GUARDRAILS + FLAGS",
            OfficiatingMode::Off => "FLAGS OFF",
        }
    }

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|&m| m == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RulebookConfig {
    pub mode: OfficiatingMode,
    /// NFL "one-step" grace window after QB release before a knockdown is Roughing the Passer.
    pub roughing_passer_grace_secs: f32,
    /// NFL Rule 8-3-1: offensive linemen may not be more than ~1 yard downfield on a forward pass.
    pub ineligible_downfield_max_yd: f32,
}

impl Default for RulebookConfig {
    fn default() -> Self {
        Self {
            mode: OfficiatingMode::AuthenticFlags,
            roughing_passer_grace_secs: 0.62,
            ineligible_downfield_max_yd: 1.45,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PenaltyKind {
    IllegalForwardPass,
    PassBeyondLineOfScrimmage,
    IneligibleDownfield,
    DefensivePassInterference,
    OffensivePassInterference,
    RoughingThePasser,
    Offsides,
    FalseStart,
    DelayOfGame,
    IllegalMotion,
    IllegalTouching,
}

impl PenaltyKind {
    pub fn label(self) -> &'static str {
        match self {
            PenaltyKind::IllegalForwardPass => "ILLEGAL FORWARD PASS",
            PenaltyKind::PassBeyondLineOfScrimmage => "ILLEGAL PASS BEYOND LOS",
            PenaltyKind::IneligibleDownfield => "INELIGIBLE MAN DOWNFIELD",
            PenaltyKind::DefensivePassInterference => "DEFENSIVE PASS INTERFERENCE",
            PenaltyKind::OffensivePassInterference => "OFFENSIVE PASS INTERFERENCE",
            PenaltyKind::RoughingThePasser => "ROUGHING THE PASSER",
            PenaltyKind::Offsides => "OFFSIDES",
            PenaltyKind::FalseStart => "FALSE START",
            PenaltyKind::DelayOfGame => "DELAY OF GAME",
            PenaltyKind::IllegalMotion => "ILLEGAL MOTION",
            PenaltyKind::IllegalTouching => "ILLEGAL TOUCHING (ONSIDE)",
        }
    }

    pub fn summary(self) -> &'static str {
        match self {
            PenaltyKind::IllegalForwardPass => "5 YDS + LOSS OF DOWN",
            PenaltyKind::PassBeyondLineOfScrimmage => "5 YDS + LOSS OF DOWN",
            PenaltyKind::IneligibleDownfield => "5 YDS, REPLAY DOWN",
            PenaltyKind::DefensivePassInterference => "SPOT FOUL + AUTO 1ST DOWN",
            PenaltyKind::OffensivePassInterference => "10 YDS, REPLAY DOWN",
            PenaltyKind::RoughingThePasser => "15 YDS + AUTO 1ST DOWN",
            PenaltyKind::Offsides => "5 YDS (FREE PLAY)",
            PenaltyKind::FalseStart => "5 YDS (DEAD BALL)",
            PenaltyKind::DelayOfGame => "5 YDS (DEAD BALL)",
            PenaltyKind::IllegalMotion => "5 YDS, REPLAY DOWN",
            PenaltyKind::IllegalTouching => "RECEIVING TEAM BALL AT SPOT",
        }
    }

    pub fn yards(self) -> u32 {
        match self {
            PenaltyKind::RoughingThePasser | PenaltyKind::DefensivePassInterference => 15,
            PenaltyKind::OffensivePassInterference => 10,
            PenaltyKind::IllegalForwardPass
            | PenaltyKind::PassBeyondLineOfScrimmage
            | PenaltyKind::IneligibleDownfield
            | PenaltyKind::Offsides
            | PenaltyKind::FalseStart
            | PenaltyKind::DelayOfGame
            | PenaltyKind::IllegalMotion => 5,
            PenaltyKind::IllegalTouching => 0,
        }
    }

    /// Priority used when multiple flags against the same team occur on one down (picks biggest enforcement).
    pub fn severity_rank(self) -> u8 {
        match self {
            PenaltyKind::DefensivePassInterference => 90,
            PenaltyKind::RoughingThePasser => 85,
            PenaltyKind::OffensivePassInterference => 70,
            PenaltyKind::IllegalForwardPass | PenaltyKind::PassBeyondLineOfScrimmage => 65,
            PenaltyKind::IllegalTouching => 50,
            PenaltyKind::IneligibleDownfield | PenaltyKind::IllegalMotion => 40,
            PenaltyKind::Offsides | PenaltyKind::FalseStart | PenaltyKind::DelayOfGame => 30,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PenaltyFlag {
    pub kind: PenaltyKind,
    pub against: TeamSide,
    /// Offense-relative yard line `[0..100]` of the foul spot.
    pub spot_offense_yard: f32,
    pub is_dead_ball: bool,
    pub world_pos: [f32; 3],
}

/// Factual play events emitted by physics/ball/input systems into the pure-Rust officiating engine.
#[derive(Debug, Clone)]
pub enum PlayEvent {
    PassThrown {
        thrower_team: TeamSide,
        from_offense_yard: f32,
        is_forward: bool,
        play_time: f32,
        world_pos: [f32; 3],
        /// Maximum yards past LOS reached by any ineligible offensive lineman at release.
        ol_max_yard_past_los: f32,
    },
    BallPositionSample {
        offense_yard: f32,
        carrier_team: TeamSide,
    },
    PassTipped,
    PassEnded,
    PlayerHardContact {
        hitter_team: TeamSide,
        victim_team: TeamSide,
        victim_is_qb: bool,
        victim_is_eligible_receiver: bool,
        victim_offense_yard: f32,
        play_time: f32,
        world_pos: [f32; 3],
    },
    PreSnapNeutralZoneBreach {
        team: TeamSide,
        world_pos: [f32; 3],
    },
    PreSnapIllegalMotion {
        team: TeamSide,
        world_pos: [f32; 3],
    },
}

/// Per-down authoritative fact sheet maintained by `OfficiatingEngine`, reset on every snap.
#[derive(Debug, Clone)]
pub struct PlayLedger {
    pub snap_kind: SnapKind,
    pub starting_possession: TeamSide,
    pub los_yard: f32,
    pub forward_passes_thrown: u8,
    pub ball_crossed_los: bool,
    pub possession_changed: bool,
    pub pass_in_flight: bool,
    pub pass_tipped: bool,
    pub qb_release_time: Option<f32>,
    pub flags: Vec<PenaltyFlag>,
}

impl Default for PlayLedger {
    fn default() -> Self {
        Self {
            snap_kind: SnapKind::Scrimmage,
            starting_possession: TeamSide::Home,
            los_yard: 25.0,
            forward_passes_thrown: 0,
            ball_crossed_los: false,
            possession_changed: false,
            pass_in_flight: false,
            pass_tipped: false,
            qb_release_time: None,
            flags: Vec::new(),
        }
    }
}

impl PlayLedger {
    pub fn reset_for_snap(&mut self, rules: &GameRulesState) {
        self.snap_kind = rules.snap_kind;
        self.starting_possession = rules.possession;
        self.los_yard = rules.line_of_scrimmage_yd;
        self.forward_passes_thrown = 0;
        self.ball_crossed_los = false;
        self.possession_changed = false;
        self.pass_in_flight = false;
        self.pass_tipped = false;
        self.qb_release_time = None;
        self.flags.clear();
    }

    pub fn has_live_flags(&self) -> bool {
        !self.flags.is_empty()
    }

    /// True if a player on `carrier_team` at `carrier_offense_yard` may legally attempt a forward pass right now.
    pub fn can_legally_forward_pass(
        &self,
        carrier_team: TeamSide,
        carrier_offense_yard: f32,
    ) -> bool {
        !self.snap_kind.is_kick_play()
            && carrier_team == self.starting_possession
            && !self.possession_changed
            && self.forward_passes_thrown == 0
            && !self.ball_crossed_los
            && carrier_offense_yard <= self.los_yard + 0.45
    }

    fn record_flag(&mut self, flag: PenaltyFlag) -> Option<PenaltyFlag> {
        // Deduplicate same foul against same team on the same play
        if self
            .flags
            .iter()
            .any(|f| f.kind == flag.kind && f.against == flag.against)
        {
            return None;
        }
        self.flags.push(flag.clone());
        Some(flag)
    }

    /// Observes a single factual `PlayEvent` and returns any newly thrown `PenaltyFlag`s.
    pub fn observe(&mut self, config: &RulebookConfig, event: PlayEvent) -> Vec<PenaltyFlag> {
        let mut newly_thrown = Vec::new();
        let flags_active = config.mode != OfficiatingMode::Off;

        match event {
            PlayEvent::PassThrown {
                thrower_team,
                from_offense_yard,
                is_forward,
                play_time,
                world_pos,
                ol_max_yard_past_los,
            } => {
                // Backward lateral pass is ALWAYS legal at any point in a live play!
                if !is_forward {
                    return newly_thrown;
                }

                // Rule 8-1: Legal forward pass requires scrimmage play, starting offense,
                // zero prior forward passes, behind LOS, and ball never having crossed LOS.
                if flags_active {
                    let illegal_second_or_post_change = self.snap_kind.is_kick_play()
                        || self.possession_changed
                        || thrower_team != self.starting_possession
                        || self.forward_passes_thrown >= 1;

                    if illegal_second_or_post_change {
                        if let Some(f) = self.record_flag(PenaltyFlag {
                            kind: PenaltyKind::IllegalForwardPass,
                            against: thrower_team,
                            spot_offense_yard: from_offense_yard.clamp(1.0, 99.0),
                            is_dead_ball: false,
                            world_pos,
                        }) {
                            newly_thrown.push(f);
                        }
                    } else if from_offense_yard > self.los_yard + 0.45 || self.ball_crossed_los {
                        if let Some(f) = self.record_flag(PenaltyFlag {
                            kind: PenaltyKind::PassBeyondLineOfScrimmage,
                            against: thrower_team,
                            spot_offense_yard: from_offense_yard.clamp(1.0, 99.0),
                            is_dead_ball: false,
                            world_pos,
                        }) {
                            newly_thrown.push(f);
                        }
                    }

                    // Rule 8-3-1: Ineligible offensive lineman > ~1.45 yds past LOS on forward pass
                    if !illegal_second_or_post_change
                        && ol_max_yard_past_los > config.ineligible_downfield_max_yd
                    {
                        if let Some(f) = self.record_flag(PenaltyFlag {
                            kind: PenaltyKind::IneligibleDownfield,
                            against: self.starting_possession,
                            spot_offense_yard: self.los_yard,
                            is_dead_ball: false,
                            world_pos,
                        }) {
                            newly_thrown.push(f);
                        }
                    }
                }

                self.forward_passes_thrown = self.forward_passes_thrown.saturating_add(1);
                self.pass_in_flight = true;
                self.pass_tipped = false;
                if self.qb_release_time.is_none() && thrower_team == self.starting_possession {
                    self.qb_release_time = Some(play_time);
                }
            }

            PlayEvent::BallPositionSample {
                offense_yard,
                carrier_team,
            } => {
                if carrier_team != self.starting_possession {
                    self.possession_changed = true;
                }
                if !self.snap_kind.is_kick_play() && offense_yard > self.los_yard + 0.45 {
                    self.ball_crossed_los = true;
                }
            }

            PlayEvent::PassTipped => {
                self.pass_tipped = true;
            }

            PlayEvent::PassEnded => {
                self.pass_in_flight = false;
            }

            PlayEvent::PlayerHardContact {
                hitter_team,
                victim_team,
                victim_is_qb,
                victim_is_eligible_receiver,
                victim_offense_yard,
                play_time,
                world_pos,
            } => {
                if !flags_active || hitter_team == victim_team || self.snap_kind.is_kick_play() {
                    return newly_thrown;
                }

                // Rule 12-2-11: Roughing the Passer (knocking down QB past the 1-step grace window!)
                if victim_is_qb
                    && victim_team == self.starting_possession
                    && !self.possession_changed
                {
                    if let Some(release_t) = self.qb_release_time {
                        if play_time - release_t > config.roughing_passer_grace_secs {
                            if let Some(f) = self.record_flag(PenaltyFlag {
                                kind: PenaltyKind::RoughingThePasser,
                                against: hitter_team,
                                spot_offense_yard: victim_offense_yard.clamp(1.0, 99.0),
                                is_dead_ball: false,
                                world_pos,
                            }) {
                                newly_thrown.push(f);
                            }
                        }
                    }
                }

                // Rule 8-5: Pass Interference (only while pass is airborne & NOT tipped!)
                if self.pass_in_flight && !self.pass_tipped && victim_offense_yard > self.los_yard + 1.0 {
                    if hitter_team != self.starting_possession
                        && victim_team == self.starting_possession
                        && victim_is_eligible_receiver
                    {
                        if let Some(f) = self.record_flag(PenaltyFlag {
                            kind: PenaltyKind::DefensivePassInterference,
                            against: hitter_team,
                            spot_offense_yard: victim_offense_yard.clamp(1.0, 99.0),
                            is_dead_ball: false,
                            world_pos,
                        }) {
                            newly_thrown.push(f);
                        }
                    } else if hitter_team == self.starting_possession
                        && victim_team != self.starting_possession
                    {
                        if let Some(f) = self.record_flag(PenaltyFlag {
                            kind: PenaltyKind::OffensivePassInterference,
                            against: hitter_team,
                            spot_offense_yard: self.los_yard,
                            is_dead_ball: false,
                            world_pos,
                        }) {
                            newly_thrown.push(f);
                        }
                    }
                }
            }

            PlayEvent::PreSnapNeutralZoneBreach { team, world_pos } => {
                if !flags_active || self.snap_kind.is_kick_play() {
                    return newly_thrown;
                }
                if team != self.starting_possession {
                    if let Some(f) = self.record_flag(PenaltyFlag {
                        kind: PenaltyKind::Offsides,
                        against: team,
                        spot_offense_yard: self.los_yard,
                        is_dead_ball: false, // Live-ball Free Play!
                        world_pos,
                    }) {
                        newly_thrown.push(f);
                    }
                } else if let Some(f) = self.record_flag(PenaltyFlag {
                    kind: PenaltyKind::FalseStart,
                    against: team,
                    spot_offense_yard: self.los_yard,
                    is_dead_ball: true,
                    world_pos,
                }) {
                    newly_thrown.push(f);
                }
            }

            PlayEvent::PreSnapIllegalMotion { team, world_pos } => {
                if !flags_active || self.snap_kind.is_kick_play() {
                    return newly_thrown;
                }
                if let Some(f) = self.record_flag(PenaltyFlag {
                    kind: PenaltyKind::IllegalMotion,
                    against: team,
                    spot_offense_yard: self.los_yard,
                    is_dead_ball: false,
                    world_pos,
                }) {
                    newly_thrown.push(f);
                }
            }
        }

        newly_thrown
    }
}

/// Applies NFL half-the-distance-to-the-goal enforcement:
/// - `delta_yards > 0`: marches forward toward opponent's goal line (100).
/// - `delta_yards < 0`: marches backward toward own goal line (0).
pub fn apply_yardage_with_half_distance(from_yard: f32, delta_yards: f32) -> f32 {
    if delta_yards > 0.0 {
        let dist_to_goal = (100.0 - from_yard).max(0.0);
        let actual = if dist_to_goal < delta_yards * 2.0 {
            dist_to_goal * 0.5
        } else {
            delta_yards
        };
        (from_yard + actual).clamp(1.0, 99.0)
    } else if delta_yards < 0.0 {
        let dist_to_own = from_yard.max(0.0);
        let mag = -delta_yards;
        let actual = if dist_to_own < mag * 2.0 {
            dist_to_own * 0.5
        } else {
            mag
        };
        (from_yard - actual).clamp(1.0, 99.0)
    } else {
        from_yard.clamp(1.0, 99.0)
    }
}

/// Summary of how penalties on a completed play should be handled.
#[derive(Debug, Clone)]
pub enum PenaltyResolutionPlan {
    NoFlags,
    Offsetting,
    SingleSide {
        primary_flag: PenaltyFlag,
        offended_team: TeamSide,
        recommended_accept: bool,
    },
}

/// Inspects active flags on a completed down, detects offsetting fouls, selects the primary
/// foul if one team committed multiple, and computes whether accepting or declining is better!
pub fn analyze_play_penalties(
    rules: &GameRulesState,
    outcome: PlayOutcome,
    flags: &[PenaltyFlag],
) -> PenaltyResolutionPlan {
    if flags.is_empty() {
        return PenaltyResolutionPlan::NoFlags;
    }

    let has_home = flags.iter().any(|f| f.against == TeamSide::Home);
    let has_away = flags.iter().any(|f| f.against == TeamSide::Away);
    if has_home && has_away {
        return PenaltyResolutionPlan::Offsetting;
    }

    let primary_flag = flags
        .iter()
        .max_by_key(|f| f.kind.severity_rank())
        .cloned()
        .unwrap();
    let offended_team = primary_flag.against.opponent();

    // Simulate both Accept & Decline on cloned rules to compute optimal recommendation!
    let mut sim_accept = rules.clone();
    let _ = apply_penalty_decision(&mut sim_accept, outcome, std::slice::from_ref(&primary_flag), true);
    let mut sim_decline = rules.clone();
    let _ = apply_penalty_decision(&mut sim_decline, outcome, std::slice::from_ref(&primary_flag), false);

    let score_state = |s: &GameRulesState, team: TeamSide| -> f32 {
        let my_pts = match team {
            TeamSide::Home => s.home_score as f32,
            TeamSide::Away => s.away_score as f32,
        };
        let opp_pts = match team.opponent() {
            TeamSide::Home => s.home_score as f32,
            TeamSide::Away => s.away_score as f32,
        };
        let pts_diff = (my_pts - opp_pts) * 50.0;
        let poss_bonus = if s.possession == team {
            let down_penalty = (s.down as f32 - 1.0) * 4.5;
            let dist_penalty = (s.first_down_line_yd - s.line_of_scrimmage_yd).max(0.0) * 0.45;
            30.0 + s.line_of_scrimmage_yd * 0.55 - down_penalty - dist_penalty
        } else {
            let down_bonus = (s.down as f32 - 1.0) * 4.5;
            let dist_bonus = (s.first_down_line_yd - s.line_of_scrimmage_yd).max(0.0) * 0.45;
            -30.0 - s.line_of_scrimmage_yd * 0.55 + down_bonus + dist_bonus
        };
        pts_diff + poss_bonus
    };

    let accept_val = score_state(&sim_accept, offended_team);
    let decline_val = score_state(&sim_decline, offended_team);
    let recommended_accept = accept_val >= decline_val;

    PenaltyResolutionPlan::SingleSide {
        primary_flag,
        offended_team,
        recommended_accept,
    }
}

/// Applies the final play resolution with penalty enforcement (`accept = true/false`).
pub fn apply_penalty_decision(
    rules: &mut GameRulesState,
    outcome: PlayOutcome,
    flags: &[PenaltyFlag],
    accept: bool,
) -> PlayResolution {
    if flags.is_empty() {
        return rules.resolve_play(outcome);
    }

    let has_home = flags.iter().any(|f| f.against == TeamSide::Home);
    let has_away = flags.iter().any(|f| f.against == TeamSide::Away);
    if has_home && has_away {
        rules.clock.clock_running = false;
        rules.clock.play_clock_secs = rules.config.length.play_clock_secs();
        return PlayResolution {
            headline: "OFFSETTING PENALTIES — REPLAY DOWN".to_string(),
            yards_gained: 0.0,
            first_down: false,
            turnover: false,
            scored_points: 0,
            scoring_team: None,
        };
    }

    let primary = flags
        .iter()
        .max_by_key(|f| f.kind.severity_rank())
        .cloned()
        .unwrap();

    if !accept {
        let mut res = rules.resolve_play(outcome);
        res.headline = format!("{} (PENALTY DECLINED)", res.headline);
        return res;
    }

    let old_los = rules.line_of_scrimmage_yd;
    let offense = rules.possession;
    let defense = offense.opponent();
    // NFL Rule 4-3-2(f): Outside the late-half stop window (last 2:00 Q2 / 5:00 Q4), clock resumes on
    // ready-for-play after a live-ball penalty if the play itself didn't stop the clock (e.g. incompletion)!
    let qtr_len = rules.config.length.quarter_secs();
    let in_late_stop = rules.clock.is_late_half_stop_window(qtr_len);
    let outcome_stops_clock = matches!(
        outcome,
        PlayOutcome::IncompletePass
            | PlayOutcome::Touchdown
            | PlayOutcome::DefensiveTouchdown
            | PlayOutcome::KickReturnTouchdown
            | PlayOutcome::Safety
            | PlayOutcome::ReturnSafety
            | PlayOutcome::InterceptionAt { .. }
            | PlayOutcome::Touchback
            | PlayOutcome::FumbleOutOfBounds { .. }
    );
    rules.clock.clock_running = !in_late_stop && !outcome_stops_clock && !primary.is_dead_ball;
    rules.clock.play_clock_secs = rules.config.length.play_clock_secs();

    match primary.kind {
        PenaltyKind::IllegalForwardPass | PenaltyKind::PassBeyondLineOfScrimmage => {
            // NFL Rule 11-5-1(b): Offensive spot foul committed inside own end zone is a SAFETY!
            if primary.against == offense && primary.spot_offense_yard <= 0.0 {
                let mut res = rules.resolve_play(PlayOutcome::Safety);
                res.headline = format!(
                    "PENALTY ({}): {} IN END ZONE — {}",
                    primary.against.label(),
                    primary.kind.label(),
                    res.headline
                );
                return res;
            }
            // 5 yards from spot of foul + LOSS OF DOWN!
            let spot = primary.spot_offense_yard.min(old_los + 12.0);
            let new_los = apply_yardage_with_half_distance(spot, -5.0);
            if rules.down >= 4 {
                let def_los = (100.0 - new_los).clamp(1.0, 99.0);
                rules.snap_kind = SnapKind::Scrimmage;
                rules.possession = defense;
                rules.down = 1;
                rules.line_of_scrimmage_yd = def_los;
                rules.first_down_line_yd = (def_los + 10.0).min(100.0);
                PlayResolution {
                    headline: format!(
                        "PENALTY ({}): {} — LOSS OF DOWN! TURNOVER ON DOWNS",
                        primary.against.label(),
                        primary.kind.label()
                    ),
                    yards_gained: new_los - old_los,
                    first_down: false,
                    turnover: true,
                    scored_points: 0,
                    scoring_team: None,
                }
            } else {
                rules.snap_kind = SnapKind::Scrimmage;
                rules.down += 1;
                rules.line_of_scrimmage_yd = new_los;
                PlayResolution {
                    headline: format!(
                        "PENALTY ({}): {} — 5 YDS & LOSS OF DOWN ({})",
                        primary.against.label(),
                        primary.kind.label(),
                        format_yard_line(new_los)
                    ),
                    yards_gained: new_los - old_los,
                    first_down: false,
                    turnover: false,
                    scored_points: 0,
                    scoring_team: None,
                }
            }
        }

        PenaltyKind::DefensivePassInterference => {
            // Spot foul + Automatic 1st Down (if in endzone, placed at opponent 1-yard line!)
            let new_los = primary.spot_offense_yard.clamp(old_los.min(99.0), 99.0);
            rules.snap_kind = SnapKind::Scrimmage;
            rules.down = 1;
            rules.line_of_scrimmage_yd = new_los;
            rules.first_down_line_yd = (new_los + 10.0).min(100.0);
            PlayResolution {
                headline: format!(
                    "PENALTY ({}): {} — AUTO 1ST DOWN AT {}",
                    primary.against.label(),
                    primary.kind.label(),
                    format_yard_line(new_los)
                ),
                yards_gained: new_los - old_los,
                first_down: true,
                turnover: false,
                scored_points: 0,
                scoring_team: None,
            }
        }

        PenaltyKind::RoughingThePasser => {
            // 15 yards tacked onto the end of a positive play (or previous spot) + Automatic 1st Down!
            let base_spot = match outcome {
                PlayOutcome::TackledAt { offense_yard }
                | PlayOutcome::SackedAt { offense_yard }
                | PlayOutcome::OutOfBoundsAt { offense_yard }
                    if offense_yard > old_los =>
                {
                    offense_yard.min(99.0)
                }
                _ => old_los,
            };
            let new_los = apply_yardage_with_half_distance(base_spot, 15.0);
            rules.snap_kind = SnapKind::Scrimmage;
            rules.down = 1;
            rules.line_of_scrimmage_yd = new_los;
            rules.first_down_line_yd = (new_los + 10.0).min(100.0);
            PlayResolution {
                headline: format!(
                    "PENALTY ({}): ROUGHING THE PASSER — 15 YDS & AUTO 1ST DOWN ({})",
                    primary.against.label(),
                    format_yard_line(new_los)
                ),
                yards_gained: new_los - old_los,
                first_down: true,
                turnover: false,
                scored_points: 0,
                scoring_team: None,
            }
        }

        PenaltyKind::Offsides => {
            let new_los = apply_yardage_with_half_distance(old_los, 5.0);
            rules.snap_kind = SnapKind::Scrimmage;
            rules.line_of_scrimmage_yd = new_los;
            let first_down = new_los >= rules.first_down_line_yd;
            if first_down {
                rules.down = 1;
                rules.first_down_line_yd = (new_los + 10.0).min(100.0);
            }
            PlayResolution {
                headline: format!(
                    "PENALTY ({}): OFFSIDES — +5 YDS{}",
                    primary.against.label(),
                    if first_down { " (1ST DOWN!)" } else { ", REPLAY DOWN" }
                ),
                yards_gained: new_los - old_los,
                first_down,
                turnover: false,
                scored_points: 0,
                scoring_team: None,
            }
        }

        PenaltyKind::OffensivePassInterference => {
            let new_los = apply_yardage_with_half_distance(old_los, -10.0);
            rules.snap_kind = SnapKind::Scrimmage;
            rules.line_of_scrimmage_yd = new_los;
            PlayResolution {
                headline: format!(
                    "PENALTY ({}): OFFENSIVE PASS INTERFERENCE — -10 YDS, REPLAY DOWN",
                    primary.against.label()
                ),
                yards_gained: new_los - old_los,
                first_down: false,
                turnover: false,
                scored_points: 0,
                scoring_team: None,
            }
        }

        PenaltyKind::IneligibleDownfield
        | PenaltyKind::FalseStart
        | PenaltyKind::DelayOfGame
        | PenaltyKind::IllegalMotion => {
            let new_los = apply_yardage_with_half_distance(old_los, -5.0);
            rules.snap_kind = SnapKind::Scrimmage;
            rules.line_of_scrimmage_yd = new_los;
            PlayResolution {
                headline: format!(
                    "PENALTY ({}): {} — -5 YDS, REPLAY DOWN",
                    primary.against.label(),
                    primary.kind.label()
                ),
                yards_gained: new_los - old_los,
                first_down: false,
                turnover: false,
                scored_points: 0,
                scoring_team: None,
            }
        }

        PenaltyKind::IllegalTouching => {
            let recv_spot = (100.0 - primary.spot_offense_yard).clamp(1.0, 99.0);
            rules.snap_kind = SnapKind::Scrimmage;
            rules.possession = defense;
            rules.down = 1;
            rules.line_of_scrimmage_yd = recv_spot;
            rules.first_down_line_yd = (recv_spot + 10.0).min(100.0);
            rules.clock.clock_running = false;
            PlayResolution {
                headline: format!(
                    "PENALTY ({}): ILLEGAL TOUCHING — {} BALL AT {}",
                    primary.against.label(),
                    defense.label(),
                    format_yard_line(recv_spot)
                ),
                yards_gained: 0.0,
                first_down: true,
                turnover: true,
                scored_points: 0,
                scoring_team: None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_forward_pass_is_flagged_with_loss_of_down() {
        let mut rules = GameRulesState::scrimmage_at(TeamSide::Home, 30.0);
        let cfg = RulebookConfig::default();
        let mut ledger = PlayLedger::default();
        ledger.reset_for_snap(&rules);

        // 1st forward pass behind LOS -> clean!
        let f1 = ledger.observe(
            &cfg,
            PlayEvent::PassThrown {
                thrower_team: TeamSide::Home,
                from_offense_yard: 26.0,
                is_forward: true,
                play_time: 1.0,
                world_pos: [0.0, 1.5, -20.0],
                ol_max_yard_past_los: 0.4,
            },
        );
        assert!(f1.is_empty());

        // 2nd forward pass behind LOS -> ILLEGAL FORWARD PASS!
        let f2 = ledger.observe(
            &cfg,
            PlayEvent::PassThrown {
                thrower_team: TeamSide::Home,
                from_offense_yard: 29.0,
                is_forward: true,
                play_time: 2.2,
                world_pos: [4.0, 1.5, -18.0],
                ol_max_yard_past_los: 0.5,
            },
        );
        assert_eq!(f2.len(), 1);
        assert_eq!(f2[0].kind, PenaltyKind::IllegalForwardPass);

        let res = apply_penalty_decision(
            &mut rules,
            PlayOutcome::TackledAt { offense_yard: 45.0 },
            &ledger.flags,
            true,
        );
        assert_eq!(rules.down, 2, "Illegal forward pass incurs loss of down");
        assert!((rules.line_of_scrimmage_yd - 24.0).abs() < 0.01);
        assert!(res.headline.contains("ILLEGAL FORWARD PASS"));
    }

    #[test]
    fn flea_flicker_backward_lateral_then_forward_pass_is_legal() {
        let rules = GameRulesState::scrimmage_at(TeamSide::Home, 40.0);
        let cfg = RulebookConfig::default();
        let mut ledger = PlayLedger::default();
        ledger.reset_for_snap(&rules);

        // Backward lateral to RB -> legal, does NOT increment forward_passes_thrown
        let f1 = ledger.observe(
            &cfg,
            PlayEvent::PassThrown {
                thrower_team: TeamSide::Home,
                from_offense_yard: 35.0,
                is_forward: false,
                play_time: 0.9,
                world_pos: [0.0, 1.2, -10.0],
                ol_max_yard_past_los: 0.2,
            },
        );
        assert!(f1.is_empty());
        assert_eq!(ledger.forward_passes_thrown, 0);

        // RB throws forward downfield -> 100% LEGAL!
        let f2 = ledger.observe(
            &cfg,
            PlayEvent::PassThrown {
                thrower_team: TeamSide::Home,
                from_offense_yard: 33.0,
                is_forward: true,
                play_time: 1.9,
                world_pos: [2.0, 1.4, -12.0],
                ol_max_yard_past_los: 0.5,
            },
        );
        assert!(f2.is_empty());
        assert_eq!(ledger.forward_passes_thrown, 1);
    }

    #[test]
    fn crossing_los_and_retreating_to_throw_is_illegal() {
        let rules = GameRulesState::scrimmage_at(TeamSide::Home, 35.0);
        let cfg = RulebookConfig::default();
        let mut ledger = PlayLedger::default();
        ledger.reset_for_snap(&rules);

        ledger.observe(
            &cfg,
            PlayEvent::BallPositionSample {
                offense_yard: 37.5,
                carrier_team: TeamSide::Home,
            },
        );
        assert!(ledger.ball_crossed_los);
        assert!(!ledger.can_legally_forward_pass(TeamSide::Home, 33.0));

        let flags = ledger.observe(
            &cfg,
            PlayEvent::PassThrown {
                thrower_team: TeamSide::Home,
                from_offense_yard: 33.0,
                is_forward: true,
                play_time: 2.5,
                world_pos: [0.0, 1.5, -15.0],
                ol_max_yard_past_los: 0.0,
            },
        );
        assert_eq!(flags.len(), 1);
        assert_eq!(flags[0].kind, PenaltyKind::PassBeyondLineOfScrimmage);
    }

    #[test]
    fn dpi_spots_ball_and_tipped_pass_cancels_interference() {
        let mut rules = GameRulesState::scrimmage_at(TeamSide::Home, 30.0);
        let cfg = RulebookConfig::default();
        let mut ledger = PlayLedger::default();
        ledger.reset_for_snap(&rules);

        ledger.observe(
            &cfg,
            PlayEvent::PassThrown {
                thrower_team: TeamSide::Home,
                from_offense_yard: 25.0,
                is_forward: true,
                play_time: 1.2,
                world_pos: [0.0, 1.5, -20.0],
                ol_max_yard_past_los: 0.0,
            },
        );

        // Tipped pass cancels DPI!
        let mut tipped_ledger = ledger.clone();
        tipped_ledger.observe(&cfg, PlayEvent::PassTipped);
        let no_dpi = tipped_ledger.observe(
            &cfg,
            PlayEvent::PlayerHardContact {
                hitter_team: TeamSide::Away,
                victim_team: TeamSide::Home,
                victim_is_qb: false,
                victim_is_eligible_receiver: true,
                victim_offense_yard: 55.0,
                play_time: 1.8,
                world_pos: [8.0, 1.0, 5.0],
            },
        );
        assert!(no_dpi.is_empty());

        // Untipped pass -> DPI at the 55-yd line + Auto 1st Down!
        let dpi = ledger.observe(
            &cfg,
            PlayEvent::PlayerHardContact {
                hitter_team: TeamSide::Away,
                victim_team: TeamSide::Home,
                victim_is_qb: false,
                victim_is_eligible_receiver: true,
                victim_offense_yard: 55.0,
                play_time: 1.8,
                world_pos: [8.0, 1.0, 5.0],
            },
        );
        assert_eq!(dpi.len(), 1);
        assert_eq!(dpi[0].kind, PenaltyKind::DefensivePassInterference);

        let res = apply_penalty_decision(&mut rules, PlayOutcome::IncompletePass, &ledger.flags, true);
        assert!(res.first_down);
        assert_eq!(rules.down, 1);
        assert!((rules.line_of_scrimmage_yd - 55.0).abs() < 0.01);
    }

    #[test]
    fn roughing_the_passer_respects_grace_window_and_adds_15_yards() {
        let mut rules = GameRulesState::scrimmage_at(TeamSide::Home, 40.0);
        let cfg = RulebookConfig::default();
        let mut ledger = PlayLedger::default();
        ledger.reset_for_snap(&rules);

        ledger.observe(
            &cfg,
            PlayEvent::PassThrown {
                thrower_team: TeamSide::Home,
                from_offense_yard: 34.0,
                is_forward: true,
                play_time: 1.5,
                world_pos: [0.0, 1.5, -14.0],
                ol_max_yard_past_los: 0.0,
            },
        );

        // Hit 0.3s after release -> within 0.62s grace window -> legal!
        let legal_hit = ledger.observe(
            &cfg,
            PlayEvent::PlayerHardContact {
                hitter_team: TeamSide::Away,
                victim_team: TeamSide::Home,
                victim_is_qb: true,
                victim_is_eligible_receiver: false,
                victim_offense_yard: 34.0,
                play_time: 1.8,
                world_pos: [0.0, 1.0, -14.0],
            },
        );
        assert!(legal_hit.is_empty());

        // Late hit 1.0s after release -> ROUGHING THE PASSER!
        let late_hit = ledger.observe(
            &cfg,
            PlayEvent::PlayerHardContact {
                hitter_team: TeamSide::Away,
                victim_team: TeamSide::Home,
                victim_is_qb: true,
                victim_is_eligible_receiver: false,
                victim_offense_yard: 34.0,
                play_time: 2.5,
                world_pos: [0.0, 1.0, -14.0],
            },
        );
        assert_eq!(late_hit.len(), 1);
        assert_eq!(late_hit[0].kind, PenaltyKind::RoughingThePasser);

        // Tacked onto end of a 12-yard completion (52 -> 67) + Auto 1st Down!
        apply_penalty_decision(
            &mut rules,
            PlayOutcome::TackledAt { offense_yard: 52.0 },
            &ledger.flags,
            true,
        );
        assert_eq!(rules.down, 1);
        assert!((rules.line_of_scrimmage_yd - 67.0).abs() < 0.01);
    }

    #[test]
    fn offsides_free_play_recommends_decline_on_td_and_half_distance_clamps() {
        let rules = GameRulesState::scrimmage_at(TeamSide::Home, 80.0);
        let cfg = RulebookConfig::default();
        let mut ledger = PlayLedger::default();
        ledger.reset_for_snap(&rules);

        let flags = ledger.observe(
            &cfg,
            PlayEvent::PreSnapNeutralZoneBreach {
                team: TeamSide::Away,
                world_pos: [2.0, 0.5, 27.0],
            },
        );
        assert_eq!(flags.len(), 1);
        assert_eq!(flags[0].kind, PenaltyKind::Offsides);

        // On a Free Play Touchdown, recommendation MUST be Decline (keep the TD)!
        match analyze_play_penalties(&rules, PlayOutcome::Touchdown, &ledger.flags) {
            PenaltyResolutionPlan::SingleSide {
                recommended_accept, ..
            } => assert!(!recommended_accept, "Should decline Offsides on a Touchdown!"),
            other => panic!("Expected SingleSide, got {other:?}"),
        }

        // Half-the-distance-to-the-goal check
        assert!((apply_yardage_with_half_distance(94.0, 15.0) - 97.0).abs() < 0.01);
        assert!((apply_yardage_with_half_distance(6.0, -5.0) - 3.0).abs() < 0.01);
    }

    #[test]
    fn offsetting_penalties_replay_the_down() {
        let mut rules = GameRulesState::scrimmage_at(TeamSide::Home, 50.0);
        let flags = vec![
            PenaltyFlag {
                kind: PenaltyKind::Offsides,
                against: TeamSide::Away,
                spot_offense_yard: 50.0,
                is_dead_ball: false,
                world_pos: [0.0; 3],
            },
            PenaltyFlag {
                kind: PenaltyKind::IllegalForwardPass,
                against: TeamSide::Home,
                spot_offense_yard: 48.0,
                is_dead_ball: false,
                world_pos: [0.0; 3],
            },
        ];
        assert!(matches!(
            analyze_play_penalties(&rules, PlayOutcome::IncompletePass, &flags),
            PenaltyResolutionPlan::Offsetting
        ));
        let res = apply_penalty_decision(&mut rules, PlayOutcome::IncompletePass, &flags, true);
        assert_eq!(rules.down, 1);
        assert!((rules.line_of_scrimmage_yd - 50.0).abs() < 0.01);
        assert!(res.headline.contains("OFFSETTING"));
    }

    #[test]
    fn offensive_spot_foul_in_own_endzone_awards_safety() {
        let mut rules = GameRulesState::scrimmage_at(TeamSide::Home, 3.0);
        let flags = vec![PenaltyFlag {
            kind: PenaltyKind::IllegalForwardPass,
            against: TeamSide::Home,
            spot_offense_yard: -2.0,
            is_dead_ball: false,
            world_pos: [0.0; 3],
        }];

        // Defense should ALWAYS be recommended to accept a safety!
        match analyze_play_penalties(&rules, PlayOutcome::IncompletePass, &flags) {
            PenaltyResolutionPlan::SingleSide {
                recommended_accept, ..
            } => assert!(recommended_accept, "Should accept end-zone spot foul for Safety!"),
            other => panic!("Expected SingleSide, got {other:?}"),
        }

        let res = apply_penalty_decision(&mut rules, PlayOutcome::IncompletePass, &flags, true);
        assert_eq!(res.scored_points, 2);
        assert_eq!(res.scoring_team, Some(TeamSide::Away));
        assert_eq!(rules.away_score, 2);
        assert_eq!(rules.snap_kind, SnapKind::Kickoff { from_yard: 20.0 });
        assert!(res.headline.contains("SAFETY"));
    }
}
