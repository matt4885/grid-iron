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
    }
}
