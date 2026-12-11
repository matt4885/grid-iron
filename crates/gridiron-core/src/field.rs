use crate::TeamSide;

/// Meters per yard (exact international yard).
pub const YARDS_TO_METERS: f32 = 0.9144;
pub const METERS_TO_YARDS: f32 = 1.0 / YARDS_TO_METERS;

/// Regulation American football field dimensions in yards.
pub const FIELD_PLAYABLE_YARDS: f32 = 100.0;
pub const ENDZONE_DEPTH_YARDS: f32 = 10.0;
pub const FIELD_TOTAL_LENGTH_YARDS: f32 = FIELD_PLAYABLE_YARDS + 2.0 * ENDZONE_DEPTH_YARDS;
pub const FIELD_WIDTH_YARDS: f32 = 53.333332;

/// Regulation dimensions in meters.
pub const FIELD_PLAYABLE_LENGTH_M: f32 = FIELD_PLAYABLE_YARDS * YARDS_TO_METERS;
pub const ENDZONE_DEPTH_M: f32 = ENDZONE_DEPTH_YARDS * YARDS_TO_METERS;
pub const FIELD_TOTAL_LENGTH_M: f32 = FIELD_TOTAL_LENGTH_YARDS * YARDS_TO_METERS;
pub const FIELD_WIDTH_M: f32 = FIELD_WIDTH_YARDS * YARDS_TO_METERS;
pub const FIELD_HALF_LENGTH_M: f32 = FIELD_TOTAL_LENGTH_M * 0.5;
pub const FIELD_HALF_WIDTH_M: f32 = FIELD_WIDTH_M * 0.5;

/// NFL-style hash mark offset from center (3.083 yd / ~2.82 m).
pub const HASH_OFFSET_M: f32 = 3.083 * YARDS_TO_METERS;

/// Goalpost geometry in meters (crossbar 10 ft high, uprights 18.5 ft apart, total height 35 ft).
pub const GOALPOST_CROSSBAR_HEIGHT_M: f32 = 3.048;
pub const GOALPOST_WIDTH_M: f32 = 5.6388;
pub const GOALPOST_UPRIGHT_TOP_M: f32 = 10.668;

#[inline]
pub fn yards_to_meters(yards: f32) -> f32 {
    yards * YARDS_TO_METERS
}

#[inline]
pub fn meters_to_yards(meters: f32) -> f32 {
    meters * METERS_TO_YARDS
}

/// Direction along the Z axis that `possession` is trying to advance toward.
/// Home drives toward `+Z`, Away drives toward `-Z`.
#[inline]
pub fn drive_direction(possession: TeamSide) -> f32 {
    match possession {
        TeamSide::Home => 1.0,
        TeamSide::Away => -1.0,
    }
}

/// Lateral "right" direction along X from the offense's perspective.
/// Facing `+Z` (Home), offense's right is `-X`; facing `-Z` (Away), offense's right is `+X`.
#[inline]
pub fn offense_right_x(possession: TeamSide) -> f32 {
    match possession {
        TeamSide::Home => -1.0,
        TeamSide::Away => 1.0,
    }
}

/// Convert absolute field yard (`0.0` = Home goal line, `50.0` = midfield, `100.0` = Away goal line)
/// into world Z meters.
#[inline]
pub fn abs_yard_to_z(abs_yard: f32) -> f32 {
    (abs_yard - 50.0) * YARDS_TO_METERS
}

/// Convert world Z meters into absolute field yard (`0.0` = Home goal line, `100.0` = Away goal line).
#[inline]
pub fn z_to_abs_yard(z: f32) -> f32 {
    (z * METERS_TO_YARDS) + 50.0
}

/// Convert offense-relative yard (`0.0` = own goal line, `100.0` = opponent goal line) to world Z meters.
#[inline]
pub fn offense_yard_to_z(offense_yard: f32, possession: TeamSide) -> f32 {
    let abs_yard = match possession {
        TeamSide::Home => offense_yard,
        TeamSide::Away => 100.0 - offense_yard,
    };
    abs_yard_to_z(abs_yard)
}

/// Convert world Z meters to offense-relative yard (`0.0` = own goal line, `100.0` = opponent goal line).
#[inline]
pub fn z_to_offense_yard(z: f32, possession: TeamSide) -> f32 {
    let abs_yard = z_to_abs_yard(z);
    match possession {
        TeamSide::Home => abs_yard,
        TeamSide::Away => 100.0 - abs_yard,
    }
}

/// Convert offense-local offset `(right_yd, forward_yd)` relative to `(0, los_offense_yard)`
/// into world `(x_m, z_m)`.
#[inline]
pub fn offense_local_to_world(
    los_offense_yard: f32,
    possession: TeamSide,
    right_yd: f32,
    forward_yd: f32,
) -> (f32, f32) {
    let x = right_yd * YARDS_TO_METERS * offense_right_x(possession);
    let z = offense_yard_to_z(los_offense_yard + forward_yd, possession);
    (x, z)
}

/// Convert offense-local vector `(right_yd, forward_yd)` into world `(dx_m, dz_m)`.
#[inline]
pub fn offense_delta_to_world(possession: TeamSide, right_yd: f32, forward_yd: f32) -> (f32, f32) {
    let dx = right_yd * YARDS_TO_METERS * offense_right_x(possession);
    let dz = forward_yd * YARDS_TO_METERS * drive_direction(possession);
    (dx, dz)
}

/// Check if a world `(x, z)` coordinate is outside the playing field + end zones.
#[inline]
pub fn is_out_of_bounds(x: f32, z: f32) -> bool {
    x.abs() >= FIELD_HALF_WIDTH_M || z.abs() >= FIELD_HALF_LENGTH_M
}

/// Check if a world `z` coordinate has crossed into the opponent's end zone (touchdown zone).
#[inline]
pub fn is_in_opponent_endzone(z: f32, possession: TeamSide) -> bool {
    let yd = z_to_offense_yard(z, possession);
    (100.0..=110.0).contains(&yd)
}

/// Check if a world `z` coordinate is in the offense's own end zone (safety zone).
#[inline]
pub fn is_in_own_endzone(z: f32, possession: TeamSide) -> bool {
    let yd = z_to_offense_yard(z, possession);
    (-10.0..=0.0).contains(&yd)
}

/// Human-readable yard-line text (e.g. `"OWN 25"`, `"50"`, `"OPP 14"`).
pub fn format_yard_line(offense_yard: f32) -> String {
    let rounded = offense_yard.round() as i32;
    if rounded <= 0 {
        "OWN GL".to_string()
    } else if rounded >= 100 {
        "OPP GL".to_string()
    } else if rounded == 50 {
        "50".to_string()
    } else if rounded < 50 {
        format!("OWN {rounded}")
    } else {
        format!("OPP {}", 100 - rounded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yard_meter_roundtrip_home_and_away() {
        for yd in [0.0, 25.0, 50.0, 75.0, 100.0] {
            let z_home = offense_yard_to_z(yd, TeamSide::Home);
            assert!((z_to_offense_yard(z_home, TeamSide::Home) - yd).abs() < 1e-4);

            let z_away = offense_yard_to_z(yd, TeamSide::Away);
            assert!((z_to_offense_yard(z_away, TeamSide::Away) - yd).abs() < 1e-4);
            assert!((z_home + z_away).abs() < 1e-4);
        }
    }

    #[test]
    fn endzone_and_oob_checks() {
        let td_z = offense_yard_to_z(103.0, TeamSide::Home);
        assert!(is_in_opponent_endzone(td_z, TeamSide::Home));
        assert!(!is_in_own_endzone(td_z, TeamSide::Home));
        assert!(!is_out_of_bounds(0.0, td_z));

        assert!(is_out_of_bounds(FIELD_HALF_WIDTH_M + 0.1, 0.0));
        assert!(is_out_of_bounds(0.0, FIELD_HALF_LENGTH_M + 0.1));
    }
}
