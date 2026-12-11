use bevy::prelude::*;
use gridiron_core::*;

use crate::ball::Football;
use crate::field::MatchState;
use crate::player::ragdoll::{ActiveRagdoll, RagdollPart};
use crate::player::{horizontal_dir_to_yaw, ControlState, FootballPlayer, PlayPhase};

pub struct CameraPlugin;

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CameraRig>()
            .add_systems(Startup, spawn_main_camera)
            .add_systems(OnEnter(PlayPhase::PreSnap), align_camera_on_presnap)
            .add_systems(Update, update_camera_transform);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CameraMode {
    #[default]
    ThirdPerson,
    FirstPerson,
    CoachCam,
}

impl CameraMode {
    pub fn next(self) -> Self {
        match self {
            CameraMode::ThirdPerson => CameraMode::FirstPerson,
            CameraMode::FirstPerson => CameraMode::CoachCam,
            CameraMode::CoachCam => CameraMode::ThirdPerson,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            CameraMode::ThirdPerson => "3RD PERSON",
            CameraMode::FirstPerson => "1ST PERSON",
            CameraMode::CoachCam => "COACH CAM (ALL-22)",
        }
    }
}

#[derive(Component)]
pub struct MainGameCamera;

#[derive(Resource)]
pub struct CameraRig {
    pub mode: CameraMode,
    pub yaw: f32,
    pub pitch: f32,
    pub coach_pan: Vec3,
    pub coach_zoom: f32,
    pub aim_zoom: bool,
    pub current_pos: Vec3,
    pub initialized: bool,
}

impl Default for CameraRig {
    fn default() -> Self {
        Self {
            mode: CameraMode::ThirdPerson,
            yaw: std::f32::consts::PI,
            pitch: -0.06,
            coach_pan: Vec3::ZERO,
            coach_zoom: 1.0,
            aim_zoom: false,
            current_pos: Vec3::new(0.0, 5.0, -32.0),
            initialized: false,
        }
    }
}

impl CameraRig {
    pub fn look_direction(&self) -> Vec3 {
        let rot = Quat::from_euler(EulerRot::YXZ, self.yaw, self.pitch, 0.0);
        (rot * Vec3::NEG_Z).normalize()
    }

    pub fn horizontal_forward(&self) -> Vec3 {
        Vec3::new(-self.yaw.sin(), 0.0, -self.yaw.cos()).normalize_or_zero()
    }

    pub fn horizontal_right(&self) -> Vec3 {
        Vec3::new(self.yaw.cos(), 0.0, -self.yaw.sin()).normalize_or_zero()
    }
}

fn spawn_main_camera(mut commands: Commands) {
    commands.spawn((
        MainGameCamera,
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            fov: 65.0_f32.to_radians(),
            ..default()
        }),
        Transform::from_xyz(0.0, 22.0, -36.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
}

fn align_camera_on_presnap(
    match_state: Res<MatchState>,
    control: Res<ControlState>,
    mut rig: ResMut<CameraRig>,
    players: Query<&FootballPlayer>,
) {
    let drive_z = drive_direction(match_state.rules.possession);
    let mut target_dir = Vec3::new(0.0, 0.0, drive_z);

    if let Some(ctrl_e) = control.controlled {
        if let Ok(p) = players.get(ctrl_e) {
            if p.team != match_state.rules.possession {
                target_dir = Vec3::new(0.0, 0.0, -drive_z);
            }
        }
    }

    rig.yaw = horizontal_dir_to_yaw(target_dir);
    rig.pitch = -0.04;
    rig.coach_pan = Vec3::ZERO;
    rig.initialized = false;
}

fn update_camera_transform(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    match_state: Res<MatchState>,
    control: Res<ControlState>,
    mut rig: ResMut<CameraRig>,
    mut cam_query: Query<(&mut Transform, &mut Projection), With<MainGameCamera>>,
    players: Query<
        (&FootballPlayer, &Transform, Option<&ActiveRagdoll>),
        (Without<MainGameCamera>, Without<RagdollPart>),
    >,
    ragdoll_tfs: Query<
        &Transform,
        (With<RagdollPart>, Without<MainGameCamera>, Without<FootballPlayer>),
    >,
    ball_query: Query<
        &Transform,
        (
            With<Football>,
            Without<MainGameCamera>,
            Without<FootballPlayer>,
            Without<RagdollPart>,
        ),
    >,
) {
    let Ok((mut cam_tf, mut projection)) = cam_query.single_mut() else {
        return;
    };
    let dt = time.delta_secs();

    // Dramatic panoramic SkyCam orbit inside the stadium bowl while on Match Setup screen
    if *phase.get() == PlayPhase::MatchSetup {
        let t = time.elapsed_secs() * 0.14;
        cam_tf.translation = Vec3::new(t.cos() * 26.0, 17.5, t.sin() * 44.0);
        cam_tf.look_at(Vec3::new(0.0, 5.5, 0.0), Vec3::Y);
        return;
    }

    if let Projection::Perspective(ref mut persp) = *projection {
        let target_fov = match rig.mode {
            CameraMode::CoachCam => 55.0_f32.to_radians(),
            _ if rig.aim_zoom => 48.0_f32.to_radians(),
            CameraMode::FirstPerson => 74.0_f32.to_radians(),
            CameraMode::ThirdPerson => 64.0_f32.to_radians(),
        };
        persp.fov = persp.fov.lerp(target_fov, (dt * 10.0).min(1.0));
    }

    let look_dir = rig.look_direction();
    let horiz_fwd = rig.horizontal_forward();
    let horiz_right = rig.horizontal_right();

    match rig.mode {
        CameraMode::ThirdPerson => {
            let target_pos = control
                .controlled
                .and_then(|e| players.get(e).ok())
                .map(|(p, tf, rag_opt)| {
                    if let Some(rag) = rag_opt {
                        if let Ok(ptf) = ragdoll_tfs.get(rag.pelvis_rb) {
                            return ptf.translation + Vec3::Y * 0.45;
                        }
                    }
                    tf.translation + Vec3::Y * (p.attributes.height_m * 0.35)
                })
                .unwrap_or(Vec3::new(0.0, 1.5, 0.0));

            let is_kick = match_state.rules.snap_kind.is_kick_play() && *phase.get() == PlayPhase::PreSnap;
            let dist = if is_kick {
                7.2
            } else if rig.aim_zoom {
                3.6
            } else {
                5.2
            };
            let height_off = if is_kick { 2.3 } else { 1.15 };
            let desired_cam_pos =
                target_pos - look_dir * dist + horiz_right * 0.55 + Vec3::Y * height_off;
            let clamped_cam_pos = Vec3::new(
                desired_cam_pos.x,
                desired_cam_pos.y.max(0.65),
                desired_cam_pos.z,
            );

            if !rig.initialized {
                rig.current_pos = clamped_cam_pos;
                rig.initialized = true;
            } else {
                rig.current_pos = rig.current_pos.lerp(clamped_cam_pos, (dt * 14.0).min(1.0));
            }

            let look_target = target_pos + look_dir * 24.0 + horiz_right * 0.25;
            cam_tf.translation = rig.current_pos;
            cam_tf.look_at(look_target, Vec3::Y);
        }

        CameraMode::FirstPerson => {
            if let Some((p, tf, rag_opt)) = control.controlled.and_then(|e| players.get(e).ok()) {
                let eye_pos = if let Some(rag) = rag_opt {
                    ragdoll_tfs
                        .get(rag.head_rb)
                        .map(|htf| htf.translation + horiz_fwd * 0.16)
                        .unwrap_or(tf.translation + Vec3::Y * 0.6)
                } else {
                    let eye_height = p.attributes.height_m * 0.40;
                    tf.translation + Vec3::Y * eye_height + horiz_fwd * 0.25
                };
                rig.current_pos = eye_pos;
                rig.initialized = true;
                cam_tf.translation = eye_pos;
                cam_tf.look_to(look_dir, Vec3::Y);
            }
        }

        CameraMode::CoachCam => {
            let drive_z = drive_direction(match_state.rules.possession);
            let ball_pos = ball_query
                .single()
                .map(|tf| tf.translation)
                .unwrap_or(Vec3::ZERO);

            let focus = Vec3::new(
                (ball_pos.x * 0.55).clamp(-16.0, 16.0),
                1.2,
                ball_pos.z + drive_z * 6.0,
            ) + rig.coach_pan;

            let zoom = rig.coach_zoom.clamp(0.55, 2.0);
            let desired_cam_pos = focus - Vec3::new(0.0, 0.0, drive_z * 21.0 * zoom)
                + Vec3::Y * (18.5 * zoom);

            if !rig.initialized {
                rig.current_pos = desired_cam_pos;
                rig.initialized = true;
            } else {
                rig.current_pos = rig.current_pos.lerp(desired_cam_pos, (dt * 6.0).min(1.0));
            }

            cam_tf.translation = rig.current_pos;
            cam_tf.look_at(focus, Vec3::Y);
        }
    }
}
