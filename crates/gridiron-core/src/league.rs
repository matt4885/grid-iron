use crate::{PlayerAttributes, Position, TeamSide};
use serde::{Deserialize, Serialize};
use std::path::Path;

const EMBEDDED_TEAMS_RON: &str = include_str!("../../../assets/league/teams.ron");

/// Linear-friendly sRGB color palette for a fictional PGFL franchise.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct TeamPalette {
    pub primary: (f32, f32, f32),
    pub secondary: (f32, f32, f32),
    pub helmet: (f32, f32, f32),
    pub helmet_stripe: (f32, f32, f32),
    pub pants: (f32, f32, f32),
    pub endzone: (f32, f32, f32),
}

/// Resolved home-or-away uniform kit guaranteeing high visual contrast between any two PGFL teams:
/// - Home team wears colored primary jersey + team helmet + team pants.
/// - Away team wears crisp road-white jersey + primary accents/numbers + team helmet & pants.
#[derive(Debug, Clone, Copy)]
pub struct UniformKit {
    pub jersey: (f32, f32, f32),
    pub accent: (f32, f32, f32),
    pub pants: (f32, f32, f32),
    pub helmet: (f32, f32, f32),
    pub helmet_stripe: (f32, f32, f32),
    pub socks: (f32, f32, f32),
    pub numeral_fill: [u8; 4],
    pub numeral_trim: [u8; 4],
}

fn to_u8_rgba(rgb: (f32, f32, f32)) -> [u8; 4] {
    [
        (rgb.0.clamp(0.0, 1.0) * 255.0) as u8,
        (rgb.1.clamp(0.0, 1.0) * 255.0) as u8,
        (rgb.2.clamp(0.0, 1.0) * 255.0) as u8,
        255,
    ]
}

impl TeamPalette {
    pub fn uniform_kit(&self, side: TeamSide) -> UniformKit {
        match side {
            TeamSide::Home => UniformKit {
                jersey: self.primary,
                accent: self.secondary,
                pants: self.pants,
                helmet: self.helmet,
                helmet_stripe: self.helmet_stripe,
                socks: self.primary,
                numeral_fill: [248, 250, 255, 255],
                numeral_trim: to_u8_rgba(self.secondary),
            },
            TeamSide::Away => UniformKit {
                jersey: (0.94, 0.95, 0.97),
                accent: self.primary,
                pants: self.pants,
                helmet: self.helmet,
                helmet_stripe: self.helmet_stripe,
                socks: self.primary,
                numeral_fill: to_u8_rgba(self.primary),
                numeral_trim: to_u8_rgba(self.secondary),
            },
        }
    }
}

/// Compact roster definition stored in `assets/league/teams.ron`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosterEntry {
    pub name: String,
    pub position: Position,
    pub jersey: u8,
    pub overall: u8,
    pub skin_tone: u8,
    pub is_star: bool,
    pub speed_delta: f32,
    pub power_delta: f32,
    pub skill_delta: f32,
}

/// Resolved on-field player profile combining identity, appearance, and physics/skill attributes.
#[derive(Debug, Clone)]
pub struct ResolvedRosterPlayer {
    pub name: String,
    pub position: Position,
    pub jersey: u8,
    pub overall: u8,
    pub skin_tone: u8,
    pub is_star: bool,
    pub attributes: PlayerAttributes,
}

impl RosterEntry {
    /// Converts this roster entry's overall rating and archetype deltas into real physics/skill ratings
    /// so star burners, power backs, elite QBs, and lockdown DBs feel noticeably distinct on the field.
    pub fn resolve(&self) -> ResolvedRosterPlayer {
        let mut a = self.position.default_attributes();
        // Overall baseline is 82 -> delta roughly in [-10..+15]
        let ovr_delta = (self.overall as f32) - 82.0;

        a.max_speed_mps =
            (a.max_speed_mps + ovr_delta * 0.045 + self.speed_delta).clamp(5.8, 10.35);
        a.acceleration_mps2 =
            (a.acceleration_mps2 + ovr_delta * 0.08 + self.speed_delta * 1.35).clamp(5.6, 11.4);
        a.strength = (a.strength + ovr_delta * 0.55 + self.power_delta).clamp(50.0, 99.0);
        a.agility = (a.agility + ovr_delta * 0.50 + self.speed_delta * 5.0).clamp(52.0, 99.0);
        a.throw_power = (a.throw_power + ovr_delta * 0.55 + self.power_delta * 0.7).clamp(25.0, 99.0);
        a.throw_accuracy =
            (a.throw_accuracy + ovr_delta * 0.60 + self.skill_delta).clamp(25.0, 99.0);
        a.catching = (a.catching + ovr_delta * 0.55 + self.skill_delta).clamp(30.0, 99.0);
        a.block_power = (a.block_power + ovr_delta * 0.55 + self.power_delta).clamp(35.0, 99.0);
        a.tackle_power = (a.tackle_power + ovr_delta * 0.55 + self.power_delta).clamp(40.0, 99.0);
        a.awareness = (a.awareness + ovr_delta * 0.65 + self.skill_delta * 0.6).clamp(55.0, 99.0);

        ResolvedRosterPlayer {
            name: self.name.clone(),
            position: self.position,
            jersey: self.jersey,
            overall: self.overall,
            skin_tone: self.skin_tone,
            is_star: self.is_star,
            attributes: a,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamDefinition {
    pub id: String,
    pub city: String,
    pub name: String,
    pub abbr: String,
    pub tagline: String,
    pub home_stadium_id: String,
    pub offense_rating: u8,
    pub defense_rating: u8,
    pub special_teams_rating: u8,
    pub colors: TeamPalette,
    pub roster: Vec<RosterEntry>,
}

impl TeamDefinition {
    pub fn full_name(&self) -> String {
        format!("{} {}", self.city, self.name)
    }

    /// Retro Bowl-style 0.5..5.0 star rating rounded to half stars.
    pub fn stars_label(rating: u8) -> String {
        let half_stars = (((rating as f32 - 68.0) / 28.0).clamp(0.1, 1.0) * 10.0).round() as usize;
        let full = half_stars / 2;
        let half = half_stars % 2;
        let mut s = String::new();
        for _ in 0..full {
            s.push('*');
        }
        if half == 1 {
            s.push('+');
        }
        format!("{:.1}/5 ({s})", half_stars as f32 * 0.5)
    }

    /// Returns the team's star players (for pregame "Players to Watch" cards and summaries).
    pub fn stars(&self) -> Vec<&RosterEntry> {
        self.roster.iter().filter(|p| p.is_star).collect()
    }

    /// Resolves the `occurrence`-th player at `position` on this team's roster (e.g., WR1, WR2, WR3),
    /// gracefully falling back to position-group matches or a generated reserve if a formation asks
    /// for extra depth at a position.
    pub fn resolve_slot(
        &self,
        position: Position,
        occurrence: usize,
        fallback_jersey: u8,
    ) -> ResolvedRosterPlayer {
        let exact: Vec<&RosterEntry> = self
            .roster
            .iter()
            .filter(|p| p.position == position)
            .collect();
        if let Some(entry) = exact.get(occurrence) {
            return entry.resolve();
        }
        if let Some(entry) = exact.last() {
            // If a special-teams or heavy package needs an extra body at the same position,
            // fall back to a same-group player who isn't already matched first.
            let group_matches: Vec<&RosterEntry> = self
                .roster
                .iter()
                .filter(|p| p.position.group() == position.group())
                .collect();
            if let Some(gm) = group_matches.get(occurrence) {
                return gm.resolve();
            }
            return entry.resolve();
        }

        let group = self
            .roster
            .iter()
            .filter(|p| p.position.group() == position.group())
            .nth(occurrence);
        if let Some(entry) = group {
            return entry.resolve();
        }

        ResolvedRosterPlayer {
            name: format!("{} #{}", position.short_name(), fallback_jersey),
            position,
            jersey: fallback_jersey,
            overall: 78,
            skin_tone: (fallback_jersey % 5),
            is_star: false,
            attributes: position.default_attributes(),
        }
    }
}

/// Venue definition for each PGFL stadium, including its 3D `.glb` asset, roof type, and turf palette.
#[derive(Debug, Clone)]
pub struct StadiumDefinition {
    pub id: &'static str,
    pub name: &'static str,
    pub subtitle: &'static str,
    pub model_path: &'static str,
    pub is_dome: bool,
    pub turf_light: (f32, f32, f32),
    pub turf_dark: (f32, f32, f32),
    pub apron: (f32, f32, f32),
}

pub const PGFL_STADIUMS: [StadiumDefinition; 12] = [
    StadiumDefinition {
        id: "foundry_field",
        name: "Foundry Field",
        subtitle: "Iron City • Industrial Steel Mill & Blast Stacks",
        model_path: "models/stadium_foundry.glb",
        is_dome: false,
        turf_light: (0.19, 0.48, 0.20),
        turf_dark: (0.15, 0.41, 0.16),
        apron: (0.12, 0.31, 0.13),
    },
    StadiumDefinition {
        id: "venom_dome",
        name: "The Venom Dome",
        subtitle: "Bayou • Emerald Ribbed Mega-Dome (Indoor Turf)",
        model_path: "models/stadium_venom_dome.glb",
        is_dome: true,
        turf_light: (0.14, 0.54, 0.24),
        turf_dark: (0.11, 0.45, 0.19),
        apron: (0.09, 0.32, 0.15),
    },
    StadiumDefinition {
        id: "timberline_park",
        name: "Timberline Park",
        subtitle: "Cascade • Cedar Overhang & Evergreen Pine Ridge",
        model_path: "models/stadium_timberline.glb",
        is_dome: false,
        turf_light: (0.17, 0.47, 0.20),
        turf_dark: (0.14, 0.40, 0.17),
        apron: (0.11, 0.30, 0.14),
    },
    StadiumDefinition {
        id: "red_canyon_arena",
        name: "Red Canyon Arena",
        subtitle: "Mesa • Terracotta Sail-Wings & Desert Mesas",
        model_path: "models/stadium_canyon.glb",
        is_dome: false,
        turf_light: (0.24, 0.55, 0.20),
        turf_dark: (0.20, 0.47, 0.17),
        apron: (0.16, 0.36, 0.14),
    },
    StadiumDefinition {
        id: "pier_77_stadium",
        name: "Pier 77 Stadium",
        subtitle: "Harbor • Waterfront Lighthouse & Maritime Bay",
        model_path: "models/stadium_harbor.glb",
        is_dome: false,
        turf_light: (0.19, 0.51, 0.21),
        turf_dark: (0.16, 0.44, 0.18),
        apron: (0.13, 0.34, 0.15),
    },
    StadiumDefinition {
        id: "frostbite_field",
        name: "Frostbite Field",
        subtitle: "Northstar • Glacier Spire Bowl & Frozen Tundra",
        model_path: "models/stadium_frostbite.glb",
        is_dome: false,
        turf_light: (0.20, 0.46, 0.22),
        turf_dark: (0.16, 0.39, 0.18),
        apron: (0.13, 0.31, 0.16),
    },
    StadiumDefinition {
        id: "crown_palace_dome",
        name: "Crown Palace Dome",
        subtitle: "Metro • Gold-Truss & Skylight Mega-Dome (Indoor)",
        model_path: "models/stadium_crown_dome.glb",
        is_dome: true,
        turf_light: (0.16, 0.54, 0.22),
        turf_dark: (0.13, 0.46, 0.18),
        apron: (0.10, 0.34, 0.14),
    },
    StadiumDefinition {
        id: "stampede_bowl",
        name: "Stampede Bowl",
        subtitle: "Redrock • Mile-High Open Bowl & Snow Peaks",
        model_path: "models/stadium_stampede.glb",
        is_dome: false,
        turf_light: (0.21, 0.52, 0.20),
        turf_dark: (0.18, 0.45, 0.17),
        apron: (0.14, 0.35, 0.14),
    },
    StadiumDefinition {
        id: "tidebreak_stadium",
        name: "Tidebreak Stadium",
        subtitle: "Suncoast • Coral Sail Arches & Tropical Palms",
        model_path: "models/stadium_tidebreak.glb",
        is_dome: false,
        turf_light: (0.22, 0.56, 0.22),
        turf_dark: (0.18, 0.48, 0.19),
        apron: (0.14, 0.37, 0.15),
    },
    StadiumDefinition {
        id: "old_iron_stockyard",
        name: "Old Iron Stockyard",
        subtitle: "Heartland • Historic Red-Brick & Steel Cathedral",
        model_path: "models/stadium_retro.glb",
        is_dome: false,
        turf_light: (0.21, 0.46, 0.18),
        turf_dark: (0.17, 0.39, 0.15),
        apron: (0.14, 0.30, 0.12),
    },
    StadiumDefinition {
        id: "aerie_stadium",
        name: "Aerie Stadium",
        subtitle: "Summit • Swept Hawk-Wing Pylons & Skybridge",
        model_path: "models/stadium_aerie.glb",
        is_dome: false,
        turf_light: (0.19, 0.50, 0.20),
        turf_dark: (0.16, 0.44, 0.17),
        apron: (0.13, 0.34, 0.14),
    },
    StadiumDefinition {
        id: "emerald_citadel",
        name: "Emerald Citadel",
        subtitle: "Emerald • Castle-Keep Domed Fortress (Indoor)",
        model_path: "models/stadium_citadel.glb",
        is_dome: true,
        turf_light: (0.15, 0.53, 0.23),
        turf_dark: (0.12, 0.44, 0.19),
        apron: (0.10, 0.32, 0.15),
    },
];

pub fn stadium_by_id(id: &str) -> &'static StadiumDefinition {
    PGFL_STADIUMS
        .iter()
        .find(|s| s.id == id)
        .unwrap_or(&PGFL_STADIUMS[0])
}

pub fn stadium_index_by_id(id: &str) -> usize {
    PGFL_STADIUMS
        .iter()
        .position(|s| s.id == id)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeagueFile {
    pub teams: Vec<TeamDefinition>,
}

/// Loaded fictional PGFL league library (reads `assets/league/teams.ron` if present,
/// falling back cleanly to the embedded league roster).
#[derive(Debug, Clone)]
pub struct LeagueLibrary {
    pub teams: Vec<TeamDefinition>,
}

impl Default for LeagueLibrary {
    fn default() -> Self {
        Self::load_or_embedded()
    }
}

impl LeagueLibrary {
    pub fn load_or_embedded() -> Self {
        let src = std::fs::read_to_string(Path::new("assets/league/teams.ron"))
            .unwrap_or_else(|_| EMBEDDED_TEAMS_RON.to_string());
        let file: LeagueFile = ron::from_str(&src).expect("valid assets/league/teams.ron");
        Self { teams: file.teams }
    }

    pub fn team_by_index(&self, idx: usize) -> &TeamDefinition {
        &self.teams[idx % self.teams.len()]
    }

    pub fn team_by_id(&self, id: &str) -> Option<&TeamDefinition> {
        self.teams.iter().find(|t| t.id == id)
    }

    pub fn team_index_by_id(&self, id: &str) -> Option<usize> {
        self.teams.iter().position(|t| t.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PlaybookLibrary;
    use std::collections::HashSet;

    #[test]
    fn pgfl_league_loads_10_unique_teams_with_distinct_star_ratings() {
        let league = LeagueLibrary::load_or_embedded();
        assert!(league.teams.len() >= 10);

        let mut ids = HashSet::new();
        let mut abbrs = HashSet::new();
        for team in &league.teams {
            assert!(ids.insert(team.id.clone()), "duplicate team id {}", team.id);
            assert!(
                abbrs.insert(team.abbr.clone()),
                "duplicate team abbr {}",
                team.abbr
            );
            assert_eq!(team.abbr.len(), 3, "abbr must be 3 letters for {}", team.id);
            assert!(
                team.roster.len() >= 24,
                "team {} must have full 24+ man roster",
                team.id
            );
            assert!(
                !team.stars().is_empty(),
                "team {} must have at least one star player",
                team.id
            );
        }

        // Verify star burners actually run faster than average WRs!
        let vipers = league.team_by_id("bayou_vipers").unwrap();
        let flash = vipers.resolve_slot(Position::Wr, 0, 1);
        assert_eq!(flash.name, "Malik Flash");
        let bison = league.team_by_id("heartland_bison").unwrap();
        let wr3 = bison.resolve_slot(Position::Wr, 2, 19);
        assert!(
            flash.attributes.max_speed_mps > wr3.attributes.max_speed_mps + 0.6,
            "96 OVR burner WR must be meaningfully faster than 80 OVR WR3"
        );
    }

    #[test]
    fn every_playbook_slot_resolves_to_a_named_pgfl_player() {
        let league = LeagueLibrary::load_or_embedded();
        let playbooks = PlaybookLibrary::load_or_embedded();
        let team = league.team_by_index(0);

        for play in playbooks.offense.iter().chain(playbooks.defense.iter()) {
            let mut seen_counts: std::collections::HashMap<Position, usize> = Default::default();
            for slot in &play.formation.slots {
                let occ = seen_counts.entry(slot.position).or_insert(0);
                let resolved = team.resolve_slot(slot.position, *occ, slot.jersey);
                *occ += 1;
                assert!(!resolved.name.is_empty());
                assert!(resolved.attributes.max_speed_mps > 5.5);
            }
        }
    }

    #[test]
    fn every_pgfl_team_has_a_unique_signature_stadium_asset() {
        let league = LeagueLibrary::load_or_embedded();
        assert_eq!(league.teams.len(), PGFL_STADIUMS.len());

        let mut seen_stadium_ids = std::collections::HashSet::new();
        let mut seen_models = std::collections::HashSet::new();
        let workspace_assets =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");

        for team in &league.teams {
            let idx = stadium_index_by_id(&team.home_stadium_id);
            let stadium = &PGFL_STADIUMS[idx];
            assert_eq!(
                stadium.id, team.home_stadium_id,
                "team {} home_stadium_id '{}' did not match any PGFL_STADIUMS entry",
                team.id, team.home_stadium_id
            );
            assert!(
                seen_stadium_ids.insert(stadium.id),
                "duplicate home stadium '{}' across PGFL teams",
                stadium.id
            );
            assert!(
                seen_models.insert(stadium.model_path),
                "duplicate stadium model path '{}'",
                stadium.model_path
            );
            let full_path = workspace_assets.join(stadium.model_path);
            assert!(
                full_path.is_file(),
                "missing stadium glb asset for {}: {:?}",
                stadium.name,
                full_path
            );
        }
    }
}
