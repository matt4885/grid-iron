use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    LeagueLibrary, MatchConfig, MatchStats, OvertimeRuleMode, PlayerBoxStats, Position,
    TeamDefinition, TeamSide,
};

/// Lightweight deterministic xorshift64 PRNG so `gridiron-core` stays dependency-free and reproducible.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct SeasonRng {
    state: u64,
}

impl SeasonRng {
    pub fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed },
        }
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.state = x;
        x
    }

    pub fn next_f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) / ((1u32 << 24) as f32)
    }

    pub fn range_u32(&mut self, lo: u32, hi_inclusive: u32) -> u32 {
        if hi_inclusive <= lo {
            return lo;
        }
        let span = (hi_inclusive - lo) as u64 + 1;
        lo + (self.next_u64() % span) as u32
    }

    pub fn range_i32(&mut self, lo: i32, hi_inclusive: i32) -> i32 {
        if hi_inclusive <= lo {
            return lo;
        }
        let span = (hi_inclusive as i64 - lo as i64 + 1) as u64;
        (lo as i64 + (self.next_u64() % span) as i64) as i32
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SeasonPhase {
    RegularSeason,
    PlayoffsWildCard,
    PlayoffsSemifinals,
    ChampionshipBowl,
    Complete,
}

impl SeasonPhase {
    pub fn label(self) -> &'static str {
        match self {
            SeasonPhase::RegularSeason => "REGULAR SEASON",
            SeasonPhase::PlayoffsWildCard => "PLAYOFFS — WILD CARD",
            SeasonPhase::PlayoffsSemifinals => "PLAYOFFS — SEMIFINALS",
            SeasonPhase::ChampionshipBowl => "PGFL CHAMPIONSHIP BOWL",
            SeasonPhase::Complete => "SEASON COMPLETE",
        }
    }

    pub fn is_playoff(self) -> bool {
        matches!(
            self,
            SeasonPhase::PlayoffsWildCard
                | SeasonPhase::PlayoffsSemifinals
                | SeasonPhase::ChampionshipBowl
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduledGame {
    pub home_team_id: String,
    pub away_team_id: String,
    pub home_score: Option<u32>,
    pub away_score: Option<u32>,
    #[serde(default)]
    pub went_to_overtime: bool,
    #[serde(default)]
    pub label: String,
}

impl ScheduledGame {
    pub fn is_completed(&self) -> bool {
        self.home_score.is_some() && self.away_score.is_some()
    }

    pub fn involves(&self, team_id: &str) -> bool {
        self.home_team_id == team_id || self.away_team_id == team_id
    }

    pub fn winner_id(&self) -> Option<&str> {
        let (h, a) = (self.home_score?, self.away_score?);
        if h > a {
            Some(&self.home_team_id)
        } else if a > h {
            Some(&self.away_team_id)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeasonWeek {
    pub week_number: usize,
    pub games: Vec<ScheduledGame>,
}

/// PGFL league standings row: 3 pts per Win, 1 pt per Tie, 0 pts per Loss.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamStanding {
    pub team_id: String,
    pub games_played: u32,
    pub wins: u32,
    pub ties: u32,
    pub losses: u32,
    pub table_points: u32,
    pub points_for: u32,
    pub points_against: u32,
}

impl TeamStanding {
    pub fn point_diff(&self) -> i32 {
        self.points_for as i32 - self.points_against as i32
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayoffBracket {
    /// Top 6 seeds in order `[seed1, seed2, seed3, seed4, seed5, seed6]`.
    pub seeds: Vec<String>,
    /// Wild Card round: `[#3 vs #6, #4 vs #5]`.
    pub wild_card: Vec<ScheduledGame>,
    /// Semifinals: `[#1 vs lowest remaining seed, #2 vs highest remaining seed]`.
    pub semifinals: Vec<ScheduledGame>,
    /// PGFL Championship Bowl: `[Semifinal 1 winner vs Semifinal 2 winner]`.
    pub championship: Option<ScheduledGame>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeasonPlayerTotals {
    pub team_id: String,
    pub name: String,
    pub jersey: u8,
    pub position: Position,
    pub games: u32,
    pub pass_comp: u32,
    pub pass_att: u32,
    pub pass_yards: i32,
    pub pass_tds: u32,
    pub pass_ints: u32,
    pub rush_att: u32,
    pub rush_yards: i32,
    pub rush_tds: u32,
    pub receptions: u32,
    pub rec_yards: i32,
    pub rec_tds: u32,
    pub tackles: u32,
    pub sacks: u32,
    pub def_ints: u32,
    pub forced_fumbles: u32,
    pub fumble_recoveries: u32,
    pub fg_made: u32,
    pub fg_att: u32,
}

impl SeasonPlayerTotals {
    fn from_box(team_id: String, b: &PlayerBoxStats) -> Self {
        Self {
            team_id,
            name: b.name.clone(),
            jersey: b.jersey,
            position: b.position,
            games: 0,
            pass_comp: 0,
            pass_att: 0,
            pass_yards: 0,
            pass_tds: 0,
            pass_ints: 0,
            rush_att: 0,
            rush_yards: 0,
            rush_tds: 0,
            receptions: 0,
            rec_yards: 0,
            rec_tds: 0,
            tackles: 0,
            sacks: 0,
            def_ints: 0,
            forced_fumbles: 0,
            fumble_recoveries: 0,
            fg_made: 0,
            fg_att: 0,
        }
    }

    fn accumulate(&mut self, b: &PlayerBoxStats) {
        self.games += 1;
        self.pass_comp += b.pass_comp;
        self.pass_att += b.pass_att;
        self.pass_yards += b.pass_yards;
        self.pass_tds += b.pass_tds;
        self.pass_ints += b.pass_ints;
        self.rush_att += b.rush_att;
        self.rush_yards += b.rush_yards;
        self.rush_tds += b.rush_tds;
        self.receptions += b.receptions;
        self.rec_yards += b.rec_yards;
        self.rec_tds += b.rec_tds;
        self.tackles += b.tackles;
        self.sacks += b.sacks;
        self.def_ints += b.def_ints;
        self.forced_fumbles += b.forced_fumbles;
        self.fumble_recoveries += b.fumble_recoveries;
        self.fg_made += b.fg_made;
        self.fg_att += b.fg_att;
    }
}

/// Complete PGFL Season state (serializable to RON for save/load).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeasonState {
    pub season_year: u32,
    pub user_team_id: String,
    pub match_config: MatchConfig,
    /// Number of top-standings teams qualifying for the playoffs (default 6 for 12-team PGFL).
    pub playoff_spots: usize,
    /// 0-indexed regular season week (`0..weeks.len()`).
    pub current_week: usize,
    pub phase: SeasonPhase,
    pub weeks: Vec<SeasonWeek>,
    /// Regular-season #1 seed / points leader.
    #[serde(alias = "shield_winner_team_id")]
    pub regular_season_champ_id: Option<String>,
    pub playoffs: Option<PlayoffBracket>,
    /// PGFL Championship Bowl winner.
    pub champion_team_id: Option<String>,
    pub player_totals: BTreeMap<(String, String), SeasonPlayerTotals>,
    pub rng: SeasonRng,
}

impl SeasonState {
    /// Creates a new 11-week full round-robin PGFL season for all teams in `league`.
    pub fn new(
        league: &LeagueLibrary,
        user_team_id: String,
        mut match_config: MatchConfig,
        seed: u64,
    ) -> Self {
        // Regular season matches allow ties at Q4 end (3/1/0 standings points).
        match_config.overtime_mode = OvertimeRuleMode::TiesAllowed;
        let team_ids: Vec<String> = league.teams.iter().map(|t| t.id.clone()).collect();
        let weeks = generate_round_robin_schedule(&team_ids);
        let playoff_spots = if team_ids.len() >= 6 { 6 } else { 4.min(team_ids.len()) };

        Self {
            season_year: 2026,
            user_team_id,
            match_config,
            playoff_spots,
            current_week: 0,
            phase: SeasonPhase::RegularSeason,
            weeks,
            regular_season_champ_id: None,
            playoffs: None,
            champion_team_id: None,
            player_totals: BTreeMap::new(),
            rng: SeasonRng::new(seed),
        }
    }

    /// Starts the next season year preserving user team and settings.
    pub fn next_season(&self, league: &LeagueLibrary) -> Self {
        let mut next = Self::new(
            league,
            self.user_team_id.clone(),
            self.match_config.clone(),
            self.rng.state.wrapping_add(0x517C_C1B7_2722_0A95),
        );
        next.season_year = self.season_year + 1;
        next
    }

    /// Computes the live PGFL league standings (`3 pts Win / 1 pt Tie / 0 pts Loss`).
    pub fn standings(&self, league: &LeagueLibrary) -> Vec<TeamStanding> {
        let mut map: BTreeMap<String, TeamStanding> = league
            .teams
            .iter()
            .map(|t| {
                (
                    t.id.clone(),
                    TeamStanding {
                        team_id: t.id.clone(),
                        games_played: 0,
                        wins: 0,
                        ties: 0,
                        losses: 0,
                        table_points: 0,
                        points_for: 0,
                        points_against: 0,
                    },
                )
            })
            .collect();

        for week in &self.weeks {
            for game in &week.games {
                let (Some(hs), Some(as_)) = (game.home_score, game.away_score) else {
                    continue;
                };
                if let Some(h) = map.get_mut(&game.home_team_id) {
                    h.games_played += 1;
                    h.points_for += hs;
                    h.points_against += as_;
                    if hs > as_ {
                        h.wins += 1;
                        h.table_points += 3;
                    } else if hs == as_ {
                        h.ties += 1;
                        h.table_points += 1;
                    } else {
                        h.losses += 1;
                    }
                }
                if let Some(a) = map.get_mut(&game.away_team_id) {
                    a.games_played += 1;
                    a.points_for += as_;
                    a.points_against += hs;
                    if as_ > hs {
                        a.wins += 1;
                        a.table_points += 3;
                    } else if as_ == hs {
                        a.ties += 1;
                        a.table_points += 1;
                    } else {
                        a.losses += 1;
                    }
                }
            }
        }

        let mut rows: Vec<TeamStanding> = map.into_values().collect();
        rows.sort_by(|a, b| {
            b.table_points
                .cmp(&a.table_points)
                .then_with(|| b.wins.cmp(&a.wins))
                .then_with(|| b.point_diff().cmp(&a.point_diff()))
                .then_with(|| b.points_for.cmp(&a.points_for))
                .then_with(|| a.team_id.cmp(&b.team_id))
        });
        rows
    }

    /// Returns the games scheduled for the currently active stage (regular-season week or playoff round).
    pub fn current_stage_games(&self) -> Vec<(usize, &ScheduledGame)> {
        match self.phase {
            SeasonPhase::RegularSeason => self
                .weeks
                .get(self.current_week)
                .map(|w| w.games.iter().enumerate().collect())
                .unwrap_or_default(),
            SeasonPhase::PlayoffsWildCard => self
                .playoffs
                .as_ref()
                .map(|p| p.wild_card.iter().enumerate().collect())
                .unwrap_or_default(),
            SeasonPhase::PlayoffsSemifinals => self
                .playoffs
                .as_ref()
                .map(|p| p.semifinals.iter().enumerate().collect())
                .unwrap_or_default(),
            SeasonPhase::ChampionshipBowl => self
                .playoffs
                .as_ref()
                .and_then(|p| p.championship.as_ref())
                .map(|g| vec![(0, g)])
                .unwrap_or_default(),
            SeasonPhase::Complete => Vec::new(),
        }
    }

    /// Returns `(game_idx, &ScheduledGame)` for the user's unplayed game in the current stage, if any.
    pub fn user_next_game(&self) -> Option<(usize, &ScheduledGame)> {
        self.current_stage_games()
            .into_iter()
            .find(|(_, g)| !g.is_completed() && g.involves(&self.user_team_id))
    }

    /// Returns the `MatchConfig` to use for the current stage (regular season = ties allowed; playoffs = OT on!).
    pub fn match_config_for_current_stage(&self) -> MatchConfig {
        let mut cfg = self.match_config.clone();
        cfg.overtime_mode = if self.phase.is_playoff() {
            OvertimeRuleMode::PlayoffOvertime
        } else {
            OvertimeRuleMode::TiesAllowed
        };
        cfg
    }

    /// Records the result of `game_idx` in the current stage, accumulates box-score stats,
    /// simulates any remaining CPU games in that stage, and advances to the next week/round.
    pub fn record_current_stage_game_and_advance(
        &mut self,
        league: &LeagueLibrary,
        game_idx: usize,
        home_score: u32,
        away_score: u32,
        went_to_overtime: bool,
        stats: Option<&MatchStats>,
    ) {
        let (home_id, away_id) = match self.current_stage_game_mut(game_idx) {
            Some(g) => {
                g.home_score = Some(home_score);
                g.away_score = Some(away_score);
                g.went_to_overtime = went_to_overtime;
                (g.home_team_id.clone(), g.away_team_id.clone())
            }
            None => return,
        };

        if let Some(st) = stats {
            self.accumulate_match_stats(&home_id, &away_id, st);
        }

        // Auto-sim all other unplayed games in the same week/round and advance!
        self.simulate_remaining_current_stage(league);
    }

    /// Simulates every unplayed game in the current week/round and advances the season stage.
    pub fn simulate_remaining_current_stage(&mut self, league: &LeagueLibrary) {
        let allow_ties = !self.phase.is_playoff();
        let unplayed: Vec<(usize, String, String)> = self
            .current_stage_games()
            .into_iter()
            .filter(|(_, g)| !g.is_completed())
            .map(|(i, g)| (i, g.home_team_id.clone(), g.away_team_id.clone()))
            .collect();

        for (idx, home_id, away_id) in unplayed {
            let (hs, as_, ot, box_stats) =
                simulate_cpu_match(league, &home_id, &away_id, allow_ties, &mut self.rng);
            if let Some(g) = self.current_stage_game_mut(idx) {
                g.home_score = Some(hs);
                g.away_score = Some(as_);
                g.went_to_overtime = ot;
            }
            self.accumulate_match_stats(&home_id, &away_id, &box_stats);
        }

        self.advance_stage_if_complete(league);
    }

    fn current_stage_game_mut(&mut self, game_idx: usize) -> Option<&mut ScheduledGame> {
        match self.phase {
            SeasonPhase::RegularSeason => self
                .weeks
                .get_mut(self.current_week)
                .and_then(|w| w.games.get_mut(game_idx)),
            SeasonPhase::PlayoffsWildCard => self
                .playoffs
                .as_mut()
                .and_then(|p| p.wild_card.get_mut(game_idx)),
            SeasonPhase::PlayoffsSemifinals => self
                .playoffs
                .as_mut()
                .and_then(|p| p.semifinals.get_mut(game_idx)),
            SeasonPhase::ChampionshipBowl => {
                if game_idx == 0 {
                    self.playoffs.as_mut().and_then(|p| p.championship.as_mut())
                } else {
                    None
                }
            }
            SeasonPhase::Complete => None,
        }
    }

    fn advance_stage_if_complete(&mut self, league: &LeagueLibrary) {
        let all_done = self
            .current_stage_games()
            .iter()
            .all(|(_, g)| g.is_completed());
        if !all_done {
            return;
        }

        match self.phase {
            SeasonPhase::RegularSeason => {
                if self.current_week + 1 < self.weeks.len() {
                    self.current_week += 1;
                } else {
                    // Regular season complete! Crown the #1 seed in the standings.
                    let table = self.standings(league);
                    self.regular_season_champ_id = table.first().map(|s| s.team_id.clone());
                    let seeds: Vec<String> = table
                        .iter()
                        .take(self.playoff_spots.max(4).min(table.len()))
                        .map(|s| s.team_id.clone())
                        .collect();

                    if seeds.len() >= 6 {
                        let wild_card = vec![
                            ScheduledGame {
                                home_team_id: seeds[2].clone(),
                                away_team_id: seeds[5].clone(),
                                home_score: None,
                                away_score: None,
                                went_to_overtime: false,
                                label: "WILD CARD 1 (#3 vs #6)".to_string(),
                            },
                            ScheduledGame {
                                home_team_id: seeds[3].clone(),
                                away_team_id: seeds[4].clone(),
                                home_score: None,
                                away_score: None,
                                went_to_overtime: false,
                                label: "WILD CARD 2 (#4 vs #5)".to_string(),
                            },
                        ];
                        self.playoffs = Some(PlayoffBracket {
                            seeds,
                            wild_card,
                            semifinals: Vec::new(),
                            championship: None,
                        });
                        self.phase = SeasonPhase::PlayoffsWildCard;
                    } else if seeds.len() >= 4 {
                        let semifinals = vec![
                            ScheduledGame {
                                home_team_id: seeds[0].clone(),
                                away_team_id: seeds[3].clone(),
                                home_score: None,
                                away_score: None,
                                went_to_overtime: false,
                                label: "SEMIFINAL 1 (#1 vs #4)".to_string(),
                            },
                            ScheduledGame {
                                home_team_id: seeds[1].clone(),
                                away_team_id: seeds[2].clone(),
                                home_score: None,
                                away_score: None,
                                went_to_overtime: false,
                                label: "SEMIFINAL 2 (#2 vs #3)".to_string(),
                            },
                        ];
                        self.playoffs = Some(PlayoffBracket {
                            seeds,
                            wild_card: Vec::new(),
                            semifinals,
                            championship: None,
                        });
                        self.phase = SeasonPhase::PlayoffsSemifinals;
                    } else {
                        self.champion_team_id = self.regular_season_champ_id.clone();
                        self.phase = SeasonPhase::Complete;
                    }
                }
            }
            SeasonPhase::PlayoffsWildCard => {
                if let Some(bracket) = self.playoffs.as_mut() {
                    let mut wc_winners: Vec<(usize, String)> = bracket
                        .wild_card
                        .iter()
                        .filter_map(|g| {
                            let w = g.winner_id()?.to_string();
                            let seed_idx = bracket
                                .seeds
                                .iter()
                                .position(|s| s == &w)
                                .unwrap_or(99);
                            Some((seed_idx, w))
                        })
                        .collect();
                    wc_winners.sort_by_key(|(seed_idx, _)| *seed_idx);
                    if wc_winners.len() == 2 && bracket.seeds.len() >= 2 {
                        // Re-seed: #1 plays lowest remaining seed (highest seed_idx); #2 plays higher remaining seed
                        let higher_seed_winner = wc_winners[0].1.clone();
                        let lower_seed_winner = wc_winners[1].1.clone();
                        bracket.semifinals = vec![
                            ScheduledGame {
                                home_team_id: bracket.seeds[0].clone(),
                                away_team_id: lower_seed_winner,
                                home_score: None,
                                away_score: None,
                                went_to_overtime: false,
                                label: "SEMIFINAL 1".to_string(),
                            },
                            ScheduledGame {
                                home_team_id: bracket.seeds[1].clone(),
                                away_team_id: higher_seed_winner,
                                home_score: None,
                                away_score: None,
                                went_to_overtime: false,
                                label: "SEMIFINAL 2".to_string(),
                            },
                        ];
                        self.phase = SeasonPhase::PlayoffsSemifinals;
                    }
                }
            }
            SeasonPhase::PlayoffsSemifinals => {
                if let Some(bracket) = self.playoffs.as_mut() {
                    let winners: Vec<String> = bracket
                        .semifinals
                        .iter()
                        .filter_map(|g| g.winner_id().map(ToString::to_string))
                        .collect();
                    if winners.len() == 2 {
                        let s0 = bracket
                            .seeds
                            .iter()
                            .position(|s| s == &winners[0])
                            .unwrap_or(99);
                        let s1 = bracket
                            .seeds
                            .iter()
                            .position(|s| s == &winners[1])
                            .unwrap_or(99);
                        let (home, away) = if s0 <= s1 {
                            (winners[0].clone(), winners[1].clone())
                        } else {
                            (winners[1].clone(), winners[0].clone())
                        };
                        bracket.championship = Some(ScheduledGame {
                            home_team_id: home,
                            away_team_id: away,
                            home_score: None,
                            away_score: None,
                            went_to_overtime: false,
                            label: "PGFL CHAMPIONSHIP BOWL".to_string(),
                        });
                        self.phase = SeasonPhase::ChampionshipBowl;
                    }
                }
            }
            SeasonPhase::ChampionshipBowl => {
                if let Some(champ) = self
                    .playoffs
                    .as_ref()
                    .and_then(|p| p.championship.as_ref())
                    .and_then(|g| g.winner_id())
                {
                    self.champion_team_id = Some(champ.to_string());
                    self.phase = SeasonPhase::Complete;
                }
            }
            SeasonPhase::Complete => {}
        }
    }

    fn accumulate_match_stats(&mut self, home_id: &str, away_id: &str, stats: &MatchStats) {
        for p in stats.all_players() {
            let team_id = match p.team {
                TeamSide::Home => home_id,
                TeamSide::Away => away_id,
            };
            let key = (team_id.to_string(), p.name.clone());
            let entry = self
                .player_totals
                .entry(key)
                .or_insert_with(|| SeasonPlayerTotals::from_box(team_id.to_string(), p));
            entry.accumulate(p);
        }
    }

    pub fn passing_leaders(&self, limit: usize) -> Vec<&SeasonPlayerTotals> {
        let mut v: Vec<_> = self
            .player_totals
            .values()
            .filter(|p| p.pass_att > 0)
            .collect();
        v.sort_by(|a, b| {
            b.pass_yards
                .cmp(&a.pass_yards)
                .then_with(|| b.pass_tds.cmp(&a.pass_tds))
        });
        v.truncate(limit);
        v
    }

    pub fn rushing_leaders(&self, limit: usize) -> Vec<&SeasonPlayerTotals> {
        let mut v: Vec<_> = self
            .player_totals
            .values()
            .filter(|p| p.rush_att > 0)
            .collect();
        v.sort_by(|a, b| {
            b.rush_yards
                .cmp(&a.rush_yards)
                .then_with(|| b.rush_tds.cmp(&a.rush_tds))
        });
        v.truncate(limit);
        v
    }

    pub fn receiving_leaders(&self, limit: usize) -> Vec<&SeasonPlayerTotals> {
        let mut v: Vec<_> = self
            .player_totals
            .values()
            .filter(|p| p.receptions > 0)
            .collect();
        v.sort_by(|a, b| {
            b.rec_yards
                .cmp(&a.rec_yards)
                .then_with(|| b.rec_tds.cmp(&a.rec_tds))
        });
        v.truncate(limit);
        v
    }

    pub fn defense_leaders(&self, limit: usize) -> Vec<&SeasonPlayerTotals> {
        let mut v: Vec<_> = self
            .player_totals
            .values()
            .filter(|p| p.tackles > 0 || p.sacks > 0 || p.def_ints > 0)
            .collect();
        v.sort_by(|a, b| {
            let sa = a.tackles + a.sacks * 4 + a.def_ints * 5;
            let sb = b.tackles + b.sacks * 4 + b.def_ints * 5;
            sb.cmp(&sa).then_with(|| b.sacks.cmp(&a.sacks))
        });
        v.truncate(limit);
        v
    }
}

/// Circle round-robin scheduler for an even number of teams: produces `N - 1` weeks of `N / 2` games
/// where every pair meets exactly once and home/away alternates cleanly.
pub fn generate_round_robin_schedule(team_ids: &[String]) -> Vec<SeasonWeek> {
    let n = team_ids.len();
    if n < 2 {
        return Vec::new();
    }
    let mut ring: Vec<String> = team_ids.to_vec();
    if ring.len() % 2 != 0 {
        ring.push("BYE".to_string());
    }
    let total = ring.len();
    let num_weeks = total - 1;
    let half = total / 2;

    let mut weeks = Vec::with_capacity(num_weeks);
    for w in 0..num_weeks {
        let mut games = Vec::with_capacity(half);
        for i in 0..half {
            let a = &ring[i];
            let b = &ring[total - 1 - i];
            if a == "BYE" || b == "BYE" {
                continue;
            }
            let flip_home = (w + i) % 2 == 1;
            let (home, away) = if flip_home { (b, a) } else { (a, b) };
            games.push(ScheduledGame {
                home_team_id: home.clone(),
                away_team_id: away.clone(),
                home_score: None,
                away_score: None,
                went_to_overtime: false,
                label: format!("WEEK {}", w + 1),
            });
        }
        weeks.push(SeasonWeek {
            week_number: w + 1,
            games,
        });

        // Rotate all elements except index 0 clockwise by 1
        let last = ring.pop().unwrap();
        ring.insert(1, last);
    }
    weeks
}

/// Fast ratings-weighted football game simulator for CPU-vs-CPU season matchups.
/// Produces realistic scores, quarter splits, optional playoff OT, and full roster box scores.
pub fn simulate_cpu_match(
    league: &LeagueLibrary,
    home_id: &str,
    away_id: &str,
    allow_ties: bool,
    rng: &mut SeasonRng,
) -> (u32, u32, bool, MatchStats) {
    let home_team = league.team_by_id(home_id).unwrap_or(&league.teams[0]);
    let away_team = league
        .team_by_id(away_id)
        .unwrap_or(&league.teams[1 % league.teams.len()]);

    let mut stats = MatchStats::default();
    let mut home_score = 0u32;
    let mut away_score = 0u32;

    // 4 regulation quarters, ~2-3 meaningful drives per team per quarter
    for q in 1..=4u8 {
        for side in [TeamSide::Home, TeamSide::Away] {
            let (off_team, def_team, home_bonus) = match side {
                TeamSide::Home => (home_team, away_team, 1.5_f32),
                TeamSide::Away => (away_team, home_team, 0.0_f32),
            };
            let pts = simulate_quarter_drives(off_team, def_team, side, q, home_bonus, &mut stats, rng);
            match side {
                TeamSide::Home => home_score += pts,
                TeamSide::Away => away_score += pts,
            }
        }
    }

    let mut went_to_ot = false;
    if home_score == away_score && !allow_ties {
        went_to_ot = true;
        // Sudden-death / Playoff OT rounds until winner emerges
        for _ in 0..8 {
            let home_adv = (home_team.offense_rating as f32 - away_team.defense_rating as f32) * 0.012
                + (home_team.defense_rating as f32 - away_team.offense_rating as f32) * 0.012;
            let home_win_p = (0.52 + home_adv).clamp(0.25, 0.78);
            let ot_td = rng.next_f32() < 0.55;
            let ot_pts = if ot_td { 6 } else { 3 };
            let winner = if rng.next_f32() < home_win_p {
                TeamSide::Home
            } else {
                TeamSide::Away
            };
            let (win_team, lose_team) = match winner {
                TeamSide::Home => (home_team, away_team),
                TeamSide::Away => (away_team, home_team),
            };
            record_simulated_score(win_team, lose_team, winner, 5, ot_pts, &mut stats, rng);
            match winner {
                TeamSide::Home => home_score += ot_pts,
                TeamSide::Away => away_score += ot_pts,
            }
            if home_score != away_score {
                break;
            }
        }
    }

    (home_score, away_score, went_to_ot, stats)
}

fn simulate_quarter_drives(
    off_team: &TeamDefinition,
    def_team: &TeamDefinition,
    side: TeamSide,
    quarter: u8,
    home_bonus: f32,
    stats: &mut MatchStats,
    rng: &mut SeasonRng,
) -> u32 {
    let rating_edge =
        (off_team.offense_rating as f32 - def_team.defense_rating as f32 + home_bonus) / 40.0;
    let td_prob = (0.24 + rating_edge * 0.14).clamp(0.10, 0.44);
    let fg_prob = (0.16 + rating_edge * 0.06).clamp(0.08, 0.28);
    let int_prob = (0.08 - rating_edge * 0.03).clamp(0.03, 0.16);

    let qb = off_team.resolve_slot(Position::Qb, 0, 12);
    let rb = off_team.resolve_slot(Position::Rb, 0, 24);
    let wr1 = off_team.resolve_slot(Position::Wr, 0, 11);
    let wr2 = off_team.resolve_slot(Position::Wr, 1, 81);
    let te = off_team.resolve_slot(Position::Te, 0, 88);
    let def_lb = def_team.resolve_slot(Position::Ilb, 0, 54);
    let def_de = def_team.resolve_slot(Position::De, 0, 91);
    let def_cb = def_team.resolve_slot(Position::Cb, 0, 21);

    let drives = rng.range_u32(2, 3);
    let mut q_pts = 0u32;

    for _ in 0..drives {
        // Generate baseline yards & plays for the drive
        let pass_plays = rng.range_u32(2, 5);
        let rush_plays = rng.range_u32(1, 3);

        for _ in 0..pass_plays {
            let comp = rng.next_f32() < (0.61 + rating_edge * 0.08).clamp(0.45, 0.76);
            let target = match rng.range_u32(0, 2) {
                0 => &wr1,
                1 => &wr2,
                _ => &te,
            };
            let yds = if comp { rng.range_i32(4, 19) } else { 0 };
            stats.record_pass_play(
                side,
                (&qb.name, qb.jersey, qb.position),
                Some((&target.name, target.jersey, target.position)),
                comp,
                yds,
                false,
                false,
            );
            if comp {
                stats.record_tackle(
                    side.opponent(),
                    (&def_cb.name, def_cb.jersey, def_cb.position),
                    false,
                );
            }
        }

        for _ in 0..rush_plays {
            let yds = rng.range_i32(-1, 11);
            stats.record_rush_play(side, (&rb.name, rb.jersey, rb.position), yds, false);
            stats.record_tackle(
                side.opponent(),
                (&def_lb.name, def_lb.jersey, def_lb.position),
                false,
            );
        }

        if rng.next_f32() < 0.22 {
            stats.record_tackle(
                side.opponent(),
                (&def_de.name, def_de.jersey, def_de.position),
                true,
            );
        }

        let roll = rng.next_f32();
        if roll < td_prob {
            let pat_good = rng.next_f32() < (0.91 + (off_team.special_teams_rating as f32 - 85.0) * 0.004);
            let pts = if pat_good { 7 } else { 6 };
            record_simulated_score(off_team, def_team, side, quarter, pts, stats, rng);
            q_pts += pts;
        } else if roll < td_prob + fg_prob {
            record_simulated_score(off_team, def_team, side, quarter, 3, stats, rng);
            q_pts += 3;
        } else if roll < td_prob + fg_prob + int_prob {
            stats.record_pass_play(
                side,
                (&qb.name, qb.jersey, qb.position),
                None,
                false,
                0,
                false,
                true,
            );
            stats.record_defensive_interception(
                side.opponent(),
                (&def_cb.name, def_cb.jersey, def_cb.position),
                false,
            );
        }
    }

    q_pts
}

fn record_simulated_score(
    off_team: &TeamDefinition,
    _def_team: &TeamDefinition,
    side: TeamSide,
    quarter: u8,
    pts: u32,
    stats: &mut MatchStats,
    rng: &mut SeasonRng,
) {
    stats.record_points(side, quarter, pts);
    let qb = off_team.resolve_slot(Position::Qb, 0, 12);
    let rb = off_team.resolve_slot(Position::Rb, 0, 24);
    let wr1 = off_team.resolve_slot(Position::Wr, 0, 11);
    let wr2 = off_team.resolve_slot(Position::Wr, 1, 81);
    let te = off_team.resolve_slot(Position::Te, 0, 88);
    let kicker = off_team.resolve_slot(Position::K, 0, 4);

    if pts == 3 {
        stats.record_kick(side, (&kicker.name, kicker.jersey, kicker.position), true, true);
    } else if pts >= 6 {
        if rng.next_f32() < 0.62 {
            let target = match rng.range_u32(0, 2) {
                0 => &wr1,
                1 => &wr2,
                _ => &te,
            };
            let td_yds = rng.range_i32(6, 36);
            stats.record_pass_play(
                side,
                (&qb.name, qb.jersey, qb.position),
                Some((&target.name, target.jersey, target.position)),
                true,
                td_yds,
                true,
                false,
            );
        } else {
            let td_yds = rng.range_i32(2, 22);
            stats.record_rush_play(side, (&rb.name, rb.jersey, rb.position), td_yds, true);
        }
        if pts == 7 {
            stats.record_kick(side, (&kicker.name, kicker.jersey, kicker.position), false, true);
        } else if pts == 6 {
            stats.record_kick(side, (&kicker.name, kicker.jersey, kicker.position), false, false);
        }
    }
}

/// Default save file path for PGFL Season persistence.
pub fn default_season_save_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("grid-iron").join("season.ron");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.trim().is_empty() {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("grid-iron")
                .join("season.ron");
        }
    }
    PathBuf::from("saves").join("season.ron")
}

pub fn save_season_ron(path: &Path, season: &SeasonState) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create save dir: {e}"))?;
    }
    let pretty = ron::ser::PrettyConfig::default();
    let encoded =
        ron::ser::to_string_pretty(season, pretty).map_err(|e| format!("serialize season: {e}"))?;
    std::fs::write(path, encoded).map_err(|e| format!("write season file: {e}"))
}

pub fn load_season_ron(path: &Path) -> Result<SeasonState, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("read season file: {e}"))?;
    ron::from_str(&raw).map_err(|e| format!("parse season file: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    #[test]
    fn round_robin_12_teams_has_11_unique_weeks_and_no_duplicates() {
        let league = LeagueLibrary::load_or_embedded();
        assert_eq!(league.teams.len(), 12);

        let ids: Vec<String> = league.teams.iter().map(|t| t.id.clone()).collect();
        let weeks = generate_round_robin_schedule(&ids);
        assert_eq!(weeks.len(), 11);

        let mut seen_pairs = HashSet::new();
        let mut game_counts: HashMap<String, usize> = HashMap::new();

        for week in &weeks {
            assert_eq!(week.games.len(), 6);
            let mut booked_this_week = HashSet::new();
            for g in &week.games {
                assert_ne!(g.home_team_id, g.away_team_id);
                assert!(booked_this_week.insert(g.home_team_id.clone()));
                assert!(booked_this_week.insert(g.away_team_id.clone()));
                let pair = if g.home_team_id < g.away_team_id {
                    (g.home_team_id.clone(), g.away_team_id.clone())
                } else {
                    (g.away_team_id.clone(), g.home_team_id.clone())
                };
                assert!(seen_pairs.insert(pair), "duplicate matchup in round-robin");
                *game_counts.entry(g.home_team_id.clone()).or_insert(0) += 1;
                *game_counts.entry(g.away_team_id.clone()).or_insert(0) += 1;
            }
        }

        assert_eq!(seen_pairs.len(), 66); // 12 * 11 / 2
        for id in &ids {
            assert_eq!(game_counts.get(id), Some(&11));
        }
    }

    #[test]
    fn full_pgfl_season_awards_top_seed_playoff_champ_and_roundtrips_ron() {
        let league = LeagueLibrary::load_or_embedded();
        let mut season = SeasonState::new(
            &league,
            league.teams[0].id.clone(),
            MatchConfig::default(),
            42,
        );

        // Simulate all 11 regular-season weeks
        for _ in 0..11 {
            assert_eq!(season.phase, SeasonPhase::RegularSeason);
            season.simulate_remaining_current_stage(&league);
        }

        // #1 seed must match the top team in standings points
        let table = season.standings(&league);
        assert_eq!(table.len(), 12);
        for row in &table {
            assert_eq!(row.games_played, 11);
            assert_eq!(row.table_points, row.wins * 3 + row.ties);
        }
        assert_eq!(
            season.regular_season_champ_id.as_deref(),
            Some(table[0].team_id.as_str())
        );
        assert_eq!(season.phase, SeasonPhase::PlayoffsWildCard);

        // Play through Wild Card -> Semifinals -> PGFL Championship Bowl (zero playoff ties!)
        season.simulate_remaining_current_stage(&league);
        assert_eq!(season.phase, SeasonPhase::PlayoffsSemifinals);
        season.simulate_remaining_current_stage(&league);
        assert_eq!(season.phase, SeasonPhase::ChampionshipBowl);
        season.simulate_remaining_current_stage(&league);
        assert_eq!(season.phase, SeasonPhase::Complete);

        let bracket = season.playoffs.as_ref().unwrap();
        for g in bracket
            .wild_card
            .iter()
            .chain(bracket.semifinals.iter())
            .chain(bracket.championship.iter())
        {
            assert_ne!(g.home_score, g.away_score, "playoff game cannot end in tie");
        }
        assert!(season.champion_team_id.is_some());
        assert!(!season.passing_leaders(5).is_empty());
        assert!(!season.rushing_leaders(5).is_empty());
        assert!(!season.receiving_leaders(5).is_empty());
        assert!(!season.defense_leaders(5).is_empty());

        // RON persistence round-trip
        let tmp_path = std::env::temp_dir().join("gridiron_season_test.ron");
        save_season_ron(&tmp_path, &season).expect("save season ron");
        let loaded = load_season_ron(&tmp_path).expect("load season ron");
        assert_eq!(loaded.champion_team_id, season.champion_team_id);
        assert_eq!(loaded.regular_season_champ_id, season.regular_season_champ_id);
        let _ = std::fs::remove_file(&tmp_path);
    }
}
