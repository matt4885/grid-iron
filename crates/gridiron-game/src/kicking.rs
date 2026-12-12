use bevy::prelude::*;
use gridiron_core::*;
use rand::Rng;

use crate::ball::{BallState, Football, PlayDeadMessage};
use crate::field::MatchState;
use crate::officiating::OfficiatingState;
use crate::play::HuddleBreakState;
use crate::player::{ControlState, FootballPlayer, PlayPhase};

pub struct KickingPlugin;

impl Plugin for KickingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WindState>()
            .init_resource::<KickMeterState>()
            .init_resource::<LastBallPosition>()
            .add_message::<KickBallMessage>()
            .add_systems(OnEnter(PlayPhase::PreSnap), reset_kick_meter_on_presnap)
            .add_systems(
                Update,
                (
                    update_kick_controls_and_ai,
                    draw_kick_aim_preview,
                )
                    .run_if(in_state(PlayPhase::PreSnap)),
            )
            .add_systems(
                FixedUpdate,
                check_upright_crossing_and_kick_dead.run_if(in_state(PlayPhase::LivePlay)),
            );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KickKind {
    Kickoff,
    Punt,
    FieldGoal,
    ExtraPoint,
}

#[derive(Message, Debug, Clone)]
pub struct KickBallMessage {
    pub launch_pos: Vec3,
    pub velocity: Vec3,
    pub kind: KickKind,
}

#[derive(Resource)]
pub struct WindState {
    pub velocity: Vec3,
    pub mph: f32,
    pub compass: &'static str,
}

impl Default for WindState {
    fn default() -> Self {
        let mut w = Self {
            velocity: Vec3::new(1.8, 0.0, 1.2),
            mph: 5.0,
            compass: "NE",
        };
        w.set_from_preset(WindPreset::Breezy);
        w
    }
}

impl WindState {
    pub fn set_from_preset(&mut self, preset: WindPreset) {
        let speed = preset.speed_mps();
        let mut rng = rand::rng();
        let angle = rng.random_range(0.0..std::f32::consts::TAU);
        self.velocity = Vec3::new(angle.cos() * speed, 0.0, angle.sin() * speed);
        self.mph = speed * 2.23694;
        let dirs = ["E", "NE", "N", "NW", "W", "SW", "S", "SE"];
        let idx = (((angle + std::f32::consts::FRAC_PI_8) / std::f32::consts::FRAC_PI_4)
            .rem_euclid(8.0)) as usize;
        self.compass = dirs[idx % 8];
    }

    pub fn label(&self) -> String {
        format!("WIND {:.0} MPH {}", self.mph, self.compass)
    }
}

#[derive(Resource)]
pub struct KickMeterState {
    pub aim_yaw_offset: f32,
    pub loft_deg: f32,
    pub charging: bool,
    pub power: f32,
    pub ramp_dir: f32,
    pub ai_timer: f32,
}

impl Default for KickMeterState {
    fn default() -> Self {
        Self {
            aim_yaw_offset: 0.0,
            loft_deg: 40.0,
            charging: false,
            power: 0.0,
            ramp_dir: 1.0,
            ai_timer: 1.2,
        }
    }
}

#[derive(Resource, Default)]
pub struct LastBallPosition(pub Option<Vec3>);

fn reset_kick_meter_on_presnap(
    match_state: Res<MatchState>,
    control: Res<ControlState>,
    mut meter: ResMut<KickMeterState>,
    mut last_pos: ResMut<LastBallPosition>,
) {
    meter.aim_yaw_offset = 0.0;
    meter.charging = false;
    meter.power = 0.0;
    meter.ramp_dir = 1.0;
    let human_defending_kick = control.user_team.is_some()
        && !control.ai_takes_over_controlled
        && control.user_team != Some(match_state.rules.possession);
    meter.ai_timer = if human_defending_kick
        && matches!(
            match_state.rules.snap_kind,
            SnapKind::Punt | SnapKind::FieldGoal | SnapKind::ExtraPointKick
        )
    {
        2.8
    } else {
        1.45
    };
    meter.loft_deg = match match_state.rules.snap_kind {
        SnapKind::Kickoff { .. } => 42.0,
        SnapKind::Punt => 48.0,
        SnapKind::FieldGoal | SnapKind::ExtraPointKick => 35.0,
        _ => 40.0,
    };
    last_pos.0 = None;
}

fn kick_kind_from_snap(snap: SnapKind) -> Option<KickKind> {
    match snap {
        SnapKind::Kickoff { .. } => Some(KickKind::Kickoff),
        SnapKind::Punt => Some(KickKind::Punt),
        SnapKind::FieldGoal => Some(KickKind::FieldGoal),
        SnapKind::ExtraPointKick => Some(KickKind::ExtraPoint),
        _ => None,
    }
}

fn compute_kick_launch_and_velocity(
    kind: KickKind,
    los_yd: f32,
    kicking_team: TeamSide,
    aim_yaw_offset: f32,
    loft_deg: f32,
    power: f32,
) -> (Vec3, Vec3) {
    let drive_z = drive_direction(kicking_team);
    let spot_back_yd = match kind {
        KickKind::Kickoff => 0.0,
        KickKind::Punt => 10.5,
        KickKind::FieldGoal | KickKind::ExtraPoint => 7.0,
    };
    let launch_z = offense_yard_to_z(los_yd - spot_back_yd, kicking_team);
    let launch_y = match kind {
        KickKind::Punt => 0.95,
        _ => 0.22,
    };
    let launch_pos = Vec3::new(0.0, launch_y, launch_z);

    let (min_spd, max_spd) = match kind {
        KickKind::Kickoff => (16.0, 29.5), // ~65 yd at full power
        KickKind::Punt => (15.0, 27.5),    // ~50 yd hangtime punt
        KickKind::FieldGoal | KickKind::ExtraPoint => (16.0, 31.0), // ~58 yd max FG range
    };
    let speed = min_spd + (max_spd - min_spd) * power.clamp(0.0, 1.0);
    let loft = loft_deg.to_radians();

    let base_dir = Vec3::new(0.0, 0.0, drive_z);
    let yawed = Quat::from_rotation_y(aim_yaw_offset) * base_dir;
    let horiz = yawed.normalize() * loft.cos();
    let vel = Vec3::new(horiz.x, loft.sin(), horiz.z) * speed;

    (launch_pos, vel)
}

fn update_kick_controls_and_ai(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut match_state: ResMut<MatchState>,
    control: Res<ControlState>,
    huddle_break: Res<HuddleBreakState>,
    officiating: Res<OfficiatingState>,
    wind: Res<WindState>,
    mut meter: ResMut<KickMeterState>,
    mut next_phase: ResMut<NextState<PlayPhase>>,
    mut kick_writer: MessageWriter<KickBallMessage>,
    players: Query<(Entity, &FootballPlayer)>,
) {
    let Some(kind) = kick_kind_from_snap(match_state.rules.snap_kind) else {
        return;
    };

    // Never kick while teams are still breaking the huddle / jogging to their punt & return spots!
    if huddle_break.active || officiating.pending_decision.is_some() {
        return;
    }

    let kicking_team = match_state.rules.possession;
    let kicker_exists = players.iter().any(|(_, p)| {
        p.team == kicking_team && matches!(p.assignment, PlayAssignment::Kicker { .. })
    });

    if !kicker_exists {
        return;
    }

    // Determine whether the user is kicking or AI should auto-kick
    let user_is_kicking = !control.ai_takes_over_controlled
        && control
            .controlled
            .and_then(|ce| players.get(ce).ok())
            .is_some_and(|(_, p)| p.team == kicking_team);

    let dt = time.delta_secs();

    if !user_is_kicking {
        let human_defending =
            control.user_team.is_some() && !control.ai_takes_over_controlled;
        if human_defending && keys.just_pressed(KeyCode::Space) {
            meter.ai_timer = meter.ai_timer.min(0.20);
        }

        // AI auto-aims (compensating gently for wind) and launches after clean pre-kick cadence!
        meter.ai_timer -= dt;
        if human_defending && meter.ai_timer > 0.0 {
            let rem = meter.ai_timer.max(0.0);
            let label = match kind {
                KickKind::Punt => "PUNT RETURN",
                KickKind::Kickoff => "KICK RETURN",
                KickKind::FieldGoal => "DEFEND FIELD GOAL",
                KickKind::ExtraPoint => "DEFEND EXTRA POINT",
            };
            match_state.last_headline = if rem > 0.7 {
                format!(
                    "{label} — KICK IN {rem:.1}s  |  [WASD] SHIFT  |  [B] PLAYBOOK  |  [SPACE] READY"
                )
            } else {
                format!("{label} — SNAP & KICK IMMINENT!")
            };
        }
        if meter.ai_timer <= 0.0 {
            let mut rng = rand::rng();
            let wind_comp = -wind.velocity.x * 0.014 * drive_direction(kicking_team);
            let aim = (wind_comp + rng.random_range(-0.045..0.045)).clamp(-0.35, 0.35);
            let power = match kind {
                KickKind::Kickoff => rng.random_range(0.82..0.97),
                KickKind::Punt => rng.random_range(0.78..0.95),
                KickKind::ExtraPoint => rng.random_range(0.70..0.85),
                KickKind::FieldGoal => rng.random_range(0.84..0.98),
            };
            let (launch_pos, velocity) = compute_kick_launch_and_velocity(
                kind,
                match_state.rules.line_of_scrimmage_yd,
                kicking_team,
                aim,
                meter.loft_deg,
                power,
            );
            kick_writer.write(KickBallMessage {
                launch_pos,
                velocity,
                kind,
            });
            match_state.last_headline.clear();
            next_phase.set(PlayPhase::LivePlay);
        }
        return;
    }

    // User KB/M Kick Controls: A/D aim, W/S loft, Hold & Release Space or LMB for power!
    // Positive rotation around +Y always turns counterclockwise (LEFT) from behind the kicker,
    // regardless of whether the offense is driving toward +Z or -Z!
    let aim_rate = 0.72 * dt;
    if keys.pressed(KeyCode::KeyA) {
        meter.aim_yaw_offset = (meter.aim_yaw_offset + aim_rate).clamp(-0.45, 0.45);
    }
    if keys.pressed(KeyCode::KeyD) {
        meter.aim_yaw_offset = (meter.aim_yaw_offset - aim_rate).clamp(-0.45, 0.45);
    }
    if keys.pressed(KeyCode::KeyW) {
        meter.loft_deg = (meter.loft_deg + 16.0 * dt).clamp(24.0, 58.0);
    }
    if keys.pressed(KeyCode::KeyS) {
        meter.loft_deg = (meter.loft_deg - 16.0 * dt).clamp(24.0, 58.0);
    }

    let trigger_held = keys.pressed(KeyCode::Space) || mouse.pressed(MouseButton::Left);
    if trigger_held {
        meter.charging = true;
        meter.power += meter.ramp_dir * dt * 1.15;
        if meter.power >= 1.0 {
            meter.power = 1.0;
            meter.ramp_dir = -1.0;
        } else if meter.power <= 0.15 {
            meter.power = 0.15;
            meter.ramp_dir = 1.0;
        }
    } else if meter.charging {
        // Release -> launch kick! Slight shank penalty if over-holding near bottom, crisp in 0.80..1.0 sweet spot
        let mut rng = rand::rng();
        let accuracy_jitter = if meter.power >= 0.80 {
            rng.random_range(-0.015..0.015)
        } else {
            rng.random_range(-0.045..0.045)
        };
        let (launch_pos, velocity) = compute_kick_launch_and_velocity(
            kind,
            match_state.rules.line_of_scrimmage_yd,
            kicking_team,
            meter.aim_yaw_offset + accuracy_jitter,
            meter.loft_deg,
            meter.power,
        );
        meter.charging = false;
        meter.power = 0.0;
        kick_writer.write(KickBallMessage {
            launch_pos,
            velocity,
            kind,
        });
        match_state.last_headline.clear();
        next_phase.set(PlayPhase::LivePlay);
    }
}

fn draw_kick_aim_preview(
    mut gizmos: Gizmos,
    match_state: Res<MatchState>,
    meter: Res<KickMeterState>,
) {
    let Some(kind) = kick_kind_from_snap(match_state.rules.snap_kind) else {
        return;
    };

    let power_preview = if meter.charging { meter.power } else { 0.85 };
    let (launch_pos, velocity) = compute_kick_launch_and_velocity(
        kind,
        match_state.rules.line_of_scrimmage_yd,
        match_state.rules.possession,
        meter.aim_yaw_offset,
        meter.loft_deg,
        power_preview,
    );

    let pts = sample_ballistic_arc(
        launch_pos.to_array(),
        velocity.to_array(),
        9.81,
        0.012,
        22,
        0.08,
    );

    let color = if meter.charging {
        Color::srgb(1.0, 0.82, 0.15)
    } else {
        Color::srgb(0.30, 0.95, 0.55)
    };
    for pair in pts.windows(2) {
        gizmos.line(Vec3::from_array(pair[0]), Vec3::from_array(pair[1]), color);
    }
}

/// Checks goalpost upright crossings for Field Goals & PATs, and dead/touchback kicks.
fn check_upright_crossing_and_kick_dead(
    match_state: Res<MatchState>,
    mut ball_state: ResMut<BallState>,
    mut last_pos: ResMut<LastBallPosition>,
    mut play_dead_writer: MessageWriter<PlayDeadMessage>,
    ball_query: Query<&Transform, With<Football>>,
) {
    let Ok(ball_tf) = ball_query.single() else {
        return;
    };
    let cur = ball_tf.translation;

    let BallState::KickInFlight {
        kicking_team,
        kind,
        flight_time,
        bounced,
        bounce_time,
        rest_time,
    } = *ball_state
    else {
        last_pos.0 = None;
        return;
    };

    let drive_z = drive_direction(kicking_team);
    let target_endline_z = drive_z * FIELD_HALF_LENGTH_M;

    if matches!(kind, KickKind::FieldGoal | KickKind::ExtraPoint) {
        if let Some(prev) = last_pos.0 {
            // Did the football segment cross the end-line plane?
            let prev_signed = (prev.z - target_endline_z) * drive_z;
            let cur_signed = (cur.z - target_endline_z) * drive_z;
            if prev_signed < 0.0 && cur_signed >= 0.0 {
                let denom = (cur.z - prev.z).abs().max(1e-4);
                let t = ((target_endline_z - prev.z) / (cur.z - prev.z)).clamp(0.0, 1.0);
                let _ = denom;
                let cross_x = prev.x + (cur.x - prev.x) * t;
                let cross_y = prev.y + (cur.y - prev.y) * t;
                let is_good = cross_x.abs() <= (GOALPOST_WIDTH_M * 0.5 - 0.06)
                    && cross_y >= GOALPOST_CROSSBAR_HEIGHT_M;

                *ball_state = BallState::Dead;
                let outcome = match (kind, is_good) {
                    (KickKind::FieldGoal, true) => PlayOutcome::FieldGoalGood,
                    (KickKind::FieldGoal, false) => PlayOutcome::FieldGoalMissed,
                    (KickKind::ExtraPoint, true) => PlayOutcome::ExtraPointGood,
                    (KickKind::ExtraPoint, false) => PlayOutcome::ExtraPointMissed,
                    _ => PlayOutcome::FieldGoalMissed,
                };
                play_dead_writer.write(PlayDeadMessage { outcome });
                return;
            }
        }

        // Fell short / bounced / timed out
        if (bounced && flight_time > 0.65) || flight_time > 5.0 || cur.x.abs() > FIELD_HALF_WIDTH_M + 2.0 {
            *ball_state = BallState::Dead;
            let outcome = if kind == KickKind::ExtraPoint {
                PlayOutcome::ExtraPointMissed
            } else {
                PlayOutcome::FieldGoalMissed
            };
            play_dead_writer.write(PlayDeadMessage { outcome });
            return;
        }
    } else {
        // Kickoff or Punt: out of back/side of end zone -> Touchback; out of sideline -> spotted where it went OOB!
        let off_yd = z_to_offense_yard(cur.z, kicking_team);
        if flight_time > 0.35 {
            if off_yd >= 100.0 && (bounced || cur.z.abs() >= FIELD_HALF_LENGTH_M || cur.x.abs() >= FIELD_HALF_WIDTH_M) {
                *ball_state = BallState::Dead;
                play_dead_writer.write(PlayDeadMessage {
                    outcome: PlayOutcome::Touchback,
                });
                return;
            }
            if cur.x.abs() >= FIELD_HALF_WIDTH_M {
                // Out of bounds along sideline
                let recv_yd = if kind == KickKind::Kickoff {
                    // Kickoff OOB penalty -> receiving team gets ball at own 40!
                    40.0
                } else {
                    (100.0 - off_yd).clamp(1.0, 99.0)
                };
                *ball_state = BallState::Dead;
                play_dead_writer.write(PlayDeadMessage {
                    outcome: PlayOutcome::KickReturnDownAt {
                        receiving_offense_yard: recv_yd,
                    },
                });
                return;
            }
            // Punt stays LIVE while bouncing/rolling on the turf so the receiving team can still
            // scoop & return it or the kicking team can run down and stop/down it!
            // Only blow dead automatically once it physically rolls to a complete stop (or 8.5s cap).
            if kind == KickKind::Punt && should_bounced_punt_blow_dead(bounced, bounce_time, rest_time)
            {
                let recv_yd = (100.0 - off_yd).clamp(1.0, 99.0);
                *ball_state = BallState::Dead;
                play_dead_writer.write(PlayDeadMessage {
                    outcome: PlayOutcome::KickReturnDownAt {
                        receiving_offense_yard: recv_yd,
                    },
                });
                return;
            }
        }
    }

    last_pos.0 = Some(cur);
    let _ = match_state;
}

/// Pure NFL Rule 9-4 helper: a bounced punt remains live while rolling on the field so the
/// receiving team can still pick it up or the punting team can down it, and only blows dead
/// automatically once it physically comes to rest on the turf (or hits a safety roll cap).
#[inline]
pub fn should_bounced_punt_blow_dead(bounced: bool, bounce_time: f32, rest_time: f32) -> bool {
    bounced && (rest_time >= 0.85 || bounce_time >= 8.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounced_punt_stays_live_while_rolling_and_only_ends_at_rest_or_timeout() {
        // First bounce after a 4.2s hangtime punt: MUST stay live so it rolls!
        assert!(!should_bounced_punt_blow_dead(true, 0.05, 0.0));
        assert!(!should_bounced_punt_blow_dead(true, 2.5, 0.0));
        assert!(!should_bounced_punt_blow_dead(true, 3.0, 0.4));

        // Comes to rest on turf -> dead at resting spot
        assert!(should_bounced_punt_blow_dead(true, 2.4, 0.90));
        // Safety cap if still trickling after 8.5s of rolling -> dead
        assert!(should_bounced_punt_blow_dead(true, 8.6, 0.0));
        // Unbounced kick in the air -> never dead from rest check
        assert!(!should_bounced_punt_blow_dead(false, 0.0, 2.0));
    }
}
