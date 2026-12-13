use crate::{format_yard_line, TeamSide};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GameLengthPreset {
    Quick,     // 2:00 quarters, 25s play clock
    Standard,  // 5:00 quarters, 30s play clock
    Realistic, // 15:00 quarters, 40s play clock
}

impl GameLengthPreset {
    pub const ALL: [GameLengthPreset; 3] = [
        GameLengthPreset::Quick,
        GameLengthPreset::Standard,
        GameLengthPreset::Realistic,
    ];

    pub fn label(self) -> &'static str {
        match self {
            GameLengthPreset::Quick => "QUICK (2:00 QTR)",
            GameLengthPreset::Standard => "STANDARD (5:00 QTR)",
            GameLengthPreset::Realistic => "REALISTIC (15:00 QTR)",
        }
    }

    pub fn quarter_secs(self) -> f32 {
        match self {
            GameLengthPreset::Quick => 120.0,
            GameLengthPreset::Standard => 300.0,
            GameLengthPreset::Realistic => 900.0,
        }
    }

    pub fn play_clock_secs(self) -> f32 {
        match self {
            GameLengthPreset::Quick => 25.0,
            GameLengthPreset::Standard => 30.0,
            GameLengthPreset::Realistic => 40.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindPreset {
    Calm,
    Breezy,
    Windy,
}

impl WindPreset {
    pub const ALL: [WindPreset; 3] = [WindPreset::Calm, WindPreset::Breezy, WindPreset::Windy];

    pub fn label(self) -> &'static str {
        match self {
            WindPreset::Calm => "CALM (0-2 MPH)",
            WindPreset::Breezy => "BREEZY (7 MPH)",
            WindPreset::Windy => "WINDY (15 MPH)",
        }
    }

    pub fn speed_mps(self) -> f32 {
        match self {
            WindPreset::Calm => 0.8,
            WindPreset::Breezy => 3.2,
            WindPreset::Windy => 6.8,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WeatherKind {
    Clear,
    PartlyCloudy,
    Overcast,
    Rain,
    Storm,
    Snow,
    Fog,
}

impl WeatherKind {
    pub const ALL: [WeatherKind; 7] = [
        WeatherKind::Clear,
        WeatherKind::PartlyCloudy,
        WeatherKind::Overcast,
        WeatherKind::Rain,
        WeatherKind::Storm,
        WeatherKind::Snow,
        WeatherKind::Fog,
    ];

    pub fn label(self) -> &'static str {
        match self {
            WeatherKind::Clear => "CLEAR",
            WeatherKind::PartlyCloudy => "PARTLY CLOUDY",
            WeatherKind::Overcast => "OVERCAST",
            WeatherKind::Rain => "RAIN",
            WeatherKind::Storm => "THUNDERSTORM",
            WeatherKind::Snow => "SNOW",
            WeatherKind::Fog => "FOG",
        }
    }

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|&w| w == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TimeOfDayPreset {
    Afternoon,
    GoldenHour,
    NightLights,
}

impl TimeOfDayPreset {
    pub const ALL: [TimeOfDayPreset; 3] = [
        TimeOfDayPreset::Afternoon,
        TimeOfDayPreset::GoldenHour,
        TimeOfDayPreset::NightLights,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TimeOfDayPreset::Afternoon => "AFTERNOON",
            TimeOfDayPreset::GoldenHour => "GOLDEN HOUR",
            TimeOfDayPreset::NightLights => "NIGHT LIGHTS",
        }
    }

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|&t| t == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OvertimeRuleMode {
    /// Regular season & default exhibition: tied games at the end of Q4 end in a tie.
    #[default]
    TiesAllowed,
    /// Playoffs / PGFL Championship Bowl (or optional exhibition OT): unlimited modified
    /// sudden-death overtime until a winner is decided.
    PlayoffOvertime,
}

impl OvertimeRuleMode {
    pub fn label(self) -> &'static str {
        match self {
            OvertimeRuleMode::TiesAllowed => "TIES ALLOWED",
            OvertimeRuleMode::PlayoffOvertime => "OVERTIME ON",
        }
    }

    pub fn next(self) -> Self {
        match self {
            OvertimeRuleMode::TiesAllowed => OvertimeRuleMode::PlayoffOvertime,
            OvertimeRuleMode::PlayoffOvertime => OvertimeRuleMode::TiesAllowed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OvertimePhase {
    /// Opening possession of overtime (both teams are guaranteed a possession unless opening safety).
    FirstPossession { opening_team: TeamSide },
    /// Second team's answering possession.
    SecondPossession { second_team: TeamSide },
    /// Both teams have possessed — next score wins immediately!
    SuddenDeath,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OvertimeState {
    pub period: u8,
    pub phase: OvertimePhase,
    pub kickoff_pending: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchConfig {
    pub length: GameLengthPreset,
    pub wind: WindPreset,
    pub weather: WeatherKind,
    pub time_of_day: TimeOfDayPreset,
    pub dynamic_weather: bool,
    pub rulebook: crate::RulebookConfig,
    pub opening_kicker: TeamSide,
    pub timeouts_per_half: u8,
    #[serde(default)]
    pub overtime_mode: OvertimeRuleMode,
}

impl Default for MatchConfig {
    fn default() -> Self {
        Self {
            length: GameLengthPreset::Quick,
            wind: WindPreset::Breezy,
            weather: WeatherKind::PartlyCloudy,
            time_of_day: TimeOfDayPreset::Afternoon,
            dynamic_weather: true,
            rulebook: crate::RulebookConfig::default(),
            opening_kicker: TeamSide::Home,
            timeouts_per_half: 3,
            overtime_mode: OvertimeRuleMode::TiesAllowed,
        }
    }
}

/// What kind of football play is currently queued or active.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum SnapKind {
    /// Kickoff by `possession` team from `from_yard` (35 standard, 20 safety free kick).
    Kickoff { from_yard: f32 },
    /// Standard 1st–4th down scrimmage play.
    Scrimmage,
    /// Post-touchdown decision: Kick PAT (+1) or Go For 2 (+2).
    ExtraPointChoice,
    /// PAT kick from opponent 15-yard line (33-yard attempt).
    ExtraPointKick,
    /// Single untimed play from opponent 2-yard line for 2 points.
    TwoPointConversion,
    /// Punt formation from current LOS.
    Punt,
    /// Field goal attempt from current LOS.
    FieldGoal,
    /// Halftime pause before Q3 kickoff.
    Halftime,
    /// End of regulation.
    GameOver,
}

impl SnapKind {
    pub fn is_kick_play(self) -> bool {
        matches!(
            self,
            SnapKind::Kickoff { .. }
                | SnapKind::Punt
                | SnapKind::FieldGoal
                | SnapKind::ExtraPointKick
        )
    }

    pub fn is_untimed(self) -> bool {
        matches!(
            self,
            SnapKind::ExtraPointChoice
                | SnapKind::ExtraPointKick
                | SnapKind::TwoPointConversion
                | SnapKind::Halftime
                | SnapKind::GameOver
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            SnapKind::Kickoff { .. } => "KICKOFF",
            SnapKind::Scrimmage => "SCRIMMAGE",
            SnapKind::ExtraPointChoice => "TRY CHOICE (PAT / 2PT)",
            SnapKind::ExtraPointKick => "EXTRA POINT (PAT)",
            SnapKind::TwoPointConversion => "2-PT CONVERSION",
            SnapKind::Punt => "PUNT",
            SnapKind::FieldGoal => "FIELD GOAL",
            SnapKind::Halftime => "HALFTIME",
            SnapKind::GameOver => "FINAL",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockEvent {
    None,
    TwoMinuteWarning,
    QuarterEnded(u8),
    HalftimeReached,
    OvertimeStarted(u8),
    GameEnded,
    PlayClockExpired,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchClock {
    pub quarter: u8,
    pub quarter_secs: f32,
    pub clock_running: bool,
    pub play_clock_secs: f32,
    pub home_timeouts: u8,
    pub away_timeouts: u8,
    pub two_minute_warning_h1_fired: bool,
    pub two_minute_warning_h2_fired: bool,
}

impl MatchClock {
    pub fn from_config(cfg: &MatchConfig) -> Self {
        Self {
            quarter: 1,
            quarter_secs: cfg.length.quarter_secs(),
            clock_running: false,
            play_clock_secs: cfg.length.play_clock_secs(),
            home_timeouts: cfg.timeouts_per_half,
            away_timeouts: cfg.timeouts_per_half,
            two_minute_warning_h1_fired: false,
            two_minute_warning_h2_fired: false,
        }
    }

    /// Official NFL Two-Minute Warning mark (2:00 for 5:00/15:00 quarters; 1:00 for Quick 2:00 quarters).
    pub fn two_minute_mark_secs(qtr_len_secs: f32) -> f32 {
        if qtr_len_secs > 150.0 {
            120.0
        } else {
            60.0
        }
    }

    /// NFL Rule 4-3-2: Out-of-bounds only keeps the clock stopped until the next snap inside
    /// the final 2:00 of Q2 or final 5:00 of Q4 (proportionally scaled for Quick/Standard quarters).
    pub fn is_late_half_stop_window(&self, qtr_len_secs: f32) -> bool {
        match self.quarter {
            2 => self.quarter_secs <= Self::two_minute_mark_secs(qtr_len_secs),
            4 => {
                let q4_window = (qtr_len_secs * 0.60).min(300.0);
                self.quarter_secs <= q4_window
            }
            q if q >= 5 => self.quarter_secs <= Self::two_minute_mark_secs(qtr_len_secs),
            _ => false,
        }
    }

    pub fn format_game_clock(&self) -> String {
        let total = self.quarter_secs.ceil().max(0.0) as u32;
        let mins = total / 60;
        let secs = total % 60;
        if self.quarter == 5 {
            format!("OT {:02}:{:02}", mins, secs)
        } else if self.quarter > 5 {
            format!("{}OT {:02}:{:02}", self.quarter - 4, mins, secs)
        } else {
            format!("Q{} {:02}:{:02}", self.quarter, mins, secs)
        }
    }

    pub fn format_play_clock(&self) -> String {
        let secs = self.play_clock_secs.ceil().max(0.0) as u32;
        format!(":{secs:02}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlayOutcome {
    TackledAt { offense_yard: f32 },
    /// Quarterback tackled at or behind the line of scrimmage before throwing or handing off.
    SackedAt { offense_yard: f32 },
    OutOfBoundsAt { offense_yard: f32 },
    IncompletePass,
    Touchdown,
    Safety,
    /// Rare safety committed by the defense/return team in their own end zone (awards +2 to `possession` team).
    ReturnSafety,
    InterceptionAt { offense_yard: f32 },
    DefensiveTouchdown,
    FumbleRecoveredAt { recovering_team: TeamSide, offense_yard: f32 },
    /// Loose fumble or backward pass that went out of bounds, with NFL Rule 3-17-1 / 8-7-3 impetus tracking.
    FumbleOutOfBounds {
        last_team: TeamSide,
        impetus_team: TeamSide,
        offense_yard: f32,
    },
    Touchback,
    /// Receiving team downed during kickoff/punt return at their own offense-relative yard line.
    KickReturnDownAt { receiving_offense_yard: f32 },
    /// Receiving team signaled fair catch and cleanly fielded a punt/kickoff.
    FairCatchAt { receiving_offense_yard: f32 },
    /// Onside kick recovered by either team, tracking whether it traveled >=10 yards or was touched by receivers.
    OnsideKickRecovered {
        recovering_team: TeamSide,
        offense_yard: f32,
        touched_by_receiving: bool,
    },
    KickReturnTouchdown,
    /// Intentional QB spike to stop the clock immediately after the snap.
    QbSpike,
    /// Victory formation kneel-down losing 1 yard while keeping the game clock running.
    VictoryKneel { offense_yard: f32 },
    FieldGoalGood,
    FieldGoalMissed,
    ExtraPointGood,
    ExtraPointMissed,
    TwoPointGood,
    TwoPointFailed,
    DelayOfGame,
}

#[derive(Debug, Clone)]
pub struct PlayResolution {
    pub headline: String,
    pub yards_gained: f32,
    pub first_down: bool,
    pub turnover: bool,
    pub scored_points: u32,
    pub scoring_team: Option<TeamSide>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameRulesState {
    pub config: MatchConfig,
    pub snap_kind: SnapKind,
    /// On scrimmage/PAT/FG/Punt/Kickoff, `possession` is the team snapping/kicking the ball.
    pub possession: TeamSide,
    pub down: u8,
    /// Offense-relative yard line (`0.0` = own goal line, `100.0` = opponent goal line).
    pub line_of_scrimmage_yd: f32,
    /// Offense-relative yard line needed for a first down (clamped to `100.0` for Goal-to-Go).
    pub first_down_line_yd: f32,
    pub home_score: u32,
    pub away_score: u32,
    pub clock: MatchClock,
    #[serde(default)]
    pub overtime: Option<OvertimeState>,
    #[serde(default)]
    pub kickoff_is_onside: bool,
}

impl Default for GameRulesState {
    fn default() -> Self {
        Self::new()
    }
}

impl GameRulesState {
    pub fn new() -> Self {
        Self::from_config(MatchConfig::default())
    }

    /// Start a regulation match from the opening kickoff.
    pub fn from_config(config: MatchConfig) -> Self {
        let clock = MatchClock::from_config(&config);
        let kicker = config.opening_kicker;
        Self {
            config,
            snap_kind: SnapKind::Kickoff { from_yard: 35.0 },
            possession: kicker,
            down: 1,
            line_of_scrimmage_yd: 35.0,
            first_down_line_yd: 45.0,
            home_score: 0,
            away_score: 0,
            clock,
            overtime: None,
            kickoff_is_onside: false,
        }
    }

    pub fn is_overtime(&self) -> bool {
        self.overtime.is_some() || self.clock.quarter >= 5
    }

    pub fn toggle_onside_kick(&mut self) -> bool {
        if matches!(self.snap_kind, SnapKind::Kickoff { .. }) {
            self.kickoff_is_onside = !self.kickoff_is_onside;
            true
        } else {
            false
        }
    }

    /// Convenience constructor starting directly on 1st & 10 scrimmage (handy for unit tests).
    pub fn scrimmage_at(possession: TeamSide, yard: f32) -> Self {
        let mut s = Self::new();
        s.snap_kind = SnapKind::Scrimmage;
        s.possession = possession;
        s.down = 1;
        s.line_of_scrimmage_yd = yard;
        s.first_down_line_yd = (yard + 10.0).min(100.0);
        s
    }

    pub fn yards_to_go(&self) -> f32 {
        (self.first_down_line_yd - self.line_of_scrimmage_yd).max(0.0)
    }

    pub fn down_and_distance_label(&self) -> String {
        match self.snap_kind {
            SnapKind::Kickoff { .. } => "KICKOFF".to_string(),
            SnapKind::ExtraPointChoice => "TRY CHOICE".to_string(),
            SnapKind::ExtraPointKick => "PAT (1 PT)".to_string(),
            SnapKind::TwoPointConversion => "2-PT TRY".to_string(),
            SnapKind::Halftime => "HALFTIME".to_string(),
            SnapKind::GameOver => "FINAL".to_string(),
            SnapKind::Punt | SnapKind::FieldGoal | SnapKind::Scrimmage => {
                let down_str = match self.down {
                    1 => "1ST",
                    2 => "2ND",
                    3 => "3RD",
                    _ => "4TH",
                };
                if self.first_down_line_yd >= 100.0 {
                    format!("{down_str} & GOAL")
                } else {
                    let ytg = self.yards_to_go().round().max(1.0) as i32;
                    format!("{down_str} & {ytg}")
                }
            }
        }
    }

    pub fn yard_line_label(&self) -> String {
        format_yard_line(self.line_of_scrimmage_yd)
    }

    pub fn timeouts_for(&self, team: TeamSide) -> u8 {
        match team {
            TeamSide::Home => self.clock.home_timeouts,
            TeamSide::Away => self.clock.away_timeouts,
        }
    }

    pub fn call_timeout(&mut self, team: TeamSide) -> bool {
        let rem = match team {
            TeamSide::Home => &mut self.clock.home_timeouts,
            TeamSide::Away => &mut self.clock.away_timeouts,
        };
        if *rem == 0 {
            return false;
        }
        *rem -= 1;
        self.clock.clock_running = false;
        self.clock.play_clock_secs = self.config.length.play_clock_secs();
        true
    }

    /// Select Extra Point Kick (+1) after a touchdown.
    pub fn choose_extra_point_kick(&mut self) {
        if self.snap_kind == SnapKind::ExtraPointChoice {
            self.snap_kind = SnapKind::ExtraPointKick;
            self.down = 1;
            self.line_of_scrimmage_yd = 85.0; // Opponent 15-yard line
            self.first_down_line_yd = 100.0;
            self.clock.clock_running = false;
            self.clock.play_clock_secs = 25.0;
        }
    }

    /// Select Two-Point Conversion (+2) after a touchdown.
    pub fn choose_two_point_conversion(&mut self) {
        if self.snap_kind == SnapKind::ExtraPointChoice {
            self.snap_kind = SnapKind::TwoPointConversion;
            self.down = 1;
            self.line_of_scrimmage_yd = 98.0; // Opponent 2-yard line
            self.first_down_line_yd = 100.0;
            self.clock.clock_running = false;
            self.clock.play_clock_secs = 25.0;
        }
    }

    /// Resume after Halftime with Q3 opening kickoff (opposite of Q1 opening kicker).
    pub fn start_second_half(&mut self) {
        if self.snap_kind == SnapKind::Halftime {
            self.clock.quarter = 3;
            self.clock.quarter_secs = self.config.length.quarter_secs();
            self.clock.clock_running = false;
            self.clock.home_timeouts = self.config.timeouts_per_half;
            self.clock.away_timeouts = self.config.timeouts_per_half;
            self.clock.play_clock_secs = self.config.length.play_clock_secs();
            self.possession = self.config.opening_kicker.opponent();
            self.snap_kind = SnapKind::Kickoff { from_yard: 35.0 };
            self.line_of_scrimmage_yd = 35.0;
            self.down = 1;
        }
    }

    /// Tick game clock and pre-snap play clock according to NFL Rule 4.
    /// - `is_live_clock`: true during live play EXCEPT while a kickoff is airborne (`KickInFlight`).
    /// - `is_presnap`: true during PreSnap (ticks the play clock).
    pub fn tick_clocks(&mut self, dt: f32, is_live_clock: bool, is_presnap: bool) -> ClockEvent {
        if self.snap_kind.is_untimed() {
            return ClockEvent::None;
        }

        // Play clock ticks pre-snap on scrimmage/punt/FG plays
        if is_presnap && !matches!(self.snap_kind, SnapKind::Kickoff { .. }) {
            self.clock.play_clock_secs -= dt;
            if self.clock.play_clock_secs <= 0.0 {
                self.clock.play_clock_secs = 25.0;
                return ClockEvent::PlayClockExpired;
            }
        }

        // Game clock ticks when live (with ball touched on kickoffs) OR running between plays (PlayDead & PreSnap!)
        if is_live_clock || self.clock.clock_running {
            let prev_secs = self.clock.quarter_secs;
            self.clock.quarter_secs = (self.clock.quarter_secs - dt).max(0.0);

            // NFL Rule 4-3-5: Automatic Two-Minute Warning in Q2 & Q4 when crossing the mark between plays
            let mark = MatchClock::two_minute_mark_secs(self.config.length.quarter_secs());
            if !is_live_clock && prev_secs > mark && self.clock.quarter_secs <= mark {
                if self.clock.quarter == 2 && !self.clock.two_minute_warning_h1_fired {
                    self.clock.two_minute_warning_h1_fired = true;
                    self.clock.quarter_secs = mark;
                    self.clock.clock_running = false;
                    self.clock.play_clock_secs = 25.0;
                    return ClockEvent::TwoMinuteWarning;
                } else if self.clock.quarter == 4 && !self.clock.two_minute_warning_h2_fired {
                    self.clock.two_minute_warning_h2_fired = true;
                    self.clock.quarter_secs = mark;
                    self.clock.clock_running = false;
                    self.clock.play_clock_secs = 25.0;
                    return ClockEvent::TwoMinuteWarning;
                }
            }

            if self.clock.quarter_secs <= 0.0 && !is_live_clock {
                return self.advance_quarter();
            }
        }

        ClockEvent::None
    }

    /// Check end-of-quarter OR Two-Minute Warning when a live play finishes.
    pub fn check_quarter_expiration_after_play(&mut self) -> ClockEvent {
        if self.snap_kind.is_untimed() {
            return ClockEvent::None;
        }
        if self.clock.quarter_secs <= 0.0 {
            return self.advance_quarter();
        }
        let mark = MatchClock::two_minute_mark_secs(self.config.length.quarter_secs());
        if self.clock.quarter == 2
            && !self.clock.two_minute_warning_h1_fired
            && self.clock.quarter_secs <= mark
        {
            self.clock.two_minute_warning_h1_fired = true;
            self.clock.clock_running = false;
            self.clock.play_clock_secs = 25.0;
            return ClockEvent::TwoMinuteWarning;
        }
        if self.clock.quarter == 4
            && !self.clock.two_minute_warning_h2_fired
            && self.clock.quarter_secs <= mark
        {
            self.clock.two_minute_warning_h2_fired = true;
            self.clock.clock_running = false;
            self.clock.play_clock_secs = 25.0;
            return ClockEvent::TwoMinuteWarning;
        }
        ClockEvent::None
    }

    fn advance_quarter(&mut self) -> ClockEvent {
        self.clock.clock_running = false;
        match self.clock.quarter {
            1 => {
                self.clock.quarter = 2;
                self.clock.quarter_secs = self.config.length.quarter_secs();
                self.clock.play_clock_secs = self.config.length.play_clock_secs();
                ClockEvent::QuarterEnded(1)
            }
            2 => {
                self.snap_kind = SnapKind::Halftime;
                ClockEvent::HalftimeReached
            }
            3 => {
                self.clock.quarter = 4;
                self.clock.quarter_secs = self.config.length.quarter_secs();
                self.clock.play_clock_secs = self.config.length.play_clock_secs();
                ClockEvent::QuarterEnded(3)
            }
            4 => {
                if self.home_score == self.away_score
                    && self.config.overtime_mode == OvertimeRuleMode::PlayoffOvertime
                {
                    let opening_kicker = self.config.opening_kicker;
                    let opening_team = opening_kicker.opponent();
                    self.clock.quarter = 5;
                    self.clock.quarter_secs = self.config.length.quarter_secs().min(600.0);
                    self.clock.play_clock_secs = self.config.length.play_clock_secs();
                    self.clock.home_timeouts = 2;
                    self.clock.away_timeouts = 2;
                    self.overtime = Some(OvertimeState {
                        period: 1,
                        phase: OvertimePhase::FirstPossession { opening_team },
                        kickoff_pending: true,
                    });
                    self.setup_kickoff(opening_kicker, 35.0);
                    ClockEvent::OvertimeStarted(1)
                } else {
                    self.snap_kind = SnapKind::GameOver;
                    ClockEvent::GameEnded
                }
            }
            _ => {
                // Playoff OT period expired: end only if someone leads AND both teams have possessed
                // (or in SuddenDeath). Otherwise roll into the next OT period preserving field state!
                let can_end_now = self.home_score != self.away_score
                    && matches!(
                        self.overtime.map(|ot| ot.phase),
                        Some(OvertimePhase::SuddenDeath) | None
                    );
                if can_end_now || self.config.overtime_mode == OvertimeRuleMode::TiesAllowed {
                    self.snap_kind = SnapKind::GameOver;
                    ClockEvent::GameEnded
                } else {
                    let next_period = self.overtime.map_or(2, |ot| ot.period.saturating_add(1));
                    if let Some(ot) = self.overtime.as_mut() {
                        ot.period = next_period;
                    }
                    self.clock.quarter = 4u8.saturating_add(next_period);
                    self.clock.quarter_secs = self.config.length.quarter_secs().min(600.0);
                    self.clock.play_clock_secs = self.config.length.play_clock_secs();
                    ClockEvent::OvertimeStarted(next_period)
                }
            }
        }
    }

    fn add_points(&mut self, team: TeamSide, pts: u32) {
        match team {
            TeamSide::Home => self.home_score += pts,
            TeamSide::Away => self.away_score += pts,
        }
    }

    fn set_scrimmage(&mut self, possession: TeamSide, yard: f32) {
        let clamped = yard.clamp(1.0, 99.0);
        self.snap_kind = SnapKind::Scrimmage;
        self.possession = possession;
        self.down = 1;
        self.line_of_scrimmage_yd = clamped;
        self.first_down_line_yd = (clamped + 10.0).min(100.0);
        self.clock.play_clock_secs = self.config.length.play_clock_secs();
        self.kickoff_is_onside = false;
    }

    fn setup_kickoff(&mut self, kicking_team: TeamSide, from_yard: f32) {
        self.snap_kind = SnapKind::Kickoff { from_yard };
        self.possession = kicking_team;
        self.down = 1;
        self.line_of_scrimmage_yd = from_yard;
        self.first_down_line_yd = from_yard + 10.0;
        self.clock.clock_running = false;
        self.clock.play_clock_secs = 25.0;
        self.kickoff_is_onside = false;
    }

    fn score_for(&self, team: TeamSide) -> u32 {
        match team {
            TeamSide::Home => self.home_score,
            TeamSide::Away => self.away_score,
        }
    }

    /// Evaluates NFL Playoff modified sudden-death overtime transitions after a play resolves.
    fn apply_overtime_post_play(
        &mut self,
        prev_snap: SnapKind,
        prev_possession: TeamSide,
        res: &mut PlayResolution,
    ) {
        let Some(mut ot) = self.overtime else {
            return;
        };

        let leader = if self.home_score > self.away_score {
            Some(TeamSide::Home)
        } else if self.away_score > self.home_score {
            Some(TeamSide::Away)
        } else {
            None
        };

        // Kickoff just completed — mark kickoff_pending false once a team establishes scrimmage
        if matches!(prev_snap, SnapKind::Kickoff { .. }) {
            ot.kickoff_pending = false;
            match ot.phase {
                OvertimePhase::FirstPossession { ref mut opening_team } => {
                    // Onside recovery by kicking team makes kicking team the opening possession team
                    if self.snap_kind == SnapKind::Scrimmage {
                        *opening_team = self.possession;
                    }
                    // Opening kickoff returned for TD goes to PAT/2PT, then SecondPossession
                }
                OvertimePhase::SecondPossession { second_team } => {
                    if self.snap_kind == SnapKind::Scrimmage && self.possession != second_team {
                        // Kicking team recovered an onside kick on second possession
                        if leader.is_some() {
                            self.finish_overtime_walkoff(leader.unwrap(), res);
                            self.overtime = Some(ot);
                            return;
                        }
                        ot.phase = OvertimePhase::SuddenDeath;
                    } else if res.scored_points > 0 && leader == Some(second_team) {
                        // Walk-off kick return TD by second team!
                        self.finish_overtime_walkoff(second_team, res);
                        self.overtime = Some(ot);
                        return;
                    }
                }
                OvertimePhase::SuddenDeath => {
                    if let Some(win_team) = leader {
                        self.finish_overtime_walkoff(win_team, res);
                        self.overtime = Some(ot);
                        return;
                    }
                }
            }
            self.overtime = Some(ot);
            return;
        }

        // Handle post-PAT / 2PT completion in Overtime
        if matches!(
            prev_snap,
            SnapKind::ExtraPointKick | SnapKind::TwoPointConversion
        ) {
            match ot.phase {
                OvertimePhase::FirstPossession { opening_team } => {
                    ot.phase = OvertimePhase::SecondPossession {
                        second_team: opening_team.opponent(),
                    };
                    ot.kickoff_pending = true;
                }
                OvertimePhase::SecondPossession { .. } | OvertimePhase::SuddenDeath => {
                    if let Some(win_team) = leader {
                        self.finish_overtime_walkoff(win_team, res);
                    } else {
                        ot.phase = OvertimePhase::SuddenDeath;
                        ot.kickoff_pending = true;
                    }
                }
            }
            self.overtime = Some(ot);
            return;
        }

        // Standard scrimmage / punt / FG play in Overtime
        match ot.phase {
            OvertimePhase::FirstPossession { opening_team } => {
                let defense = opening_team.opponent();
                // Defense scored (Safety or Defensive TD) -> opening team had their possession, walk-off!
                if res.scoring_team == Some(defense) {
                    self.finish_overtime_walkoff(defense, res);
                } else if res.scoring_team == Some(opening_team) {
                    if self.snap_kind == SnapKind::ExtraPointChoice {
                        // Stay in FirstPossession until PAT/2PT finishes
                    } else {
                        // Field goal good -> opponent gets matching possession
                        ot.phase = OvertimePhase::SecondPossession {
                            second_team: defense,
                        };
                        ot.kickoff_pending = true;
                    }
                } else if self.possession != prev_possession {
                    // Opening team punted, turned over, missed FG, or turned over on downs
                    ot.phase = OvertimePhase::SecondPossession {
                        second_team: defense,
                    };
                    ot.kickoff_pending = false;
                }
            }
            OvertimePhase::SecondPossession { second_team } => {
                let first_team = second_team.opponent();
                if res.scoring_team == Some(first_team) {
                    // First team scored on defense (safety or pick-6) -> immediate walk-off!
                    self.finish_overtime_walkoff(first_team, res);
                } else if res.scoring_team == Some(second_team) {
                    if leader == Some(second_team) {
                        // Second team took the lead (TD when tied or down 3, or FG when tied) -> walk-off!
                        self.finish_overtime_walkoff(second_team, res);
                    } else if self.snap_kind == SnapKind::ExtraPointChoice {
                        // Second team scored TD to pull within 1 or tie -> let them kick PAT or go for 2!
                    } else if self.score_for(second_team) == self.score_for(first_team) {
                        // Field goal tied the game -> Sudden Death!
                        ot.phase = OvertimePhase::SuddenDeath;
                        ot.kickoff_pending = true;
                    } else {
                        // Still trailing after scoring (e.g., kicked FG down 7) -> game over!
                        self.finish_overtime_walkoff(first_team, res);
                    }
                } else if self.possession != prev_possession {
                    // Second team failed to score and lost possession
                    if let Some(win_team) = leader {
                        self.finish_overtime_walkoff(win_team, res);
                    } else {
                        ot.phase = OvertimePhase::SuddenDeath;
                    }
                }
            }
            OvertimePhase::SuddenDeath => {
                if let Some(win_team) = leader {
                    self.finish_overtime_walkoff(win_team, res);
                }
            }
        }

        self.overtime = Some(ot);
    }

    fn finish_overtime_walkoff(&mut self, winner: TeamSide, res: &mut PlayResolution) {
        self.snap_kind = SnapKind::GameOver;
        self.clock.clock_running = false;
        res.headline = format!("{} — {} WINS IN OVERTIME!", res.headline, winner.label());
    }

    /// Resolves a safety against `penalized_team`: awards +2 to the opponent and sets up
    /// a safety free kick by `penalized_team` from their own 20-yard line (NFL Rule 11-5).
    fn resolve_safety(&mut self, penalized_team: TeamSide) -> PlayResolution {
        let scoring_team = penalized_team.opponent();
        let old_los = self.line_of_scrimmage_yd;
        self.add_points(scoring_team, 2);
        self.setup_kickoff(penalized_team, 20.0); // Safety free kick from own 20!
        PlayResolution {
            headline: format!("SAFETY! {} +2 — FREE KICK FROM 20", scoring_team.label()),
            yards_gained: if penalized_team == self.possession {
                -old_los
            } else {
                0.0
            },
            first_down: false,
            turnover: true,
            scored_points: 2,
            scoring_team: Some(scoring_team),
        }
    }

    /// Resolve a completed play and advance down/distance/possession/score/snap_kind.
    pub fn resolve_play(&mut self, outcome: PlayOutcome) -> PlayResolution {
        let prev_snap = self.snap_kind;
        let prev_possession = self.possession;
        let mut res = self.resolve_play_inner(outcome);
        self.apply_overtime_post_play(prev_snap, prev_possession, &mut res);
        res
    }

    fn resolve_play_inner(&mut self, outcome: PlayOutcome) -> PlayResolution {
        let old_los = self.line_of_scrimmage_yd;
        let offense = self.possession;
        let defense = offense.opponent();
        let prev_snap = self.snap_kind;

        // Handle Two-Point Conversion outcomes cleanly before general scrimmage rules (NFL Rule 11-3-2)
        if prev_snap == SnapKind::TwoPointConversion {
            let converted = matches!(outcome, PlayOutcome::Touchdown | PlayOutcome::TwoPointGood)
                || matches!(
                    outcome,
                    PlayOutcome::TackledAt { offense_yard }
                        | PlayOutcome::OutOfBoundsAt { offense_yard }
                        if offense_yard >= 100.0
                )
                || matches!(
                    outcome,
                    PlayOutcome::FumbleRecoveredAt {
                        recovering_team,
                        offense_yard,
                    } if recovering_team == offense && offense_yard >= 100.0
                );
            let defense_return_two = matches!(outcome, PlayOutcome::DefensiveTouchdown)
                || matches!(
                    outcome,
                    PlayOutcome::FumbleRecoveredAt {
                        recovering_team,
                        offense_yard,
                    } if recovering_team == defense && offense_yard <= 0.0
                );
            let offense_safety_on_try = matches!(outcome, PlayOutcome::Safety)
                || matches!(
                    outcome,
                    PlayOutcome::TackledAt { offense_yard }
                        | PlayOutcome::SackedAt { offense_yard }
                        | PlayOutcome::OutOfBoundsAt { offense_yard }
                        if offense_yard <= 0.0
                )
                || matches!(
                    outcome,
                    PlayOutcome::FumbleOutOfBounds {
                        impetus_team,
                        offense_yard,
                        ..
                    } if impetus_team == offense && offense_yard <= 0.0
                )
                || matches!(
                    outcome,
                    PlayOutcome::FumbleRecoveredAt {
                        recovering_team,
                        offense_yard,
                    } if recovering_team == offense && offense_yard <= 0.0
                );
            let defense_safety_on_try = matches!(outcome, PlayOutcome::ReturnSafety)
                || matches!(
                    outcome,
                    PlayOutcome::FumbleOutOfBounds {
                        last_team,
                        impetus_team,
                        offense_yard,
                    } if last_team == defense && impetus_team == defense && offense_yard >= 100.0
                );

            self.setup_kickoff(offense, 35.0);
            if converted {
                self.add_points(offense, 2);
                return PlayResolution {
                    headline: format!("2-PT CONVERSION GOOD! {} +2", offense.label()),
                    yards_gained: 2.0,
                    first_down: false,
                    turnover: false,
                    scored_points: 2,
                    scoring_team: Some(offense),
                };
            } else if defense_return_two {
                self.add_points(defense, 2);
                return PlayResolution {
                    headline: format!("DEFENSIVE 2-PT RETURN! {} +2", defense.label()),
                    yards_gained: 0.0,
                    first_down: false,
                    turnover: true,
                    scored_points: 2,
                    scoring_team: Some(defense),
                };
            } else if offense_safety_on_try {
                // NFL Rule 11-3-2(c): Safety on a Try awards 1 point to the defense!
                self.add_points(defense, 1);
                return PlayResolution {
                    headline: format!("1-POINT SAFETY ON TRY! {} +1", defense.label()),
                    yards_gained: 0.0,
                    first_down: false,
                    turnover: true,
                    scored_points: 1,
                    scoring_team: Some(defense),
                };
            } else if defense_safety_on_try {
                self.add_points(offense, 1);
                return PlayResolution {
                    headline: format!("1-POINT SAFETY ON TRY! {} +1", offense.label()),
                    yards_gained: 0.0,
                    first_down: false,
                    turnover: false,
                    scored_points: 1,
                    scoring_team: Some(offense),
                };
            } else {
                let headline = if matches!(outcome, PlayOutcome::SackedAt { .. }) {
                    "2-PT CONVERSION FAILED! (SACKED)".to_string()
                } else {
                    "2-PT CONVERSION FAILED!".to_string()
                };
                return PlayResolution {
                    headline,
                    yards_gained: 0.0,
                    first_down: false,
                    turnover: false,
                    scored_points: 0,
                    scoring_team: None,
                };
            }
        }

        // Reset play clock on every resolved play
        self.clock.play_clock_secs = self.config.length.play_clock_secs();

        match outcome {
            PlayOutcome::Touchdown => {
                self.add_points(offense, 6);
                let yards_gained = 100.0 - old_los;
                self.snap_kind = SnapKind::ExtraPointChoice;
                self.possession = offense;
                self.clock.clock_running = false;
                PlayResolution {
                    headline: format!("TOUCHDOWN {}! (+6) — CHOOSE PAT OR 2-PT", offense.label()),
                    yards_gained,
                    first_down: true,
                    turnover: false,
                    scored_points: 6,
                    scoring_team: Some(offense),
                }
            }
            PlayOutcome::DefensiveTouchdown => {
                self.add_points(defense, 6);
                self.snap_kind = SnapKind::ExtraPointChoice;
                self.possession = defense;
                self.clock.clock_running = false;
                PlayResolution {
                    headline: format!("DEFENSIVE TOUCHDOWN {}! (+6)", defense.label()),
                    yards_gained: 0.0,
                    first_down: false,
                    turnover: true,
                    scored_points: 6,
                    scoring_team: Some(defense),
                }
            }
            PlayOutcome::KickReturnTouchdown => {
                self.add_points(defense, 6);
                self.snap_kind = SnapKind::ExtraPointChoice;
                self.possession = defense;
                self.clock.clock_running = false;
                PlayResolution {
                    headline: format!("RETURN TOUCHDOWN {}! (+6)", defense.label()),
                    yards_gained: 0.0,
                    first_down: true,
                    turnover: true,
                    scored_points: 6,
                    scoring_team: Some(defense),
                }
            }
            PlayOutcome::ExtraPointGood => {
                self.add_points(offense, 1);
                self.setup_kickoff(offense, 35.0);
                PlayResolution {
                    headline: format!("EXTRA POINT IS GOOD! {} +1", offense.label()),
                    yards_gained: 0.0,
                    first_down: false,
                    turnover: false,
                    scored_points: 1,
                    scoring_team: Some(offense),
                }
            }
            PlayOutcome::ExtraPointMissed => {
                self.setup_kickoff(offense, 35.0);
                PlayResolution {
                    headline: "EXTRA POINT NO GOOD!".to_string(),
                    yards_gained: 0.0,
                    first_down: false,
                    turnover: false,
                    scored_points: 0,
                    scoring_team: None,
                }
            }
            PlayOutcome::TwoPointGood => {
                self.add_points(offense, 2);
                self.setup_kickoff(offense, 35.0);
                PlayResolution {
                    headline: format!("2-PT CONVERSION GOOD! {} +2", offense.label()),
                    yards_gained: 2.0,
                    first_down: false,
                    turnover: false,
                    scored_points: 2,
                    scoring_team: Some(offense),
                }
            }
            PlayOutcome::TwoPointFailed => {
                self.setup_kickoff(offense, 35.0);
                PlayResolution {
                    headline: "2-PT CONVERSION FAILED!".to_string(),
                    yards_gained: 0.0,
                    first_down: false,
                    turnover: false,
                    scored_points: 0,
                    scoring_team: None,
                }
            }
            PlayOutcome::FieldGoalGood => {
                self.add_points(offense, 3);
                self.setup_kickoff(offense, 35.0);
                PlayResolution {
                    headline: format!("FIELD GOAL IS GOOD! {} +3", offense.label()),
                    yards_gained: 0.0,
                    first_down: false,
                    turnover: false,
                    scored_points: 3,
                    scoring_team: Some(offense),
                }
            }
            PlayOutcome::FieldGoalMissed => {
                // Missed FG: defense takes over at spot of kick (7 yd behind LOS), minimum own 20
                let kick_spot_from_offense = (old_los - 7.0).clamp(1.0, 99.0);
                let new_def_yard = (100.0 - kick_spot_from_offense).clamp(20.0, 99.0);
                self.clock.clock_running = false;
                self.set_scrimmage(defense, new_def_yard);
                PlayResolution {
                    headline: format!("FIELD GOAL NO GOOD! {} BALL", defense.label()),
                    yards_gained: 0.0,
                    first_down: false,
                    turnover: true,
                    scored_points: 0,
                    scoring_team: None,
                }
            }
            PlayOutcome::Safety => self.resolve_safety(offense),
            PlayOutcome::ReturnSafety => self.resolve_safety(defense),
            PlayOutcome::Touchback => {
                let spot = match prev_snap {
                    SnapKind::Kickoff { .. } => 25.0,
                    _ => 20.0,
                };
                self.clock.clock_running = false;
                self.set_scrimmage(defense, spot);
                PlayResolution {
                    headline: format!("TOUCHBACK — {} 1ST & 10 AT OWN {}", defense.label(), spot as i32),
                    yards_gained: 0.0,
                    first_down: true,
                    turnover: true,
                    scored_points: 0,
                    scoring_team: None,
                }
            }
            PlayOutcome::KickReturnDownAt {
                receiving_offense_yard,
            } => {
                let spot = receiving_offense_yard.clamp(1.0, 99.0);
                self.clock.clock_running = false;
                self.set_scrimmage(defense, spot);
                PlayResolution {
                    headline: format!(
                        "{} RETURN TO {}",
                        defense.label(),
                        format_yard_line(spot)
                    ),
                    yards_gained: 0.0,
                    first_down: true,
                    turnover: true,
                    scored_points: 0,
                    scoring_team: None,
                }
            }
            PlayOutcome::FairCatchAt {
                receiving_offense_yard,
            } => {
                let spot = receiving_offense_yard.clamp(1.0, 99.0);
                self.clock.clock_running = false;
                self.set_scrimmage(defense, spot);
                PlayResolution {
                    headline: format!(
                        "FAIR CATCH — {} 1ST & 10 AT {}",
                        defense.label(),
                        format_yard_line(spot)
                    ),
                    yards_gained: 0.0,
                    first_down: true,
                    turnover: true,
                    scored_points: 0,
                    scoring_team: None,
                }
            }
            PlayOutcome::OnsideKickRecovered {
                recovering_team,
                offense_yard,
                touched_by_receiving,
            } => {
                let kick_from = match prev_snap {
                    SnapKind::Kickoff { from_yard } => from_yard,
                    _ => old_los,
                };
                self.clock.clock_running = false;
                if recovering_team == offense {
                    let traveled_ten = offense_yard >= kick_from + 10.0;
                    if traveled_ten || touched_by_receiving {
                        let spot = offense_yard.clamp(1.0, 99.0);
                        self.set_scrimmage(offense, spot);
                        PlayResolution {
                            headline: format!(
                                "ONSIDE KICK RECOVERED BY {} AT {}!",
                                offense.label(),
                                format_yard_line(spot)
                            ),
                            yards_gained: spot - kick_from,
                            first_down: true,
                            turnover: false,
                            scored_points: 0,
                            scoring_team: None,
                        }
                    } else {
                        // NFL Rule 6-1-6: Illegal touching of short kickoff (<10 yds) -> receiving ball at spot!
                        let recv_spot = (100.0 - offense_yard).clamp(1.0, 99.0);
                        self.set_scrimmage(defense, recv_spot);
                        PlayResolution {
                            headline: format!(
                                "ILLEGAL TOUCHING (SHORT OF 10 YDS) — {} BALL AT {}",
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
                } else {
                    let recv_spot = (100.0 - offense_yard).clamp(1.0, 99.0);
                    self.set_scrimmage(defense, recv_spot);
                    PlayResolution {
                        headline: format!(
                            "ONSIDE KICK RECOVERED BY {} AT {}!",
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
            PlayOutcome::QbSpike => {
                self.clock.clock_running = false;
                self.advance_down(old_los, "QB SPIKE (CLOCK STOPPED)")
            }
            PlayOutcome::VictoryKneel { offense_yard } => {
                let spot = offense_yard.clamp(1.0, 99.0);
                self.clock.clock_running = true;
                self.advance_down(spot, "QB KNEEL")
            }
            PlayOutcome::InterceptionAt { offense_yard } => {
                let new_offense_yd = if offense_yard >= 100.0 {
                    20.0
                } else {
                    (100.0 - offense_yard).clamp(1.0, 99.0)
                };
                self.clock.clock_running = false;
                self.set_scrimmage(defense, new_offense_yd);
                PlayResolution {
                    headline: format!("INTERCEPTED BY {}!", defense.label()),
                    yards_gained: 0.0,
                    first_down: false,
                    turnover: true,
                    scored_points: 0,
                    scoring_team: None,
                }
            }
            PlayOutcome::FumbleRecoveredAt {
                recovering_team,
                offense_yard,
            } => {
                if recovering_team == offense {
                    if offense_yard >= 100.0 {
                        return self.resolve_play_inner(PlayOutcome::Touchdown);
                    }
                    if offense_yard <= 0.0 {
                        return self.resolve_safety(offense);
                    }
                    if prev_snap.is_kick_play() {
                        self.clock.clock_running = false;
                        self.set_scrimmage(offense, offense_yard.clamp(1.0, 99.0));
                        return PlayResolution {
                            headline: format!("MUFFED KICK! RECOVERED BY {}!", offense.label()),
                            yards_gained: 0.0,
                            first_down: true,
                            turnover: true,
                            scored_points: 0,
                            scoring_team: None,
                        };
                    }
                    self.clock.clock_running = true;
                    self.advance_down(offense_yard, "FUMBLE RECOVERED BY OFFENSE")
                } else {
                    if offense_yard <= 0.0 {
                        return self.resolve_play_inner(PlayOutcome::DefensiveTouchdown);
                    }
                    if offense_yard >= 100.0 {
                        return self.resolve_play_inner(PlayOutcome::Touchback);
                    }
                    let new_yd = (100.0 - offense_yard).clamp(1.0, 99.0);
                    self.clock.clock_running = false;
                    self.set_scrimmage(defense, new_yd);
                    PlayResolution {
                        headline: format!("FUMBLE! RECOVERED BY {}!", defense.label()),
                        yards_gained: 0.0,
                        first_down: false,
                        turnover: true,
                        scored_points: 0,
                        scoring_team: None,
                    }
                }
            }
            PlayOutcome::FumbleOutOfBounds {
                last_team,
                impetus_team,
                offense_yard,
            } => {
                // NFL Rule 8-7-3 & Rule 11-5-1: Loose fumble / backward pass out of bounds in an end zone
                if offense_yard <= 0.0 {
                    // Own end zone of `offense`: offense impetus = Safety; defense impetus = Touchback for offense!
                    if impetus_team == offense {
                        return self.resolve_safety(offense);
                    }
                    self.clock.clock_running = false;
                    self.set_scrimmage(offense, 20.0);
                    return PlayResolution {
                        headline: format!(
                            "TOUCHBACK (DEFENSIVE IMPETUS) — {} 1ST & 10 AT OWN 20",
                            offense.label()
                        ),
                        yards_gained: 20.0 - old_los,
                        first_down: true,
                        turnover: false,
                        scored_points: 0,
                        scoring_team: None,
                    };
                }
                if offense_yard >= 100.0 {
                    // Opponent's end zone (defense's own end zone):
                    // - Offense fumbled forward through opponent end zone -> Touchback (defense ball at own 20)
                    // - Defense carried/fumbled backward out of their own end zone with defense impetus -> Safety!
                    if last_team == defense && impetus_team == defense {
                        return self.resolve_safety(defense);
                    }
                    return self.resolve_play_inner(PlayOutcome::Touchback);
                }

                // Field of play OOB: follow NFL Rule 4-3-2 OOB clock rule
                let qtr_len = self.config.length.quarter_secs();
                self.clock.clock_running = !self.clock.is_late_half_stop_window(qtr_len);
                if last_team == offense {
                    self.advance_down(offense_yard, "FUMBLE OUT OF BOUNDS")
                } else {
                    let new_yd = (100.0 - offense_yard).clamp(1.0, 99.0);
                    self.clock.clock_running = false;
                    self.set_scrimmage(defense, new_yd);
                    PlayResolution {
                        headline: format!(
                            "LOOSE BALL OUT OF BOUNDS — {} BALL AT {}",
                            defense.label(),
                            format_yard_line(new_yd)
                        ),
                        yards_gained: 0.0,
                        first_down: true,
                        turnover: true,
                        scored_points: 0,
                        scoring_team: None,
                    }
                }
            }
            PlayOutcome::DelayOfGame => {
                let penalized = (old_los - 5.0).max(1.0);
                self.line_of_scrimmage_yd = penalized;
                self.clock.clock_running = false;
                self.snap_kind = SnapKind::Scrimmage;
                PlayResolution {
                    headline: "PENALTY: DELAY OF GAME (-5 YDS)".to_string(),
                    yards_gained: penalized - old_los,
                    first_down: false,
                    turnover: false,
                    scored_points: 0,
                    scoring_team: None,
                }
            }
            PlayOutcome::IncompletePass => {
                self.clock.clock_running = false;
                self.advance_down(old_los, "INCOMPLETE PASS")
            }
            PlayOutcome::TackledAt { offense_yard } => {
                if offense_yard >= 100.0 {
                    return self.resolve_play_inner(PlayOutcome::Touchdown);
                }
                if offense_yard <= 0.0 {
                    return self.resolve_play_inner(PlayOutcome::Safety);
                }
                self.clock.clock_running = true;
                self.advance_down(offense_yard, "TACKLED")
            }
            PlayOutcome::SackedAt { offense_yard } => {
                if offense_yard <= 0.0 {
                    let mut res = self.resolve_play_inner(PlayOutcome::Safety);
                    res.headline = format!("SACKED IN THE END ZONE — {}", res.headline);
                    return res;
                }
                self.clock.clock_running = true;
                self.advance_down(offense_yard, "SACKED!")
            }
            PlayOutcome::OutOfBoundsAt { offense_yard } => {
                if offense_yard >= 100.0 {
                    return self.resolve_play_inner(PlayOutcome::Touchdown);
                }
                if offense_yard <= 0.0 {
                    return self.resolve_play_inner(PlayOutcome::Safety);
                }
                // NFL Rule 4-3-2: Outside final 2:00 of Q2 and final 5:00 of Q4, OOB restarts the clock on ready-for-play!
                let qtr_len = self.config.length.quarter_secs();
                self.clock.clock_running = !self.clock.is_late_half_stop_window(qtr_len);
                self.advance_down(offense_yard, "OUT OF BOUNDS")
            }
        }
    }

    fn advance_down(&mut self, new_yard: f32, tag: &str) -> PlayResolution {
        let old_los = self.line_of_scrimmage_yd;
        let spot = new_yard.clamp(1.0, 99.0);
        let yards_gained = spot - old_los;
        let gain_rounded = yards_gained.round() as i32;
        let gain_text = if gain_rounded > 0 {
            format!("+{gain_rounded} YDS")
        } else if gain_rounded < 0 {
            format!("{gain_rounded} YDS")
        } else {
            "NO GAIN".to_string()
        };

        self.snap_kind = SnapKind::Scrimmage;

        if spot >= self.first_down_line_yd {
            self.down = 1;
            self.line_of_scrimmage_yd = spot;
            self.first_down_line_yd = (spot + 10.0).min(100.0);
            PlayResolution {
                headline: format!("{tag} ({gain_text}) — FIRST DOWN!"),
                yards_gained,
                first_down: true,
                turnover: false,
                scored_points: 0,
                scoring_team: None,
            }
        } else if self.down >= 4 {
            let new_offense_yd = 100.0 - spot;
            self.clock.clock_running = false;
            self.set_scrimmage(self.possession.opponent(), new_offense_yd);
            let headline = if tag == "SACKED!" {
                format!("SACKED! ({gain_text}) — TURNOVER ON DOWNS!")
            } else {
                format!("TURNOVER ON DOWNS! ({gain_text})")
            };
            PlayResolution {
                headline,
                yards_gained,
                first_down: false,
                turnover: true,
                scored_points: 0,
                scoring_team: None,
            }
        } else {
            self.down += 1;
            self.line_of_scrimmage_yd = spot;
            PlayResolution {
                headline: format!("{tag} ({gain_text})"),
                yards_gained,
                first_down: false,
                turnover: false,
                scored_points: 0,
                scoring_team: None,
            }
        }
    }
}

/// Classifies a defensive/return carrier downed or stepping out of bounds inside their OWN end zone
/// under NFL Rule 11-5-1 & Exception 2 (Momentum Exception):
/// - Never exited own end zone after gaining possession -> `Touchback`
/// - Gained possession between own goal line and own 5-yard line and momentum carried them in ->
///   ball spotted at the spot of catch/interception (no safety!)
/// - Voluntarily retreated back into own end zone (from >= own 5 or after exiting end zone) -> `ReturnSafety`
pub fn classify_return_endzone_down(
    gain_own_yard: Option<f32>,
    exited_own_endzone: bool,
    is_kick_return: bool,
) -> PlayOutcome {
    if !exited_own_endzone {
        return PlayOutcome::Touchback;
    }
    if let Some(gy) = gain_own_yard {
        if gy > 0.0 && gy < 5.0 {
            return if is_kick_return {
                PlayOutcome::KickReturnDownAt {
                    receiving_offense_yard: gy.clamp(1.0, 99.0),
                }
            } else {
                PlayOutcome::InterceptionAt {
                    offense_yard: (100.0 - gy).clamp(1.0, 99.0),
                }
            };
        }
    }
    PlayOutcome::ReturnSafety
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_kickoff_touchback_and_first_down_flow() {
        let mut rules = GameRulesState::from_config(MatchConfig {
            opening_kicker: TeamSide::Home,
            ..Default::default()
        });
        assert_eq!(rules.snap_kind, SnapKind::Kickoff { from_yard: 35.0 });
        assert_eq!(rules.possession, TeamSide::Home);

        rules.resolve_play(PlayOutcome::Touchback);
        assert_eq!(rules.snap_kind, SnapKind::Scrimmage);
        assert_eq!(rules.possession, TeamSide::Away);
        assert_eq!(rules.line_of_scrimmage_yd, 25.0);
        assert_eq!(rules.down_and_distance_label(), "1ST & 10");

        let r1 = rules.resolve_play(PlayOutcome::TackledAt { offense_yard: 37.0 });
        assert!(r1.first_down);
        assert_eq!(rules.down, 1);
        assert!(rules.clock.clock_running);

        // Incomplete stops clock
        rules.resolve_play(PlayOutcome::IncompletePass);
        assert!(!rules.clock.clock_running);
        assert_eq!(rules.down, 2);
    }

    #[test]
    fn nfl_rule4_oob_clock_and_two_minute_warning() {
        let cfg = MatchConfig {
            length: GameLengthPreset::Realistic, // 15:00 quarters -> exact NFL 2:00 Q2 / 5:00 Q4!
            ..Default::default()
        };
        let mut rules = GameRulesState::from_config(cfg);
        rules.snap_kind = SnapKind::Scrimmage;
        rules.possession = TeamSide::Home;
        rules.line_of_scrimmage_yd = 30.0;
        rules.first_down_line_yd = 40.0;

        // Q1 Out of Bounds -> clock restarts on ready-for-play (keeps running!)
        rules.resolve_play(PlayOutcome::OutOfBoundsAt { offense_yard: 38.0 });
        assert!(
            rules.clock.clock_running,
            "Q1 OOB must keep clock running on ready-for-play under NFL Rule 4"
        );

        // Q2 at 1:45 (inside final 2:00!) -> Out of Bounds STOPS clock until next snap!
        rules.clock.quarter = 2;
        rules.clock.quarter_secs = 105.0;
        rules.resolve_play(PlayOutcome::OutOfBoundsAt { offense_yard: 45.0 });
        assert!(
            !rules.clock.clock_running,
            "Q2 inside 2:00 OOB must keep clock stopped until next snap"
        );

        // Q4 at 6:00 (outside final 5:00) -> OOB keeps clock running
        rules.clock.quarter = 4;
        rules.clock.quarter_secs = 360.0;
        rules.resolve_play(PlayOutcome::OutOfBoundsAt { offense_yard: 52.0 });
        assert!(rules.clock.clock_running);

        // Q4 at 4:30 (inside final 5:00!) -> OOB stops clock until next snap!
        rules.clock.quarter_secs = 270.0;
        rules.resolve_play(PlayOutcome::OutOfBoundsAt { offense_yard: 58.0 });
        assert!(!rules.clock.clock_running);

        // Q4 crossing 2:00 between plays triggers automatic Two-Minute Warning!
        rules.clock.quarter_secs = 121.0;
        rules.clock.clock_running = true;
        let ev = rules.tick_clocks(2.0, false, true);
        assert_eq!(ev, ClockEvent::TwoMinuteWarning);
        assert!(!rules.clock.clock_running);
        assert!((rules.clock.quarter_secs - 120.0).abs() < 0.01);
        assert!((rules.clock.play_clock_secs - 25.0).abs() < 0.01);
    }

    #[test]
    fn nfl_rule4_kickoff_airborne_burns_zero_clock() {
        let mut rules = GameRulesState::from_config(MatchConfig::default());
        let start_secs = rules.clock.quarter_secs;
        // Kickoff flying through air: is_live_clock = false, clock_running = false -> 0.0s elapsed!
        rules.tick_clocks(3.5, false, false);
        assert!((rules.clock.quarter_secs - start_secs).abs() < 0.001);
        // Once returner catches ball in field of play: is_live_clock = true -> ticks normally!
        rules.tick_clocks(2.0, true, false);
        assert!((rules.clock.quarter_secs - (start_secs - 2.0)).abs() < 0.001);
    }

    #[test]
    fn td_pat_and_two_point_conversion_flow() {
        let mut rules = GameRulesState::scrimmage_at(TeamSide::Home, 80.0);
        let td = rules.resolve_play(PlayOutcome::Touchdown);
        assert_eq!(td.scored_points, 6);
        assert_eq!(rules.home_score, 6);
        assert_eq!(rules.snap_kind, SnapKind::ExtraPointChoice);

        rules.choose_extra_point_kick();
        assert_eq!(rules.snap_kind, SnapKind::ExtraPointKick);
        assert_eq!(rules.line_of_scrimmage_yd, 85.0);

        let pat = rules.resolve_play(PlayOutcome::ExtraPointGood);
        assert_eq!(pat.scored_points, 1);
        assert_eq!(rules.home_score, 7);
        assert_eq!(rules.snap_kind, SnapKind::Kickoff { from_yard: 35.0 });

        // Test 2-point conversion path
        let mut rules2 = GameRulesState::scrimmage_at(TeamSide::Away, 90.0);
        rules2.resolve_play(PlayOutcome::Touchdown);
        rules2.choose_two_point_conversion();
        assert_eq!(rules2.snap_kind, SnapKind::TwoPointConversion);
        assert_eq!(rules2.line_of_scrimmage_yd, 98.0);
        let conv = rules2.resolve_play(PlayOutcome::TackledAt { offense_yard: 101.0 });
        assert_eq!(conv.scored_points, 2);
        assert_eq!(rules2.away_score, 8);
        assert_eq!(rules2.snap_kind, SnapKind::Kickoff { from_yard: 35.0 });
    }

    #[test]
    fn field_goal_punt_safety_and_clock_halftime() {
        let mut rules = GameRulesState::scrimmage_at(TeamSide::Home, 75.0);
        rules.snap_kind = SnapKind::FieldGoal;
        let fg = rules.resolve_play(PlayOutcome::FieldGoalGood);
        assert_eq!(fg.scored_points, 3);
        assert_eq!(rules.home_score, 3);
        assert_eq!(rules.snap_kind, SnapKind::Kickoff { from_yard: 35.0 });

        // Missed FG from opp 30 (los=70 -> kick spot 63 -> defense takes over at 37)
        let mut rules_miss = GameRulesState::scrimmage_at(TeamSide::Home, 70.0);
        rules_miss.snap_kind = SnapKind::FieldGoal;
        rules_miss.resolve_play(PlayOutcome::FieldGoalMissed);
        assert_eq!(rules_miss.possession, TeamSide::Away);
        assert_eq!(rules_miss.line_of_scrimmage_yd, 37.0);

        // Safety awards 2 pts and sets up free kick from own 20
        let mut rules_saf = GameRulesState::scrimmage_at(TeamSide::Home, 4.0);
        let saf = rules_saf.resolve_play(PlayOutcome::TackledAt { offense_yard: -2.0 });
        assert_eq!(saf.scored_points, 2);
        assert_eq!(rules_saf.away_score, 2);
        assert_eq!(rules_saf.snap_kind, SnapKind::Kickoff { from_yard: 20.0 });
        assert_eq!(rules_saf.possession, TeamSide::Home);

        // Clock Q1 -> Q2 -> Halftime -> Q3 flip -> Q4 -> GameOver
        let mut c = GameRulesState::scrimmage_at(TeamSide::Home, 25.0);
        c.clock.clock_running = true;
        assert_eq!(c.tick_clocks(125.0, false, false), ClockEvent::QuarterEnded(1));
        assert_eq!(c.clock.quarter, 2);
        c.clock.clock_running = true;
        assert_eq!(c.tick_clocks(65.0, false, false), ClockEvent::TwoMinuteWarning);
        assert!(!c.clock.clock_running);
        c.clock.clock_running = true;
        assert_eq!(c.tick_clocks(65.0, false, false), ClockEvent::HalftimeReached);
        assert_eq!(c.snap_kind, SnapKind::Halftime);
        c.start_second_half();
        assert_eq!(c.clock.quarter, 3);
        assert_eq!(c.possession, TeamSide::Away); // flipped from opening kicker Home!
        assert_eq!(c.snap_kind, SnapKind::Kickoff { from_yard: 35.0 });
    }

    #[test]
    fn nfl_safety_backward_pass_fumble_impetus_and_touchbacks() {
        // 1. QB throws backward pass or fumbles OOB out of own end zone (offensive impetus) -> SAFETY!
        let mut r1 = GameRulesState::scrimmage_at(TeamSide::Home, 5.0);
        let res1 = r1.resolve_play(PlayOutcome::FumbleOutOfBounds {
            last_team: TeamSide::Home,
            impetus_team: TeamSide::Home,
            offense_yard: -8.0,
        });
        assert_eq!(res1.scored_points, 2);
        assert_eq!(res1.scoring_team, Some(TeamSide::Away));
        assert_eq!(r1.away_score, 2);
        assert_eq!(r1.snap_kind, SnapKind::Kickoff { from_yard: 20.0 });
        assert_eq!(r1.possession, TeamSide::Home);
        assert!(!r1.clock.clock_running);

        // 2. Defensive impetus (e.g. defender bats/deflects loose ball into offense end zone & OOB) -> Touchback for offense!
        let mut r2 = GameRulesState::scrimmage_at(TeamSide::Home, 5.0);
        let res2 = r2.resolve_play(PlayOutcome::FumbleOutOfBounds {
            last_team: TeamSide::Home,
            impetus_team: TeamSide::Away,
            offense_yard: -4.0,
        });
        assert_eq!(res2.scored_points, 0);
        assert_eq!(r2.away_score, 0);
        assert_eq!(r2.possession, TeamSide::Home);
        assert_eq!(r2.line_of_scrimmage_yd, 20.0);
        assert_eq!(r2.down, 1);

        // 3. Offense fumbles forward out of bounds through opponent's end zone -> Touchback (defense ball at own 20)!
        let mut r3 = GameRulesState::scrimmage_at(TeamSide::Home, 96.0);
        let res3 = r3.resolve_play(PlayOutcome::FumbleOutOfBounds {
            last_team: TeamSide::Home,
            impetus_team: TeamSide::Home,
            offense_yard: 103.0,
        });
        assert_eq!(res3.scored_points, 0);
        assert!(res3.turnover);
        assert_eq!(r3.possession, TeamSide::Away);
        assert_eq!(r3.line_of_scrimmage_yd, 20.0);

        // 4. Offense recovers fumble downed in own end zone -> Safety; Defense recovers in offense end zone -> Def TD!
        let mut r4 = GameRulesState::scrimmage_at(TeamSide::Home, 3.0);
        let res4 = r4.resolve_play(PlayOutcome::FumbleRecoveredAt {
            recovering_team: TeamSide::Home,
            offense_yard: -2.0,
        });
        assert_eq!(res4.scored_points, 2);
        assert_eq!(r4.away_score, 2);

        let mut r5 = GameRulesState::scrimmage_at(TeamSide::Home, 3.0);
        let res5 = r5.resolve_play(PlayOutcome::FumbleRecoveredAt {
            recovering_team: TeamSide::Away,
            offense_yard: -2.0,
        });
        assert_eq!(res5.scored_points, 6);
        assert_eq!(r5.away_score, 6);
        assert_eq!(r5.snap_kind, SnapKind::ExtraPointChoice);
    }

    #[test]
    fn nfl_momentum_exception_return_safety_and_one_point_try_safety() {
        // Caught in own end zone and never left -> Touchback
        assert_eq!(
            classify_return_endzone_down(Some(-3.0), false, true),
            PlayOutcome::Touchback
        );
        // Momentum exception: intercepted at own 3-yd line, carried into own end zone -> spotted at own 3 (offense_yard 97)!
        assert_eq!(
            classify_return_endzone_down(Some(3.0), true, false),
            PlayOutcome::InterceptionAt { offense_yard: 97.0 }
        );
        // Voluntarily retreated from own 8-yd line into own end zone -> ReturnSafety!
        assert_eq!(
            classify_return_endzone_down(Some(8.0), true, true),
            PlayOutcome::ReturnSafety
        );
        // Caught in own end zone, ran OUT, then retreated back in -> ReturnSafety!
        assert_eq!(
            classify_return_endzone_down(Some(-2.0), true, true),
            PlayOutcome::ReturnSafety
        );

        // ReturnSafety awards +2 to `possession` team and makes defense free-kick from own 20
        let mut r_ret = GameRulesState::scrimmage_at(TeamSide::Home, 50.0);
        let res_ret = r_ret.resolve_play(PlayOutcome::ReturnSafety);
        assert_eq!(res_ret.scored_points, 2);
        assert_eq!(r_ret.home_score, 2);
        assert_eq!(r_ret.possession, TeamSide::Away);
        assert_eq!(r_ret.snap_kind, SnapKind::Kickoff { from_yard: 20.0 });

        // 2-Point Try safety awards 1 point to defense and keeps normal kickoff from 35 (NFL Rule 11-3-2(c))
        let mut r_try = GameRulesState::scrimmage_at(TeamSide::Home, 98.0);
        r_try.snap_kind = SnapKind::TwoPointConversion;
        let res_try = r_try.resolve_play(PlayOutcome::FumbleOutOfBounds {
            last_team: TeamSide::Home,
            impetus_team: TeamSide::Home,
            offense_yard: -2.0,
        });
        assert_eq!(res_try.scored_points, 1);
        assert_eq!(res_try.scoring_team, Some(TeamSide::Away));
        assert_eq!(r_try.away_score, 1);
        assert_eq!(r_try.snap_kind, SnapKind::Kickoff { from_yard: 35.0 });
        assert_eq!(r_try.possession, TeamSide::Home);
    }

    #[test]
    fn regular_season_ties_allowed_and_playoff_overtime_rules() {
        // 1. Default TiesAllowed: Q4 expires tied -> GameOver tie!
        let mut reg = GameRulesState::from_config(MatchConfig {
            overtime_mode: OvertimeRuleMode::TiesAllowed,
            ..Default::default()
        });
        reg.snap_kind = SnapKind::Scrimmage;
        reg.home_score = 17;
        reg.away_score = 17;
        reg.clock.quarter = 4;
        reg.clock.quarter_secs = 0.0;
        assert_eq!(reg.check_quarter_expiration_after_play(), ClockEvent::GameEnded);
        assert_eq!(reg.snap_kind, SnapKind::GameOver);
        assert!(!reg.is_overtime());

        // 2. PlayoffOvertime: Q4 expires tied -> OT Period 1 kickoff!
        let mut po = GameRulesState::from_config(MatchConfig {
            overtime_mode: OvertimeRuleMode::PlayoffOvertime,
            opening_kicker: TeamSide::Home,
            ..Default::default()
        });
        po.snap_kind = SnapKind::Scrimmage;
        po.home_score = 21;
        po.away_score = 21;
        po.clock.quarter = 4;
        po.clock.quarter_secs = 0.0;
        assert_eq!(
            po.check_quarter_expiration_after_play(),
            ClockEvent::OvertimeStarted(1)
        );
        assert!(po.is_overtime());
        assert_eq!(po.clock.quarter, 5);
        assert!(po.clock.format_game_clock().starts_with("OT "));
        assert_eq!(po.snap_kind, SnapKind::Kickoff { from_yard: 35.0 });

        // Away receives opening OT kickoff and kicks a FG -> Home gets matching SecondPossession!
        po.resolve_play(PlayOutcome::Touchback);
        assert_eq!(po.possession, TeamSide::Away);
        po.resolve_play(PlayOutcome::FieldGoalGood);
        assert_eq!(po.away_score, 24);
        assert_ne!(po.snap_kind, SnapKind::GameOver);
        assert_eq!(
            po.overtime.unwrap().phase,
            OvertimePhase::SecondPossession {
                second_team: TeamSide::Home
            }
        );

        // Home receives kickoff and scores a walk-off TD -> GameOver immediately!
        po.resolve_play(PlayOutcome::Touchback);
        assert_eq!(po.possession, TeamSide::Home);
        let walkoff = po.resolve_play(PlayOutcome::Touchdown);
        assert_eq!(po.home_score, 27);
        assert_eq!(po.snap_kind, SnapKind::GameOver);
        assert!(walkoff.headline.contains("OVERTIME"));

        // 3. Tied OT period rolls into 2OT!
        let mut ot2 = GameRulesState::from_config(MatchConfig {
            overtime_mode: OvertimeRuleMode::PlayoffOvertime,
            ..Default::default()
        });
        ot2.snap_kind = SnapKind::Scrimmage;
        ot2.clock.quarter = 4;
        ot2.clock.quarter_secs = 0.0;
        ot2.check_quarter_expiration_after_play();
        ot2.resolve_play(PlayOutcome::Touchback);
        ot2.clock.quarter_secs = 0.0;
        assert_eq!(
            ot2.check_quarter_expiration_after_play(),
            ClockEvent::OvertimeStarted(2)
        );
        assert_eq!(ot2.clock.quarter, 6);
        assert!(ot2.clock.format_game_clock().starts_with("2OT "));
    }

    #[test]
    fn onside_kick_fair_catch_spike_and_kneel_rules() {
        // Onside kick >=10 yards recovered by kicking team -> retains possession!
        let mut r = GameRulesState::from_config(MatchConfig::default());
        assert!(r.toggle_onside_kick());
        assert!(r.kickoff_is_onside);
        let ok = r.resolve_play(PlayOutcome::OnsideKickRecovered {
            recovering_team: TeamSide::Home,
            offense_yard: 47.0,
            touched_by_receiving: false,
        });
        assert!(!ok.turnover);
        assert_eq!(r.possession, TeamSide::Home);
        assert_eq!(r.line_of_scrimmage_yd, 47.0);
        assert!(!r.kickoff_is_onside);

        // Onside kick <10 yards touched by kicking team -> Illegal touching, receiving ball!
        let mut r_bad = GameRulesState::from_config(MatchConfig::default());
        let bad = r_bad.resolve_play(PlayOutcome::OnsideKickRecovered {
            recovering_team: TeamSide::Home,
            offense_yard: 42.0,
            touched_by_receiving: false,
        });
        assert!(bad.turnover);
        assert_eq!(r_bad.possession, TeamSide::Away);
        assert_eq!(r_bad.line_of_scrimmage_yd, 58.0);

        // Fair catch spots ball cleanly and stops clock
        let mut r_fc = GameRulesState::from_config(MatchConfig::default());
        r_fc.resolve_play(PlayOutcome::FairCatchAt {
            receiving_offense_yard: 31.0,
        });
        assert_eq!(r_fc.possession, TeamSide::Away);
        assert_eq!(r_fc.line_of_scrimmage_yd, 31.0);
        assert!(!r_fc.clock.clock_running);

        // QB Spike stops clock at same LOS; Victory Kneel keeps clock running and loses 1 yard
        let mut r_clk = GameRulesState::scrimmage_at(TeamSide::Home, 40.0);
        r_clk.clock.clock_running = true;
        r_clk.resolve_play(PlayOutcome::QbSpike);
        assert!(!r_clk.clock.clock_running);
        assert_eq!(r_clk.down, 2);
        assert_eq!(r_clk.line_of_scrimmage_yd, 40.0);

        r_clk.resolve_play(PlayOutcome::VictoryKneel { offense_yard: 39.0 });
        assert!(r_clk.clock.clock_running);
        assert_eq!(r_clk.down, 3);
        assert_eq!(r_clk.line_of_scrimmage_yd, 39.0);
    }

    #[test]
    fn sack_outcomes_call_out_sacks_on_scrimmage_fourth_down_and_safety() {
        // 1st-down sack calls out SACKED! with negative yards and keeps clock running
        let mut r = GameRulesState::scrimmage_at(TeamSide::Home, 35.0);
        let res = r.resolve_play(PlayOutcome::SackedAt { offense_yard: 28.0 });
        assert_eq!(res.headline, "SACKED! (-7 YDS)");
        assert_eq!(r.down, 2);
        assert_eq!(r.line_of_scrimmage_yd, 28.0);
        assert!(r.clock.clock_running);

        // 4th-down sack calls out BOTH the sack and turnover on downs
        r.down = 4;
        let tod = r.resolve_play(PlayOutcome::SackedAt { offense_yard: 22.0 });
        assert!(tod.turnover);
        assert_eq!(tod.headline, "SACKED! (-6 YDS) — TURNOVER ON DOWNS!");

        // End-zone sack calls out sack + awards safety (+2 to defense)
        let mut r_ez = GameRulesState::scrimmage_at(TeamSide::Home, 4.0);
        let saf = r_ez.resolve_play(PlayOutcome::SackedAt { offense_yard: -2.0 });
        assert!(saf.headline.starts_with("SACKED IN THE END ZONE — SAFETY!"));
        assert_eq!(saf.scored_points, 2);
        assert_eq!(saf.scoring_team, Some(TeamSide::Away));
    }
}
