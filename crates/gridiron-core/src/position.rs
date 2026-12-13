use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TeamSide {
    Home,
    Away,
}

impl TeamSide {
    pub fn opponent(self) -> Self {
        match self {
            TeamSide::Home => TeamSide::Away,
            TeamSide::Away => TeamSide::Home,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TeamSide::Home => "HOME",
            TeamSide::Away => "AWAY",
        }
    }
}

/// Complete American football position list so every position is first-class
/// across on-field gameplay, playbooks, and future Career/Coach modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Position {
    // Offense
    Qb,
    Rb,
    Fb,
    Wr,
    Te,
    Lt,
    Lg,
    C,
    Rg,
    Rt,
    // Defense
    De,
    Dt,
    Nt,
    Olb,
    Ilb,
    Cb,
    Fs,
    Ss,
    // Special Teams
    K,
    P,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PositionGroup {
    Quarterback,
    RunningBack,
    Receiver,
    TightEnd,
    OffensiveLine,
    DefensiveLine,
    Linebacker,
    DefensiveBack,
    SpecialTeams,
}

/// Physical and football skill ratings driving locomotion, blocking, throwing,
/// catching, and tackling physics.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct PlayerAttributes {
    pub mass_kg: f32,
    pub height_m: f32,
    pub shoulder_width_m: f32,
    pub max_speed_mps: f32,
    pub acceleration_mps2: f32,
    pub strength: f32,       // 0..100
    pub agility: f32,        // 0..100
    pub throw_power: f32,    // 0..100
    pub throw_accuracy: f32, // 0..100
    pub catching: f32,       // 0..100
    pub block_power: f32,    // 0..100
    pub tackle_power: f32,   // 0..100
    pub awareness: f32,      // 0..100
}

impl Position {
    pub fn short_name(self) -> &'static str {
        match self {
            Position::Qb => "QB",
            Position::Rb => "RB",
            Position::Fb => "FB",
            Position::Wr => "WR",
            Position::Te => "TE",
            Position::Lt => "LT",
            Position::Lg => "LG",
            Position::C => "C",
            Position::Rg => "RG",
            Position::Rt => "RT",
            Position::De => "DE",
            Position::Dt => "DT",
            Position::Nt => "NT",
            Position::Olb => "OLB",
            Position::Ilb => "ILB",
            Position::Cb => "CB",
            Position::Fs => "FS",
            Position::Ss => "SS",
            Position::K => "K",
            Position::P => "P",
        }
    }

    pub fn group(self) -> PositionGroup {
        match self {
            Position::Qb => PositionGroup::Quarterback,
            Position::Rb | Position::Fb => PositionGroup::RunningBack,
            Position::Wr => PositionGroup::Receiver,
            Position::Te => PositionGroup::TightEnd,
            Position::Lt | Position::Lg | Position::C | Position::Rg | Position::Rt => {
                PositionGroup::OffensiveLine
            }
            Position::De | Position::Dt | Position::Nt => PositionGroup::DefensiveLine,
            Position::Olb | Position::Ilb => PositionGroup::Linebacker,
            Position::Cb | Position::Fs | Position::Ss => PositionGroup::DefensiveBack,
            Position::K | Position::P => PositionGroup::SpecialTeams,
        }
    }

    pub fn is_offensive_line(self) -> bool {
        self.group() == PositionGroup::OffensiveLine
    }

    pub fn is_defensive_line(self) -> bool {
        self.group() == PositionGroup::DefensiveLine
    }

    pub fn is_eligible_receiver(self) -> bool {
        matches!(
            self,
            Position::Wr | Position::Te | Position::Rb | Position::Fb | Position::Qb
        )
    }

    pub fn default_attributes(self) -> PlayerAttributes {
        match self.group() {
            PositionGroup::Quarterback => PlayerAttributes {
                mass_kg: 99.0,
                height_m: 1.91,
                shoulder_width_m: 0.56,
                max_speed_mps: 7.8,
                acceleration_mps2: 8.2,
                strength: 72.0,
                agility: 80.0,
                throw_power: 88.0,
                throw_accuracy: 86.0,
                catching: 55.0,
                block_power: 42.0,
                tackle_power: 45.0,
                awareness: 86.0,
            },
            PositionGroup::RunningBack => PlayerAttributes {
                mass_kg: if matches!(self, Position::Fb) { 112.0 } else { 98.0 },
                height_m: if matches!(self, Position::Fb) { 1.85 } else { 1.80 },
                shoulder_width_m: if matches!(self, Position::Fb) { 0.62 } else { 0.58 },
                max_speed_mps: if matches!(self, Position::Fb) { 8.1 } else { 9.0 },
                acceleration_mps2: if matches!(self, Position::Fb) { 8.0 } else { 9.4 },
                strength: if matches!(self, Position::Fb) { 85.0 } else { 78.0 },
                agility: if matches!(self, Position::Fb) { 78.0 } else { 90.0 },
                throw_power: 45.0,
                throw_accuracy: 45.0,
                catching: 76.0,
                block_power: if matches!(self, Position::Fb) { 82.0 } else { 68.0 },
                tackle_power: 55.0,
                awareness: 80.0,
            },
            PositionGroup::Receiver => PlayerAttributes {
                mass_kg: 88.0,
                height_m: 1.86,
                shoulder_width_m: 0.52,
                max_speed_mps: 9.4,
                acceleration_mps2: 9.4,
                strength: 62.0,
                agility: 92.0,
                throw_power: 40.0,
                throw_accuracy: 40.0,
                catching: 88.0,
                block_power: 56.0,
                tackle_power: 48.0,
                awareness: 82.0,
            },
            PositionGroup::TightEnd => PlayerAttributes {
                mass_kg: 114.0,
                height_m: 1.96,
                shoulder_width_m: 0.62,
                max_speed_mps: 8.2,
                acceleration_mps2: 8.0,
                strength: 84.0,
                agility: 75.0,
                throw_power: 40.0,
                throw_accuracy: 40.0,
                catching: 82.0,
                block_power: 80.0,
                tackle_power: 62.0,
                awareness: 80.0,
            },
            PositionGroup::OffensiveLine => PlayerAttributes {
                mass_kg: 143.0,
                height_m: 1.96,
                shoulder_width_m: 0.72,
                max_speed_mps: 6.4,
                acceleration_mps2: 6.4,
                strength: 92.0,
                agility: 60.0,
                throw_power: 30.0,
                throw_accuracy: 30.0,
                catching: 35.0,
                block_power: 90.0,
                tackle_power: 65.0,
                awareness: 82.0,
            },
            PositionGroup::DefensiveLine => PlayerAttributes {
                mass_kg: if matches!(self, Position::De) {
                    122.0
                } else {
                    140.0
                },
                height_m: 1.93,
                shoulder_width_m: 0.70,
                max_speed_mps: if matches!(self, Position::De) {
                    7.7
                } else {
                    6.7
                },
                acceleration_mps2: if matches!(self, Position::De) {
                    8.4
                } else {
                    6.8
                },
                strength: 91.0,
                agility: if matches!(self, Position::De) {
                    74.0
                } else {
                    62.0
                },
                throw_power: 30.0,
                throw_accuracy: 30.0,
                catching: 45.0,
                block_power: 85.0,
                tackle_power: 88.0,
                awareness: 80.0,
            },
            PositionGroup::Linebacker => PlayerAttributes {
                mass_kg: 109.0,
                height_m: 1.88,
                shoulder_width_m: 0.62,
                max_speed_mps: 8.5,
                acceleration_mps2: 8.6,
                strength: 84.0,
                agility: 82.0,
                throw_power: 35.0,
                throw_accuracy: 35.0,
                catching: 68.0,
                block_power: 74.0,
                tackle_power: 89.0,
                awareness: 84.0,
            },
            PositionGroup::DefensiveBack => PlayerAttributes {
                mass_kg: 90.0,
                height_m: 1.83,
                shoulder_width_m: 0.54,
                max_speed_mps: 9.3,
                acceleration_mps2: 9.5,
                strength: 66.0,
                agility: 91.0,
                throw_power: 35.0,
                throw_accuracy: 35.0,
                catching: 76.0,
                block_power: 55.0,
                tackle_power: 76.0,
                awareness: 83.0,
            },
            PositionGroup::SpecialTeams => PlayerAttributes {
                mass_kg: 90.0,
                height_m: 1.85,
                shoulder_width_m: 0.52,
                max_speed_mps: 7.5,
                acceleration_mps2: 7.6,
                strength: 62.0,
                agility: 74.0,
                throw_power: 50.0,
                throw_accuracy: 50.0,
                catching: 55.0,
                block_power: 40.0,
                tackle_power: 52.0,
                awareness: 80.0,
            },
        }
    }
}
