use crate::{Position, TeamSide};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Team-level box-score totals and quarter-by-quarter scoring for halftime/postgame screens.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TeamMatchStats {
    /// Quarter-by-quarter points: indices `0..=3` are Q1–Q4, index `4` is Overtime total.
    pub points_by_quarter: [u32; 5],
    pub first_downs: u32,
    pub total_yards: i32,
    pub passing_yards: i32,
    pub rushing_yards: i32,
    pub pass_completions: u32,
    pub pass_attempts: u32,
    pub rush_attempts: u32,
    pub turnovers: u32,
    pub interceptions_thrown: u32,
    pub fumbles_lost: u32,
    pub sacks_recorded: u32,
    pub penalties: u32,
    pub penalty_yards: u32,
    pub third_down_attempts: u32,
    pub third_down_conversions: u32,
}

/// Individual player box-score line accumulated live during a match.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerBoxStats {
    pub team: TeamSide,
    pub name: String,
    pub jersey: u8,
    pub position: Position,
    pub pass_comp: u32,
    pub pass_att: u32,
    pub pass_yards: i32,
    pub pass_tds: u32,
    pub pass_ints: u32,
    pub rush_att: u32,
    pub rush_yards: i32,
    pub rush_tds: u32,
    #[serde(default)]
    pub long_rush: i32,
    pub receptions: u32,
    pub rec_yards: i32,
    pub rec_tds: u32,
    #[serde(default)]
    pub long_rec: i32,
    pub tackles: u32,
    #[serde(default)]
    pub solo_tackles: u32,
    pub sacks: u32,
    pub def_ints: u32,
    pub forced_fumbles: u32,
    pub fumble_recoveries: u32,
    pub def_tds: u32,
    pub fg_made: u32,
    pub fg_att: u32,
    pub pat_made: u32,
    pub pat_att: u32,
}

impl PlayerBoxStats {
    pub fn new(team: TeamSide, name: String, jersey: u8, position: Position) -> Self {
        Self {
            team,
            name,
            jersey,
            position,
            pass_comp: 0,
            pass_att: 0,
            pass_yards: 0,
            pass_tds: 0,
            pass_ints: 0,
            rush_att: 0,
            rush_yards: 0,
            rush_tds: 0,
            long_rush: 0,
            receptions: 0,
            rec_yards: 0,
            rec_tds: 0,
            long_rec: 0,
            tackles: 0,
            solo_tackles: 0,
            sacks: 0,
            def_ints: 0,
            forced_fumbles: 0,
            fumble_recoveries: 0,
            def_tds: 0,
            fg_made: 0,
            fg_att: 0,
            pat_made: 0,
            pat_att: 0,
        }
    }

    /// Retro Bowl-style composite game-impact score for crowning Player of the Game (MVP).
    pub fn mvp_score(&self) -> f32 {
        (self.pass_yards as f32) * 0.04
            + (self.pass_tds as f32) * 4.5
            - (self.pass_ints as f32) * 3.0
            + (self.rush_yards as f32) * 0.10
            + (self.rush_tds as f32) * 6.0
            + (self.rec_yards as f32) * 0.10
            + (self.receptions as f32) * 0.5
            + (self.rec_tds as f32) * 6.0
            + (self.tackles as f32) * 1.1
            + (self.sacks as f32) * 4.0
            + (self.def_ints as f32) * 6.5
            + (self.forced_fumbles as f32) * 3.5
            + (self.fumble_recoveries as f32) * 3.5
            + (self.def_tds as f32) * 8.0
            + (self.fg_made as f32) * 3.0
            + (self.pat_made as f32) * 1.0
    }

    /// Retro Bowl-style 1..10 performance rating derived from game impact.
    pub fn performance_grade(&self) -> u8 {
        let s = self.mvp_score();
        (5.0 + s * 0.25).round().clamp(1.0, 10.0) as u8
    }

    /// Compact single-line stat summary for MVP / leaderboards.
    pub fn headline_line(&self) -> String {
        if self.pass_att > 0 {
            format!(
                "{}/{}  {} YDS  {} TD  {} INT",
                self.pass_comp, self.pass_att, self.pass_yards, self.pass_tds, self.pass_ints
            )
        } else if self.rec_yards.abs() >= self.rush_yards.abs() && self.receptions > 0 {
            format!("{} REC  {} YDS  {} TD", self.receptions, self.rec_yards, self.rec_tds)
        } else if self.rush_att > 0 {
            format!("{} ATT  {} YDS  {} TD", self.rush_att, self.rush_yards, self.rush_tds)
        } else if self.fg_att > 0 || self.pat_att > 0 {
            format!(
                "FG {}/{}  PAT {}/{}",
                self.fg_made, self.fg_att, self.pat_made, self.pat_att
            )
        } else {
            format!(
                "{} TKL  {} SCK  {} INT  {} FR",
                self.tackles, self.sacks, self.def_ints, self.fumble_recoveries
            )
        }
    }
}

/// Complete match box score for both teams and every player who records a stat.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MatchStats {
    pub home: TeamMatchStats,
    pub away: TeamMatchStats,
    players: BTreeMap<(u8, String), PlayerBoxStats>,
}

impl MatchStats {
    pub fn team(&self, side: TeamSide) -> &TeamMatchStats {
        match side {
            TeamSide::Home => &self.home,
            TeamSide::Away => &self.away,
        }
    }

    pub fn team_mut(&mut self, side: TeamSide) -> &mut TeamMatchStats {
        match side {
            TeamSide::Home => &mut self.home,
            TeamSide::Away => &mut self.away,
        }
    }

    fn key(team: TeamSide, name: &str) -> (u8, String) {
        let side_id = match team {
            TeamSide::Home => 0,
            TeamSide::Away => 1,
        };
        (side_id, name.to_string())
    }

    pub fn player(&self, team: TeamSide, name: &str) -> Option<&PlayerBoxStats> {
        let key = Self::key(team, name);
        self.players.get(&key)
    }

    pub fn player_mut(
        &mut self,
        team: TeamSide,
        name: &str,
        jersey: u8,
        position: Position,
    ) -> &mut PlayerBoxStats {
        let key = Self::key(team, name);
        self.players
            .entry(key)
            .or_insert_with(|| PlayerBoxStats::new(team, name.to_string(), jersey, position))
    }

    pub fn all_players(&self) -> impl Iterator<Item = &PlayerBoxStats> {
        self.players.values()
    }

    pub fn record_points(&mut self, team: TeamSide, quarter: u8, pts: u32) {
        if pts == 0 {
            return;
        }
        let q_idx = (quarter.saturating_sub(1) as usize).min(4);
        self.team_mut(team).points_by_quarter[q_idx] += pts;
    }

    pub fn record_pass_play(
        &mut self,
        team: TeamSide,
        passer: (&str, u8, Position),
        receiver: Option<(&str, u8, Position)>,
        completed: bool,
        yards: i32,
        touchdown: bool,
        intercepted: bool,
    ) {
        let t = self.team_mut(team);
        t.pass_attempts += 1;
        if completed {
            t.pass_completions += 1;
            t.passing_yards += yards;
            t.total_yards += yards;
        }
        if intercepted {
            t.turnovers += 1;
            t.interceptions_thrown += 1;
        }

        let qb = self.player_mut(team, passer.0, passer.1, passer.2);
        qb.pass_att += 1;
        if completed {
            qb.pass_comp += 1;
            qb.pass_yards += yards;
            if touchdown {
                qb.pass_tds += 1;
            }
        }
        if intercepted {
            qb.pass_ints += 1;
        }

        if completed {
            if let Some((rname, rjer, rpos)) = receiver {
                let wr = self.player_mut(team, rname, rjer, rpos);
                wr.receptions += 1;
                wr.rec_yards += yards;
                if wr.receptions == 1 || yards > wr.long_rec {
                    wr.long_rec = yards;
                }
                if touchdown {
                    wr.rec_tds += 1;
                }
            }
        }
    }

    pub fn record_rush_play(
        &mut self,
        team: TeamSide,
        rusher: (&str, u8, Position),
        yards: i32,
        touchdown: bool,
    ) {
        let t = self.team_mut(team);
        t.rush_attempts += 1;
        t.rushing_yards += yards;
        t.total_yards += yards;

        let rb = self.player_mut(team, rusher.0, rusher.1, rusher.2);
        rb.rush_att += 1;
        rb.rush_yards += yards;
        if rb.rush_att == 1 || yards > rb.long_rush {
            rb.long_rush = yards;
        }
        if touchdown {
            rb.rush_tds += 1;
        }
    }

    pub fn record_tackle(&mut self, team: TeamSide, defender: (&str, u8, Position), is_sack: bool) {
        self.record_tackle_detailed(team, defender, true, is_sack);
    }

    pub fn record_tackle_detailed(
        &mut self,
        team: TeamSide,
        defender: (&str, u8, Position),
        is_solo: bool,
        is_sack: bool,
    ) {
        if is_sack {
            self.team_mut(team).sacks_recorded += 1;
        }
        let d = self.player_mut(team, defender.0, defender.1, defender.2);
        d.tackles += 1;
        if is_solo {
            d.solo_tackles += 1;
        }
        if is_sack {
            d.sacks += 1;
        }
    }

    pub fn record_forced_fumble(&mut self, team: TeamSide, defender: (&str, u8, Position)) {
        let d = self.player_mut(team, defender.0, defender.1, defender.2);
        d.forced_fumbles += 1;
    }

    pub fn record_defensive_interception(
        &mut self,
        def_team: TeamSide,
        defender: (&str, u8, Position),
        touchdown: bool,
    ) {
        let d = self.player_mut(def_team, defender.0, defender.1, defender.2);
        d.def_ints += 1;
        if touchdown {
            d.def_tds += 1;
        }
    }

    pub fn record_fumble_lost(
        &mut self,
        off_team: TeamSide,
        recovering_team: TeamSide,
        recoverer: Option<(&str, u8, Position)>,
        touchdown: bool,
    ) {
        if recovering_team != off_team {
            let t = self.team_mut(off_team);
            t.turnovers += 1;
            t.fumbles_lost += 1;
        }
        if let Some((rname, rjer, rpos)) = recoverer {
            let p = self.player_mut(recovering_team, rname, rjer, rpos);
            p.fumble_recoveries += 1;
            if touchdown && recovering_team != off_team {
                p.def_tds += 1;
            }
        }
    }

    pub fn record_kick(
        &mut self,
        team: TeamSide,
        kicker: (&str, u8, Position),
        is_pat: bool,
        good: bool,
    ) {
        let k = self.player_mut(team, kicker.0, kicker.1, kicker.2);
        if is_pat {
            k.pat_att += 1;
            if good {
                k.pat_made += 1;
            }
        } else {
            k.fg_att += 1;
            if good {
                k.fg_made += 1;
            }
        }
    }

    pub fn record_penalty(&mut self, against: TeamSide, yards: u32) {
        let t = self.team_mut(against);
        t.penalties += 1;
        t.penalty_yards += yards;
    }

    /// Returns the top Player of the Game (giving a small tiebreak nod to the winning team).
    pub fn top_mvp(&self, winning_team: Option<TeamSide>) -> Option<&PlayerBoxStats> {
        self.players.values().max_by(|a, b| {
            let sa = a.mvp_score() + if winning_team == Some(a.team) { 2.5 } else { 0.0 };
            let sb = b.mvp_score() + if winning_team == Some(b.team) { 2.5 } else { 0.0 };
            sa.total_cmp(&sb)
        })
    }

    pub fn passing_leaders(&self, limit: usize) -> Vec<&PlayerBoxStats> {
        let mut v: Vec<&PlayerBoxStats> = self.players.values().filter(|p| p.pass_att > 0).collect();
        v.sort_by(|a, b| b.pass_yards.cmp(&a.pass_yards).then(b.pass_tds.cmp(&a.pass_tds)));
        v.truncate(limit);
        v
    }

    pub fn rushing_leaders(&self, limit: usize) -> Vec<&PlayerBoxStats> {
        let mut v: Vec<&PlayerBoxStats> = self.players.values().filter(|p| p.rush_att > 0).collect();
        v.sort_by(|a, b| b.rush_yards.cmp(&a.rush_yards).then(b.rush_tds.cmp(&a.rush_tds)));
        v.truncate(limit);
        v
    }

    pub fn receiving_leaders(&self, limit: usize) -> Vec<&PlayerBoxStats> {
        let mut v: Vec<&PlayerBoxStats> =
            self.players.values().filter(|p| p.receptions > 0).collect();
        v.sort_by(|a, b| b.rec_yards.cmp(&a.rec_yards).then(b.rec_tds.cmp(&a.rec_tds)));
        v.truncate(limit);
        v
    }

    pub fn defense_leaders(&self, limit: usize) -> Vec<&PlayerBoxStats> {
        let mut v: Vec<&PlayerBoxStats> = self
            .players
            .values()
            .filter(|p| p.tackles > 0 || p.sacks > 0 || p.def_ints > 0 || p.fumble_recoveries > 0)
            .collect();
        v.sort_by(|a, b| {
            let sa = a.tackles + a.sacks * 3 + a.def_ints * 4 + a.fumble_recoveries * 3;
            let sb = b.tackles + b.sacks * 3 + b.def_ints * 4 + b.fumble_recoveries * 3;
            sb.cmp(&sa)
        });
        v.truncate(limit);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_stats_accumulates_linescore_box_score_and_mvp() {
        let mut stats = MatchStats::default();
        stats.record_pass_play(
            TeamSide::Home,
            ("Marcus Vance", 12, Position::Qb),
            Some(("Jalen Mercer", 11, Position::Wr)),
            true,
            42,
            true,
            false,
        );
        stats.record_points(TeamSide::Home, 1, 7);
        stats.record_rush_play(TeamSide::Away, ("Reggie Pierre", 26, Position::Rb), 18, false);
        stats.record_tackle(TeamSide::Home, ("Titus Boone", 91, Position::De), true);
        stats.record_tackle_detailed(TeamSide::Home, ("Titus Boone", 91, Position::De), false, false);

        assert_eq!(stats.home.points_by_quarter, [7, 0, 0, 0, 0]);
        assert_eq!(stats.home.passing_yards, 42);
        assert_eq!(stats.away.rushing_yards, 18);
        assert_eq!(stats.home.sacks_recorded, 1);

        let de = stats.player(TeamSide::Home, "Titus Boone").unwrap();
        assert_eq!(de.tackles, 2);
        assert_eq!(de.solo_tackles, 1);
        assert_eq!(de.sacks, 1);

        let wr = stats.player(TeamSide::Home, "Jalen Mercer").unwrap();
        assert_eq!(wr.long_rec, 42);

        let rb = stats.player(TeamSide::Away, "Reggie Pierre").unwrap();
        assert_eq!(rb.long_rush, 18);

        let mvp = stats.top_mvp(Some(TeamSide::Home)).unwrap();
        assert_eq!(mvp.name, "Jalen Mercer");
        assert!(mvp.performance_grade() >= 7);
    }
}
