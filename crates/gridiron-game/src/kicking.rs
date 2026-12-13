use avian3d::prelude::LinearVelocity;
use bevy::prelude::*;
use gridiron_core::*;
use rand::Rng;

use crate::ball::{BallState, Football, PlayDeadMessage};
use crate::field::MatchState;
use crate::gamepad::GamepadFrameState;
use crate::officiating::OfficiatingState;
use crate::play::HuddleBreakState;
use crate::player::{horizontal_dir_to_yaw, ControlState, FootballPlayer, PlayPhase};
use crate::replay::GamePauseState;

pub struct KickingPlugin;

impl Plugin for KickingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WindState>()
            .init_resource::<KickMeterState>()
            .init_resource::<SpecialTeamsLiveState>()
            .init_resource::<LastBallPosition>()
            .add_message::<KickBallMessage>()
            .add_systems(Startup, spawn_kickoff_tee_visual)
            .add_systems(OnEnter(PlayPhase::PreSnap), reset_kick_meter_on_presnap)
            .add_systems(Update, sync_kickoff_tee_visual)
            .add_systems(
                Update,
                (
                    update_kick_controls_and_ai
                        .run_if(in_state(PlayPhase::PreSnap)),
                    advance_pending_kick_approach,
                    draw_kick_aim_preview
                        .run_if(in_state(PlayPhase::PreSnap)),
                )
                    .chain()
                    .run_if(in_state(GamePauseState::Running)),
            )
            .add_systems(
                FixedUpdate,
                check_upright_crossing_and_kick_dead.run_if(in_state(PlayPhase::LivePlay)),
            );
    }
}

/// Marker component for the 3D NFL rubber kickoff tee rendered on the turf during Kickoffs.
#[derive(Component)]
pub struct KickoffTeeVisual;

/// Active physical kicker run-up approach between meter release (or AI trigger) and ball impact.
#[derive(Debug, Clone)]
pub struct PendingKickApproach {
    pub kind: KickKind,
    pub launch_pos: Vec3,
    pub velocity: Vec3,
    pub is_onside: bool,
    pub start_pos: Vec3,
    pub plant_pos: Vec3,
    pub kick_fwd: Vec3,
    pub kick_right: Vec3,
    pub elapsed: f32,
    pub approach_dur: f32,
    pub strike_lead: f32,
    pub strike_started: bool,
    pub coverage_starts: Vec<(Entity, Vec3)>,
}

/// Live special-teams flags for the active kick play (onside kick & fair catch).
#[derive(Resource, Default, Debug, Clone)]
pub struct SpecialTeamsLiveState {
    pub is_onside_kick: bool,
    pub fair_catch_signaled: bool,
    pub touched_by_receiving: bool,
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
    pub pending_kick: Option<PendingKickApproach>,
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
            pending_kick: None,
        }
    }
}

/// Returns the ground-level XZ spot of the upright football for Kickoffs (on tee) and FG/PAT (held).
pub fn kick_ball_spot_xz(snap_kind: SnapKind, los_yd: f32, possession: TeamSide) -> Option<Vec3> {
    match snap_kind {
        SnapKind::Kickoff { .. } => Some(Vec3::new(0.0, 0.0, offense_yard_to_z(los_yd, possession))),
        SnapKind::FieldGoal | SnapKind::ExtraPointKick => Some(Vec3::new(
            0.0,
            0.0,
            offense_yard_to_z(los_yd - 7.0, possession),
        )),
        _ => None,
    }
}

fn spawn_kickoff_tee_visual(
    mut commands: Commands,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let root = commands
        .spawn((
            KickoffTeeVisual,
            Transform::default(),
            Visibility::Hidden,
        ))
        .id();

    let (Some(meshes), Some(materials)) = (meshes.as_deref_mut(), materials.as_deref_mut()) else {
        return;
    };

    let tee_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.96, 0.38, 0.06),
        perceptual_roughness: 0.72,
        reflectance: 0.28,
        ..default()
    });
    let base_mesh = meshes.add(Cylinder::new(0.115, 0.032));
    let riser_mesh = meshes.add(Cylinder::new(0.068, 0.070));
    let prong_mesh = meshes.add(Cuboid::new(0.022, 0.068, 0.044));
    let heel_mesh = meshes.add(Cuboid::new(0.048, 0.050, 0.026));

    commands.entity(root).with_children(|parent| {
        // Wide flared rubber turf pad
        parent.spawn((
            Mesh3d(base_mesh),
            MeshMaterial3d(tee_mat.clone()),
            Transform::from_xyz(0.0, 0.016, 0.0),
        ));
        // Tapered riser column
        parent.spawn((
            Mesh3d(riser_mesh),
            MeshMaterial3d(tee_mat.clone()),
            Transform::from_xyz(0.0, 0.058, 0.0),
        ));
        // Left & right cradle prongs gripping the lower cone of the football
        parent.spawn((
            Mesh3d(prong_mesh.clone()),
            MeshMaterial3d(tee_mat.clone()),
            Transform::from_xyz(-0.054, 0.098, 0.0)
                .with_rotation(Quat::from_rotation_z(0.22)),
        ));
        parent.spawn((
            Mesh3d(prong_mesh),
            MeshMaterial3d(tee_mat.clone()),
            Transform::from_xyz(0.054, 0.098, 0.0)
                .with_rotation(Quat::from_rotation_z(-0.22)),
        ));
        // Rear stability heel tab behind the football
        parent.spawn((
            Mesh3d(heel_mesh),
            MeshMaterial3d(tee_mat),
            Transform::from_xyz(0.0, 0.090, 0.050)
                .with_rotation(Quat::from_rotation_x(-0.18)),
        ));
    });
}

fn sync_kickoff_tee_visual(
    phase: Res<State<PlayPhase>>,
    match_state: Res<MatchState>,
    mut tee_q: Query<(&mut Transform, &mut Visibility), With<KickoffTeeVisual>>,
) {
    let Ok((mut tf, mut vis)) = tee_q.single_mut() else {
        return;
    };
    let show_tee = matches!(match_state.rules.snap_kind, SnapKind::Kickoff { .. })
        && matches!(
            *phase.get(),
            PlayPhase::PreSnap | PlayPhase::LivePlay | PlayPhase::PlayDead
        );
    if show_tee {
        let possession = match_state.rules.possession;
        let z = offense_yard_to_z(match_state.rules.line_of_scrimmage_yd, possession);
        let fwd = Vec3::new(0.0, 0.0, drive_direction(possession));
        tf.translation = Vec3::new(0.0, 0.0, z);
        tf.rotation = Quat::from_rotation_y(horizontal_dir_to_yaw(fwd));
        if *vis != Visibility::Inherited {
            *vis = Visibility::Inherited;
        }
    } else if *vis != Visibility::Hidden {
        *vis = Visibility::Hidden;
    }
}

#[derive(Resource, Default)]
pub struct LastBallPosition(pub Option<Vec3>);

fn reset_kick_meter_on_presnap(
    match_state: Res<MatchState>,
    control: Res<ControlState>,
    mut meter: ResMut<KickMeterState>,
    mut st_live: ResMut<SpecialTeamsLiveState>,
    mut last_pos: ResMut<LastBallPosition>,
) {
    *st_live = SpecialTeamsLiveState::default();
    meter.aim_yaw_offset = 0.0;
    meter.charging = false;
    meter.power = 0.0;
    meter.ramp_dir = 1.0;
    meter.pending_kick = None;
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
        KickKind::Punt => 9.8,
        KickKind::FieldGoal | KickKind::ExtraPoint => 7.0,
    };
    let launch_z = offense_yard_to_z(los_yd - spot_back_yd, kicking_team);
    let launch_y = match kind {
        KickKind::Punt => 0.72,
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

/// Computes the snapped/spotted football world position & rotation during `PendingKickApproach`:
/// - Field Goal / Extra Point: Long Snapper snaps from LOS -> Holder catches -> places upright on grass (`y = 0.145m`).
/// - Punt: Long Snapper snaps from LOS -> Punter catches -> drops football toward kicking foot.
/// - Kickoff: Football stays upright inside the 3D kickoff tee (`y = 0.195m`) until impact.
pub fn compute_kick_approach_ball_pose(
    approach: &PendingKickApproach,
    los_z: f32,
) -> (Vec3, Quat) {
    match approach.kind {
        KickKind::Kickoff => (
            Vec3::new(0.0, 0.195, los_z),
            Quat::from_rotation_x(std::f32::consts::FRAC_PI_2 * 0.88),
        ),
        KickKind::FieldGoal | KickKind::ExtraPoint => {
            let snap_end = 0.30_f32;
            let place_end = 0.44_f32;
            let start = Vec3::new(0.0, 0.24, los_z);
            let catch_pos = Vec3::new(approach.kick_right.x * 0.18, 0.74, approach.launch_pos.z);
            let spot_pos = Vec3::new(0.0, 0.145, approach.launch_pos.z);
            let hold_rot = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2 * 0.96);

            if approach.elapsed < snap_end {
                let u = (approach.elapsed / snap_end).clamp(0.0, 1.0);
                let arc_y = (u * std::f32::consts::PI).sin() * 0.26;
                let pos = start.lerp(catch_pos, u) + Vec3::Y * arc_y;
                let dir = (catch_pos - start).normalize_or_zero();
                let look = if dir.length_squared() > 0.01 {
                    Transform::IDENTITY.looking_to(dir, Vec3::Y).rotation
                } else {
                    Quat::IDENTITY
                };
                let rot = look * Quat::from_rotation_z(approach.elapsed * 22.0);
                (pos, rot)
            } else if approach.elapsed < place_end {
                let u = ((approach.elapsed - snap_end) / (place_end - snap_end)).clamp(0.0, 1.0);
                let ease = u * u * (3.0 - 2.0 * u);
                let pos = catch_pos.lerp(spot_pos, ease);
                let rot = Quat::IDENTITY.slerp(hold_rot, ease);
                (pos, rot)
            } else {
                (spot_pos, hold_rot)
            }
        }
        KickKind::Punt => {
            let snap_end = 0.34_f32;
            let start = Vec3::new(0.0, 0.24, los_z);
            let catch_pos = Vec3::new(
                0.0,
                1.05,
                approach.start_pos.z + approach.kick_fwd.z * 0.25,
            );
            let drop_pos = Vec3::new(0.0, 0.62, approach.launch_pos.z);

            if approach.elapsed < snap_end {
                let u = (approach.elapsed / snap_end).clamp(0.0, 1.0);
                let arc_y = (u * std::f32::consts::PI).sin() * 0.42;
                let pos = start.lerp(catch_pos, u) + Vec3::Y * arc_y;
                let dir = (catch_pos - start).normalize_or_zero();
                let look = if dir.length_squared() > 0.01 {
                    Transform::IDENTITY.looking_to(dir, Vec3::Y).rotation
                } else {
                    Quat::IDENTITY
                };
                let rot = look * Quat::from_rotation_z(approach.elapsed * 22.0);
                (pos, rot)
            } else {
                let u = ((approach.elapsed - snap_end)
                    / (approach.approach_dur - snap_end).max(0.05))
                .clamp(0.0, 1.0);
                let pos = catch_pos.lerp(drop_pos, u * u);
                let rot = Quat::from_rotation_x(0.25 * u);
                (pos, rot)
            }
        }
    }
}

fn build_pending_kick_approach(
    kind: KickKind,
    launch_pos: Vec3,
    velocity: Vec3,
    is_onside: bool,
    kicking_team: TeamSide,
    kicker_pos: Vec3,
    coverage_starts: Vec<(Entity, Vec3)>,
) -> PendingKickApproach {
    let kick_fwd = Vec3::new(0.0, 0.0, drive_direction(kicking_team));
    let kick_right = Vec3::new(offense_right_x(kicking_team), 0.0, 0.0);
    let (plant_pos, approach_dur, strike_lead) = match kind {
        KickKind::Kickoff => (
            Vec3::new(launch_pos.x, kicker_pos.y, launch_pos.z)
                - kick_fwd * 0.42
                - kick_right * 0.24,
            0.88,
            0.17,
        ),
        KickKind::FieldGoal | KickKind::ExtraPoint => (
            Vec3::new(launch_pos.x, kicker_pos.y, launch_pos.z)
                - kick_fwd * 0.42
                - kick_right * 0.24,
            0.72, // 0.30s long snap + 0.14s holder spot + kicker arrives for 0.72s strike!
            0.17,
        ),
        KickKind::Punt => (
            Vec3::new(launch_pos.x, kicker_pos.y, launch_pos.z) - kick_fwd * 0.42,
            0.54, // 0.34s long snap + 0.20s two-step punt drop & boom!
            0.17,
        ),
    };
    PendingKickApproach {
        kind,
        launch_pos,
        velocity,
        is_onside,
        start_pos: kicker_pos,
        plant_pos,
        kick_fwd,
        kick_right,
        elapsed: 0.0,
        approach_dur,
        strike_lead,
        strike_started: false,
        coverage_starts,
    }
}

fn update_kick_controls_and_ai(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    gp: Res<GamepadFrameState>,
    mut match_state: ResMut<MatchState>,
    control: Res<ControlState>,
    huddle_break: Res<HuddleBreakState>,
    officiating: Res<OfficiatingState>,
    wind: Res<WindState>,
    mut meter: ResMut<KickMeterState>,
    mut st_live: ResMut<SpecialTeamsLiveState>,
    mut next_phase: ResMut<NextState<PlayPhase>>,
    mut players: Query<(Entity, &mut FootballPlayer, &mut Transform, &mut LinearVelocity)>,
) {
    let Some(kind) = kick_kind_from_snap(match_state.rules.snap_kind) else {
        return;
    };

    // Never kick while teams are still breaking the huddle / jogging to their punt & return spots!
    if huddle_break.active || officiating.pending_decision.is_some() {
        return;
    }

    let kicking_team = match_state.rules.possession;
    let kicker_info = players
        .iter()
        .find(|(_, p, _, _)| {
            p.team == kicking_team && matches!(p.assignment, PlayAssignment::Kicker { .. })
        })
        .map(|(e, _, tf, _)| (e, tf.translation));

    let Some((_, kicker_pos)) = kicker_info else {
        return;
    };

    // While a Kickoff run-up approach is already running in PreSnap, lock out re-triggering.
    if meter.pending_kick.is_some() {
        return;
    }

    let dt = time.delta_secs();

    // Keep Holder kneeling squarely toward the hold spot and Kicker angled toward the ball pre-snap!
    if let Some(ball_spot) = kick_ball_spot_xz(
        match_state.rules.snap_kind,
        match_state.rules.line_of_scrimmage_yd,
        kicking_team,
    ) {
        for (_, mut p, mut tf, _) in &mut players {
            if p.team != kicking_team {
                continue;
            }
            if matches!(p.assignment, PlayAssignment::Holder)
                || matches!(p.assignment, PlayAssignment::Kicker { is_punt: false })
            {
                let to_ball = Vec3::new(
                    ball_spot.x - tf.translation.x,
                    0.0,
                    ball_spot.z - tf.translation.z,
                );
                if to_ball.length_squared() > 0.01 {
                    let yaw = horizontal_dir_to_yaw(to_ball.normalize());
                    p.facing_yaw = yaw;
                    tf.rotation = Quat::from_rotation_y(yaw);
                }
            }
        }
    }

    // Determine whether the user is kicking or AI should auto-kick
    let user_is_kicking = !control.ai_takes_over_controlled
        && control
            .controlled
            .and_then(|ce| players.get(ce).ok())
            .is_some_and(|(_, p, _, _)| p.team == kicking_team);

    let collect_coverage_starts = |players: &Query<(Entity, &mut FootballPlayer, &mut Transform, &mut LinearVelocity)>| -> Vec<(Entity, Vec3)> {
        if kind != KickKind::Kickoff {
            return Vec::new();
        }
        players
            .iter()
            .filter(|(_, p, _, _)| {
                p.team == kicking_team && matches!(p.assignment, PlayAssignment::KickCoverage { .. })
            })
            .map(|(e, _, tf, _)| (e, tf.translation))
            .collect()
    };

    if !user_is_kicking {
        let human_defending =
            control.user_team.is_some() && !control.ai_takes_over_controlled;
        if human_defending && keys.just_pressed(KeyCode::Space) {
            meter.ai_timer = meter.ai_timer.min(0.20);
        }

        // AI auto-aims (compensating gently for wind) and begins its snap / run-up after pre-kick cadence!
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
            // CPU late-game onside kick intelligence: trailing by <=11 with <2:30 left in Q4!
            let cpu_score = match kicking_team {
                TeamSide::Home => match_state.rules.home_score,
                TeamSide::Away => match_state.rules.away_score,
            };
            let opp_score = match kicking_team {
                TeamSide::Home => match_state.rules.away_score,
                TeamSide::Away => match_state.rules.home_score,
            };
            let cpu_wants_onside = kind == KickKind::Kickoff
                && match_state.rules.clock.quarter == 4
                && match_state.rules.clock.quarter_secs < 150.0
                && opp_score > cpu_score
                && opp_score - cpu_score <= 11;
            if cpu_wants_onside {
                match_state.rules.kickoff_is_onside = true;
            }
            let is_onside = kind == KickKind::Kickoff && match_state.rules.kickoff_is_onside;
            st_live.is_onside_kick = is_onside;
            st_live.fair_catch_signaled = false;
            st_live.touched_by_receiving = false;

            let wind_comp = -wind.velocity.x * 0.014 * drive_direction(kicking_team);
            let aim = if is_onside {
                if rng.random::<bool>() { 0.34 } else { -0.34 }
            } else {
                (wind_comp + rng.random_range(-0.045..0.045)).clamp(-0.35, 0.35)
            };
            let (loft_used, power) = if is_onside {
                (22.0, rng.random_range(0.18..0.28))
            } else {
                let p = match kind {
                    KickKind::Kickoff => rng.random_range(0.82..0.97),
                    KickKind::Punt => rng.random_range(0.78..0.95),
                    KickKind::ExtraPoint => rng.random_range(0.70..0.85),
                    KickKind::FieldGoal => rng.random_range(0.84..0.98),
                };
                (meter.loft_deg, p)
            };
            let (launch_pos, mut velocity) = compute_kick_launch_and_velocity(
                kind,
                match_state.rules.line_of_scrimmage_yd,
                kicking_team,
                aim,
                loft_used,
                power,
            );
            if is_onside {
                velocity *= 0.62;
            }
            let coverage_starts = collect_coverage_starts(&players);
            meter.pending_kick = Some(build_pending_kick_approach(
                kind,
                launch_pos,
                velocity,
                is_onside,
                kicking_team,
                kicker_pos,
                coverage_starts,
            ));
            // On FG / PAT / Punt, the ball is snapped live immediately so the OL blocks and Defense rushes on the snap!
            // On Kickoffs, the play stays in PreSnap until foot-to-ball contact on the tee.
            if kind != KickKind::Kickoff {
                match_state.last_headline = String::new();
                next_phase.set(PlayPhase::LivePlay);
            }
        }
        return;
    }

    // `O` or Gamepad `Y` toggles Onside Kick on Kickoff!
    if kind == KickKind::Kickoff && (keys.just_pressed(KeyCode::KeyO) || gp.north_just_pressed) {
        match_state.rules.toggle_onside_kick();
        match_state.last_headline = if match_state.rules.kickoff_is_onside {
            "ONSIDE KICK ARMED — MUST TRAVEL 10 YARDS! ([O/Y] CANCEL)".to_string()
        } else {
            "DEEP KICKOFF — AIM [A/D/L-STICK], HOLD [SPACE/LMB/A] TO KICK".to_string()
        };
    }

    // User KB/M & Gamepad Kick Controls: A/D or Left-Stick aim, W/S loft, Hold & Release Space/LMB/A/RT for power!
    let aim_rate = 0.72 * dt;
    if keys.pressed(KeyCode::KeyA) {
        meter.aim_yaw_offset = (meter.aim_yaw_offset + aim_rate).clamp(-0.45, 0.45);
    }
    if keys.pressed(KeyCode::KeyD) {
        meter.aim_yaw_offset = (meter.aim_yaw_offset - aim_rate).clamp(-0.45, 0.45);
    }
    if gp.left_stick.x.abs() > 0.05 {
        meter.aim_yaw_offset =
            (meter.aim_yaw_offset - gp.left_stick.x * aim_rate * 1.15).clamp(-0.45, 0.45);
    }
    if keys.pressed(KeyCode::KeyW) {
        meter.loft_deg = (meter.loft_deg + 16.0 * dt).clamp(24.0, 58.0);
    }
    if keys.pressed(KeyCode::KeyS) {
        meter.loft_deg = (meter.loft_deg - 16.0 * dt).clamp(24.0, 58.0);
    }
    if gp.left_stick.y.abs() > 0.05 {
        meter.loft_deg = (meter.loft_deg + gp.left_stick.y * 16.0 * dt).clamp(24.0, 58.0);
    }

    let trigger_held = keys.pressed(KeyCode::Space)
        || mouse.pressed(MouseButton::Left)
        || gp.south_pressed
        || gp.rt_pressed;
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
        // Release -> snap (FG/PAT/Punt -> immediate LivePlay!) or start angled Kickoff run-up!
        let mut rng = rand::rng();
        let accuracy_jitter = if meter.power >= 0.80 {
            rng.random_range(-0.015..0.015)
        } else {
            rng.random_range(-0.045..0.045)
        };
        let is_onside = kind == KickKind::Kickoff && match_state.rules.kickoff_is_onside;
        st_live.is_onside_kick = is_onside;
        st_live.fair_catch_signaled = false;
        st_live.touched_by_receiving = false;

        let (launch_pos, mut velocity) = compute_kick_launch_and_velocity(
            kind,
            match_state.rules.line_of_scrimmage_yd,
            kicking_team,
            meter.aim_yaw_offset + accuracy_jitter,
            if is_onside { 22.0 } else { meter.loft_deg },
            if is_onside {
                (0.16 + meter.power * 0.16).clamp(0.16, 0.32)
            } else {
                meter.power
            },
        );
        if is_onside {
            velocity *= 0.62;
        }
        meter.charging = false;
        meter.power = 0.0;
        let coverage_starts = collect_coverage_starts(&players);
        meter.pending_kick = Some(build_pending_kick_approach(
            kind,
            launch_pos,
            velocity,
            is_onside,
            kicking_team,
            kicker_pos,
            coverage_starts,
        ));
        if kind != KickKind::Kickoff {
            match_state.last_headline = String::new();
            next_phase.set(PlayPhase::LivePlay);
        }
    }
}

/// Runs in both `PreSnap` (Kickoff approach on tee) and `LivePlay` (FG / PAT / Punt live snap,
/// hold & kicker run-up while OL blocks and Defense rushes off the snap!).
fn advance_pending_kick_approach(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    mut match_state: ResMut<MatchState>,
    mut meter: ResMut<KickMeterState>,
    mut next_phase: ResMut<NextState<PlayPhase>>,
    mut kick_writer: MessageWriter<KickBallMessage>,
    mut players: Query<(Entity, &mut FootballPlayer, &mut Transform, &mut LinearVelocity)>,
) {
    if !matches!(*phase.get(), PlayPhase::PreSnap | PlayPhase::LivePlay) {
        meter.pending_kick = None;
        return;
    }

    let Some(mut approach) = meter.pending_kick.take() else {
        return;
    };

    let kicking_team = match_state.rules.possession;
    let kicker_e = players
        .iter()
        .find(|(_, p, _, _)| {
            p.team == kicking_team && matches!(p.assignment, PlayAssignment::Kicker { .. })
        })
        .map(|(e, _, _, _)| e);

    let Some(kicker_e) = kicker_e else {
        return;
    };

    let dt = time.delta_secs();
    approach.elapsed += dt;

    // Keep Holder locked squarely onto the hold spot while catching and spotting the snap!
    if matches!(approach.kind, KickKind::FieldGoal | KickKind::ExtraPoint) {
        for (_, mut p, mut tf, mut vel) in &mut players {
            if p.team == kicking_team && matches!(p.assignment, PlayAssignment::Holder) {
                vel.0.x = 0.0;
                vel.0.z = 0.0;
                let to_spot = Vec3::new(
                    approach.launch_pos.x - tf.translation.x,
                    0.0,
                    approach.launch_pos.z - tf.translation.z,
                );
                if to_spot.length_squared() > 0.01 {
                    let yaw = horizontal_dir_to_yaw(to_spot.normalize());
                    p.facing_yaw = yaw;
                    tf.rotation = Quat::from_rotation_y(yaw);
                }
            }
        }
    }

    // On FG/PAT, kicker triggers just after the long snap leaves the Center (0.10s);
    // on Punts, punter catches the long snap first (0.24s) before stepping into the kick!
    let run_delay = match approach.kind {
        KickKind::Kickoff => 0.0,
        KickKind::FieldGoal | KickKind::ExtraPoint => 0.10,
        KickKind::Punt => 0.24,
    };
    let frac = ((approach.elapsed - run_delay) / (approach.approach_dur - run_delay).max(0.05))
        .clamp(0.0, 1.0);
    let u = frac.powf(1.22);
    let arc_bow = if approach.kind == KickKind::Punt {
        0.0
    } else {
        (frac * std::f32::consts::PI).sin() * 0.14
    };
    let target_xz =
        approach.start_pos.lerp(approach.plant_pos, u) - approach.kick_right * arc_bow;

    if let Ok((_, mut kp, mut ktf, mut kvel)) = players.get_mut(kicker_e) {
        let prev = ktf.translation;
        let next = Vec3::new(target_xz.x, prev.y, target_xz.z);
        let step = next - prev;
        let horiz_step = Vec3::new(step.x, 0.0, step.z);
        let spd_vec = if dt > 1e-4 {
            (horiz_step / dt).clamp_length_max(9.0)
        } else {
            Vec3::ZERO
        };
        ktf.translation = next;
        kvel.0.x = spd_vec.x;
        kvel.0.z = spd_vec.z;

        // Face along the diagonal run-up, squaring hips slightly toward the kick line at plant!
        let move_dir = horiz_step.normalize_or_zero();
        let strike_dir = (approach.kick_fwd + approach.kick_right * 0.22).normalize_or_zero();
        let square_t = ((frac - 0.68) / 0.32).clamp(0.0, 1.0);
        let face_dir = if move_dir.length_squared() > 0.01 {
            move_dir.lerp(strike_dir, square_t).normalize_or_zero()
        } else {
            strike_dir
        };
        if face_dir.length_squared() > 0.01 {
            let yaw = horizontal_dir_to_yaw(face_dir);
            kp.facing_yaw = yaw;
            ktf.rotation = Quat::from_rotation_y(yaw);
        }

        let remaining = approach.approach_dur - approach.elapsed;
        if remaining <= approach.strike_lead && !approach.strike_started {
            approach.strike_started = true;
            kp.kick_anim_timer = 0.72;
        }
    }

    // On Kickoffs, the 10 coverage teammates jog up in sync with the kicker (staying legally behind the tee!)
    if approach.kind == KickKind::Kickoff {
        let drive_z = approach.kick_fwd.z;
        let legal_limit_z = approach.launch_pos.z - drive_z * 0.45;
        for &(ce, c_start) in &approach.coverage_starts {
            if let Ok((_, mut cp, mut ctf, mut cvel)) = players.get_mut(ce) {
                let prev = ctf.translation;
                let raw_z = c_start.z + drive_z * (2.65 * u);
                let clamped_z = if drive_z > 0.0 {
                    raw_z.min(legal_limit_z)
                } else {
                    raw_z.max(legal_limit_z)
                };
                let next = Vec3::new(c_start.x, prev.y, clamped_z);
                let dz = next.z - prev.z;
                ctf.translation = next;
                cvel.0.x = 0.0;
                cvel.0.z = if dt > 1e-4 {
                    (dz / dt).clamp(-6.5, 6.5)
                } else {
                    0.0
                };
                let yaw = horizontal_dir_to_yaw(approach.kick_fwd);
                cp.facing_yaw = yaw;
                ctf.rotation = Quat::from_rotation_y(yaw);
            }
        }
    }

    if approach.elapsed >= approach.approach_dur {
        kick_writer.write(KickBallMessage {
            launch_pos: approach.launch_pos,
            velocity: approach.velocity,
            kind: approach.kind,
        });
        match_state.last_headline = if approach.is_onside {
            "ONSIDE KICK!".to_string()
        } else {
            String::new()
        };
        if *phase.get() != PlayPhase::LivePlay {
            next_phase.set(PlayPhase::LivePlay);
        }
    } else {
        meter.pending_kick = Some(approach);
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
    if meter.pending_kick.is_some() {
        return;
    }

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

    #[test]
    fn kicker_approach_plants_left_and_behind_ball_for_both_teams() {
        for team in [TeamSide::Home, TeamSide::Away] {
            let (launch_pos, vel) =
                compute_kick_launch_and_velocity(KickKind::FieldGoal, 75.0, team, 0.0, 35.0, 0.9);
            let (kx, kz) = offense_local_to_world(75.0, team, -1.95, -9.85);
            let approach = build_pending_kick_approach(
                KickKind::FieldGoal,
                launch_pos,
                vel,
                false,
                team,
                Vec3::new(kx, 0.94, kz),
                Vec::new(),
            );
            let kick_fwd = Vec3::new(0.0, 0.0, drive_direction(team));
            let kick_right = Vec3::new(offense_right_x(team), 0.0, 0.0);
            let rel = approach.plant_pos - Vec3::new(launch_pos.x, 0.94, launch_pos.z);

            assert!(
                rel.dot(kick_fwd) < -0.35,
                "Plant spot must sit behind the held football for {team:?}"
            );
            assert!(
                rel.dot(kick_right) < -0.18,
                "Right-footed kicker plant spot must sit offense-left of the football for {team:?}"
            );
            assert!(approach.approach_dur > approach.strike_lead);
            assert!(approach.start_pos.distance(approach.plant_pos) > 2.2);
        }
    }

    #[test]
    fn kickoff_tee_shows_only_on_kickoffs_and_hides_on_field_goals() {
        let mut app = App::new();
        app.add_plugins(bevy::state::app::StatesPlugin)
            .init_state::<PlayPhase>()
            .init_resource::<MatchState>()
            .add_systems(Startup, spawn_kickoff_tee_visual)
            .add_systems(Update, sync_kickoff_tee_visual);

        app.world_mut()
            .resource_mut::<NextState<PlayPhase>>()
            .set(PlayPhase::PreSnap);
        {
            let mut ms = app.world_mut().resource_mut::<MatchState>();
            ms.rules.snap_kind = SnapKind::Kickoff { from_yard: 35.0 };
            ms.rules.possession = TeamSide::Home;
            ms.rules.line_of_scrimmage_yd = 35.0;
        }
        app.update();
        app.update();

        let (tf, vis) = app
            .world_mut()
            .query_filtered::<(&Transform, &Visibility), With<KickoffTeeVisual>>()
            .single(app.world())
            .expect("KickoffTeeVisual must be spawned");
        assert_eq!(*vis, Visibility::Inherited, "Kickoff tee must be visible on Kickoff");
        let expected_z = offense_yard_to_z(35.0, TeamSide::Home);
        assert!((tf.translation.z - expected_z).abs() < 0.05);

        // Switch to Field Goal: tee MUST hide (Holder holds the football directly on grass!)
        app.world_mut().resource_mut::<MatchState>().rules.snap_kind = SnapKind::FieldGoal;
        app.update();

        let vis_fg = app
            .world_mut()
            .query_filtered::<&Visibility, With<KickoffTeeVisual>>()
            .single(app.world())
            .expect("KickoffTeeVisual must exist");
        assert_eq!(*vis_fg, Visibility::Hidden, "Kickoff tee must hide on Field Goals");
    }

    #[test]
    fn field_goal_ball_snaps_from_los_to_holder_and_spots_upright_before_impact() {
        let los_yd = 75.0;
        let team = TeamSide::Home;
        let los_z = offense_yard_to_z(los_yd, team);
        let hold_z = offense_yard_to_z(los_yd - 7.0, team);
        let (launch_pos, vel) =
            compute_kick_launch_and_velocity(KickKind::FieldGoal, los_yd, team, 0.0, 35.0, 0.9);
        let (kx, kz) = offense_local_to_world(los_yd, team, -1.95, -9.85);
        let mut approach = build_pending_kick_approach(
            KickKind::FieldGoal,
            launch_pos,
            vel,
            false,
            team,
            Vec3::new(kx, 0.94, kz),
            Vec::new(),
        );

        // t=0.0: starts at Line of Scrimmage under the Long Snapper
        approach.elapsed = 0.0;
        let (p0, _) = compute_kick_approach_ball_pose(&approach, los_z);
        assert!((p0.z - los_z).abs() < 0.05);

        // t=0.15: mid-snap flying back in a low arc between LOS and Holder
        approach.elapsed = 0.15;
        let (p_mid, _) = compute_kick_approach_ball_pose(&approach, los_z);
        assert!(p_mid.y > 0.55, "Snapped ball should arc cleanly off turf, got y={}", p_mid.y);
        assert!((p_mid.z - (los_z + hold_z) * 0.5).abs() < 0.35);

        // t=0.50: caught and placed upright on the grass at the -7.0 hold spot BEFORE foot impact!
        approach.elapsed = 0.50;
        let (p_hold, rot_hold) = compute_kick_approach_ball_pose(&approach, los_z);
        assert!((p_hold.z - hold_z).abs() < 0.02);
        assert!((p_hold.x).abs() < 0.02);
        assert!((p_hold.y - 0.145).abs() < 0.01);
        let expected_rot = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2 * 0.96);
        assert!(rot_hold.dot(expected_rot).abs() > 0.999);
    }
}
