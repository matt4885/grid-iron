use crate::Position;
use serde::{Deserialize, Serialize};
use std::path::Path;

const EMBEDDED_OFFENSE_RON: &str = include_str!("../../../assets/playbooks/offense.ron");
const EMBEDDED_DEFENSE_RON: &str = include_str!("../../../assets/playbooks/defense.ron");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PlayCategory {
    Run,
    Pass,
    SpecialTeams,
}

impl PlayCategory {
    pub fn tag(self) -> &'static str {
        match self {
            PlayCategory::Run => "RUN",
            PlayCategory::Pass => "PASS",
            PlayCategory::SpecialTeams => "ST",
        }
    }
}

/// Assignment executed by AI for a player on a given play.
/// All offsets use offense-local coordinates `(right_yd, forward_yd)`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum PlayAssignment {
    QbDropback {
        depth_yards: f32,
        is_run_handoff: bool,
        handoff_slot: Option<usize>,
    },
    PassBlock {
        drop_depth_yards: f32,
    },
    RunBlock {
        push_dir: (f32, f32),
    },
    Route {
        waypoints_yards: Vec<(f32, f32)>,
    },
    BallCarrierRun {
        waypoints_yards: Vec<(f32, f32)>,
    },
    PassRush {
        lane_offset_yards: f32,
    },
    ManCoverage {
        target_offense_slot: usize,
        cushion_yards: f32,
    },
    ZoneCoverage {
        anchor_yards: (f32, f32),
        radius_yards: f32,
    },
    RunFitSpy {
        anchor_yards: (f32, f32),
    },
    Kicker {
        is_punt: bool,
    },
    Holder,
    KickReturner,
    KickCoverage {
        lane_right_yd: f32,
    },
    ReturnBlocker {
        lane_right_yd: f32,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerSlot {
    pub position: Position,
    pub jersey: u8,
    pub offset_yards: (f32, f32),
    pub assignment: PlayAssignment,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayFormation {
    pub slots: Vec<PlayerSlot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayDefinition {
    pub id: String,
    pub name: String,
    #[serde(default = "default_formation_name")]
    pub formation_name: String,
    #[serde(default)]
    pub description: String,
    pub category: PlayCategory,
    pub formation: PlayFormation,
}

fn default_formation_name() -> String {
    "Base".to_string()
}

/// Pre-snap receiver hot-route templates available at the line of scrimmage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HotRouteKind {
    Slant,
    Streak,
    Out,
    Drag,
    Curl,
    Fade,
    PassBlock,
}

impl HotRouteKind {
    pub const ALL: [HotRouteKind; 7] = [
        HotRouteKind::Slant,
        HotRouteKind::Streak,
        HotRouteKind::Out,
        HotRouteKind::Drag,
        HotRouteKind::Curl,
        HotRouteKind::Fade,
        HotRouteKind::PassBlock,
    ];

    pub fn label(self) -> &'static str {
        match self {
            HotRouteKind::Slant => "SLANT",
            HotRouteKind::Streak => "STREAK",
            HotRouteKind::Out => "OUT",
            HotRouteKind::Drag => "DRAG",
            HotRouteKind::Curl => "CURL",
            HotRouteKind::Fade => "FADE",
            HotRouteKind::PassBlock => "MAX PROTECT",
        }
    }

    /// Generates a live `PlayAssignment` relative to the receiver's pre-snap side (`slot_right_yd`),
    /// auto-orienting inward routes (Slant/Drag) toward the middle and outward routes (Out/Fade) toward the sideline.
    pub fn to_assignment(self, slot_right_yd: f32) -> PlayAssignment {
        let inward = if slot_right_yd >= 0.0 { -1.0 } else { 1.0 };
        let outward = -inward;
        match self {
            HotRouteKind::Slant => PlayAssignment::Route {
                waypoints_yards: vec![(0.0, 4.0), (inward * 11.0, 12.0)],
            },
            HotRouteKind::Streak => PlayAssignment::Route {
                waypoints_yards: vec![(0.0, 14.0), (0.0, 34.0)],
            },
            HotRouteKind::Out => PlayAssignment::Route {
                waypoints_yards: vec![(0.0, 8.0), (outward * 8.5, 8.5)],
            },
            HotRouteKind::Drag => PlayAssignment::Route {
                waypoints_yards: vec![(0.0, 3.0), (inward * 16.0, 5.5)],
            },
            HotRouteKind::Curl => PlayAssignment::Route {
                waypoints_yards: vec![(0.0, 11.0), (inward * 1.5, 9.0)],
            },
            HotRouteKind::Fade => PlayAssignment::Route {
                waypoints_yards: vec![(outward * 2.5, 10.0), (outward * 3.5, 28.0)],
            },
            HotRouteKind::PassBlock => PlayAssignment::PassBlock {
                drop_depth_yards: 1.4,
            },
        }
    }
}

impl PlayAssignment {
    /// Returns a left/right mirrored copy of this assignment (`right_yd` negated).
    pub fn flipped(&self) -> Self {
        match self {
            PlayAssignment::QbDropback {
                depth_yards,
                is_run_handoff,
                handoff_slot,
            } => PlayAssignment::QbDropback {
                depth_yards: *depth_yards,
                is_run_handoff: *is_run_handoff,
                handoff_slot: *handoff_slot,
            },
            PlayAssignment::PassBlock { drop_depth_yards } => PlayAssignment::PassBlock {
                drop_depth_yards: *drop_depth_yards,
            },
            PlayAssignment::RunBlock { push_dir } => PlayAssignment::RunBlock {
                push_dir: (-push_dir.0, push_dir.1),
            },
            PlayAssignment::Route { waypoints_yards } => PlayAssignment::Route {
                waypoints_yards: waypoints_yards.iter().map(|&(r, f)| (-r, f)).collect(),
            },
            PlayAssignment::BallCarrierRun { waypoints_yards } => PlayAssignment::BallCarrierRun {
                waypoints_yards: waypoints_yards.iter().map(|&(r, f)| (-r, f)).collect(),
            },
            PlayAssignment::PassRush { lane_offset_yards } => PlayAssignment::PassRush {
                lane_offset_yards: -lane_offset_yards,
            },
            PlayAssignment::ManCoverage {
                target_offense_slot,
                cushion_yards,
            } => PlayAssignment::ManCoverage {
                target_offense_slot: *target_offense_slot,
                cushion_yards: *cushion_yards,
            },
            PlayAssignment::ZoneCoverage {
                anchor_yards,
                radius_yards,
            } => PlayAssignment::ZoneCoverage {
                anchor_yards: (-anchor_yards.0, anchor_yards.1),
                radius_yards: *radius_yards,
            },
            PlayAssignment::RunFitSpy { anchor_yards } => PlayAssignment::RunFitSpy {
                anchor_yards: (-anchor_yards.0, anchor_yards.1),
            },
            PlayAssignment::Kicker { is_punt } => PlayAssignment::Kicker { is_punt: *is_punt },
            PlayAssignment::Holder => PlayAssignment::Holder,
            PlayAssignment::KickReturner => PlayAssignment::KickReturner,
            PlayAssignment::KickCoverage { lane_right_yd } => PlayAssignment::KickCoverage {
                lane_right_yd: -lane_right_yd,
            },
            PlayAssignment::ReturnBlocker { lane_right_yd } => PlayAssignment::ReturnBlocker {
                lane_right_yd: -lane_right_yd,
            },
        }
    }
}

impl PlayDefinition {
    /// Returns a left/right mirrored version of this play (all `right_yd` coordinates negated).
    pub fn flipped(&self) -> Self {
        Self {
            id: self.id.clone(),
            name: self.name.clone(),
            formation_name: self.formation_name.clone(),
            description: self.description.clone(),
            category: self.category,
            formation: PlayFormation {
                slots: self
                    .formation
                    .slots
                    .iter()
                    .map(|s| PlayerSlot {
                        position: s.position,
                        jersey: s.jersey,
                        offset_yards: (-s.offset_yards.0, s.offset_yards.1),
                        assignment: s.assignment.flipped(),
                    })
                    .collect(),
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaybookFile {
    pub plays: Vec<PlayDefinition>,
}

/// Loaded offensive and defensive playbooks (read from `assets/playbooks/*.ron` if present,
/// falling back cleanly to the embedded defaults).
#[derive(Debug, Clone)]
pub struct PlaybookLibrary {
    pub offense: Vec<PlayDefinition>,
    pub defense: Vec<PlayDefinition>,
}

impl Default for PlaybookLibrary {
    fn default() -> Self {
        Self::load_or_embedded()
    }
}

impl PlaybookLibrary {
    pub fn load_or_embedded() -> Self {
        let off_src = std::fs::read_to_string(Path::new("assets/playbooks/offense.ron"))
            .unwrap_or_else(|_| EMBEDDED_OFFENSE_RON.to_string());
        let def_src = std::fs::read_to_string(Path::new("assets/playbooks/defense.ron"))
            .unwrap_or_else(|_| EMBEDDED_DEFENSE_RON.to_string());

        let off_file: PlaybookFile =
            ron::from_str(&off_src).expect("valid assets/playbooks/offense.ron");
        let def_file: PlaybookFile =
            ron::from_str(&def_src).expect("valid assets/playbooks/defense.ron");

        Self {
            offense: off_file.plays,
            defense: def_file.plays,
        }
    }

    pub fn scrimmage_offense(&self) -> Vec<&PlayDefinition> {
        self.offense
            .iter()
            .filter(|p| p.category != PlayCategory::SpecialTeams)
            .collect()
    }

    pub fn scrimmage_defense(&self) -> Vec<&PlayDefinition> {
        self.defense
            .iter()
            .filter(|p| p.category != PlayCategory::SpecialTeams)
            .collect()
    }

    pub fn offense_by_id(&self, id: &str) -> &PlayDefinition {
        self.offense
            .iter()
            .find(|p| p.id == id)
            .unwrap_or(&self.offense[0])
    }

    pub fn defense_by_id(&self, id: &str) -> &PlayDefinition {
        self.defense
            .iter()
            .find(|p| p.id == id)
            .unwrap_or(&self.defense[0])
    }

    pub fn scrimmage_offense_index_by_id(&self, id: &str) -> Option<usize> {
        self.scrimmage_offense().iter().position(|p| p.id == id)
    }

    pub fn scrimmage_defense_index_by_id(&self, id: &str) -> Option<usize> {
        self.scrimmage_defense().iter().position(|p| p.id == id)
    }

    /// Returns 4 balanced quick-audible play indices (into `scrimmage_offense` or `scrimmage_defense`)
    /// tailored to provide distinct strategic options at the line of scrimmage.
    pub fn audible_candidates_for(&self, is_offense: bool, current_idx: usize) -> Vec<usize> {
        let plays = if is_offense {
            self.scrimmage_offense()
        } else {
            self.scrimmage_defense()
        };
        if plays.is_empty() {
            return Vec::new();
        }
        let preferred_ids: &[&str] = if is_offense {
            &[
                "inside_zone",
                "quick_slants",
                "four_verticals",
                "hb_screen",
                "pa_boot_right",
                "sweep_right",
            ]
        } else {
            &[
                "cover_2_zone",
                "cover_1_man",
                "zone_blitz",
                "cover_4_prevent",
                "qb_spy_contain",
                "goal_line_stack",
            ]
        };

        let mut out = Vec::with_capacity(4);
        for id in preferred_ids {
            if let Some(idx) = plays.iter().position(|p| p.id == *id) {
                if idx != current_idx && !out.contains(&idx) {
                    out.push(idx);
                    if out.len() == 4 {
                        break;
                    }
                }
            }
        }
        for idx in 0..plays.len() {
            if out.len() == 4 {
                break;
            }
            if idx != current_idx && !out.contains(&idx) {
                out.push(idx);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ron_playbooks_load_and_have_11_legal_players_per_play() {
        let lib = PlaybookLibrary::load_or_embedded();
        assert!(lib.scrimmage_offense().len() >= 12);
        assert!(lib.scrimmage_defense().len() >= 9);

        for play in &lib.offense {
            assert_eq!(
                play.formation.slots.len(),
                11,
                "Offensive play {} must have 11 players",
                play.id
            );
            for slot in &play.formation.slots {
                assert!(
                    slot.offset_yards.1 <= 0.0,
                    "Offensive player {:?} in {} lined up offside",
                    slot.position,
                    play.id
                );
            }
        }

        for play in &lib.defense {
            assert_eq!(
                play.formation.slots.len(),
                11,
                "Defensive play {} must have 11 players",
                play.id
            );
            for slot in &play.formation.slots {
                assert!(
                    slot.offset_yards.1 > 0.0,
                    "Defensive player {:?} in {} lined up offside",
                    slot.position,
                    play.id
                );
            }
        }

        // Verify required special teams formations exist
        for id in ["kickoff", "punt", "field_goal"] {
            assert_eq!(lib.offense_by_id(id).id, id);
        }
        for id in ["kick_return", "punt_return", "fg_block"] {
            assert_eq!(lib.defense_by_id(id).id, id);
        }

        // Verify expanded playbook counts
        assert!(lib.scrimmage_offense().len() >= 22);
        assert!(lib.scrimmage_defense().len() >= 15);
    }

    #[test]
    fn play_flip_is_involution_and_hot_routes_mirror_cleanly() {
        let lib = PlaybookLibrary::load_or_embedded();
        for play in lib.offense.iter().chain(lib.defense.iter()) {
            let double_flipped = play.flipped().flipped();
            assert_eq!(play.formation.slots.len(), double_flipped.formation.slots.len());
            for (a, b) in play.formation.slots.iter().zip(double_flipped.formation.slots.iter()) {
                assert!((a.offset_yards.0 - b.offset_yards.0).abs() < 1e-4);
                assert!((a.offset_yards.1 - b.offset_yards.1).abs() < 1e-4);
            }
        }

        // Slant from right side breaks left (-x); slant from left side breaks right (+x)
        if let PlayAssignment::Route { waypoints_yards } = HotRouteKind::Slant.to_assignment(12.0) {
            assert!(waypoints_yards.last().unwrap().0 < 0.0);
        } else {
            panic!("expected Route");
        }
        if let PlayAssignment::Route { waypoints_yards } = HotRouteKind::Slant.to_assignment(-12.0) {
            assert!(waypoints_yards.last().unwrap().0 > 0.0);
        } else {
            panic!("expected Route");
        }

        let off_aud = lib.audible_candidates_for(true, 0);
        let def_aud = lib.audible_candidates_for(false, 0);
        assert_eq!(off_aud.len(), 4);
        assert_eq!(def_aud.len(), 4);
        assert!(!off_aud.contains(&0));
        assert!(!def_aud.contains(&0));
    }
}
