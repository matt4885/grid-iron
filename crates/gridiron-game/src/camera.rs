use bevy::asset::RenderAssetUsages;
use bevy::camera::Hdr;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::light::EnvironmentMapLight;
use bevy::post_process::bloom::{Bloom, BloomCompositeMode};
use bevy::prelude::*;
use bevy::render::render_resource::{
    Extent3d, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension,
};
use bevy::render::view::ColorGrading;
use gridiron_core::*;

use crate::ball::Football;
use crate::field::MatchState;
use crate::play::{huddle_center_world, HuddleBreakState};
use crate::player::mesh::PlayerVisualAssets;
use crate::player::ragdoll::{ActiveRagdoll, RagdollPart};
use crate::player::{
    horizontal_dir_to_yaw, ControlState, FootballPlayer, PlayPhase, RagdollBoneMap,
};
use crate::replay::{GamePauseState, ReplayCameraAngle, ReplayPlaybackState};
use crate::settings::GameSettings;

pub struct CameraPlugin;

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CameraRig>()
            .add_systems(Startup, spawn_main_camera)
            .add_systems(OnEnter(PlayPhase::PreSnap), align_camera_on_presnap)
            .add_systems(
                Update,
                (update_camera_transform, update_first_person_wrist_coach_arm).chain(),
            );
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

/// Root of the 3D First-Person QB Left Arm & Neoprene Wrist Coach rig attached to `MainGameCamera`
/// during `PlayPhase::PlayCall` so the player sees their team's jersey sleeve, forearm, wristband,
/// and gloved hand raised in front of them inside the huddle.
#[derive(Component)]
pub struct FirstPersonWristCoachRig;

#[derive(Component, Clone, Copy)]
enum WristArmPart {
    JerseySleeve,
    AccentTrim,
    Skin,
}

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

/// Generates a procedural 6-face stadium reflection cubemap (sky dome + 4 corner stadium floodlight
/// specular hotspots + subtle green turf ground bounce) so metallic helmets, facemasks, visors,
/// and wet turf get realistic PBR reflections!
fn create_stadium_env_cubemap(images: &mut Assets<Image>, size: u32, sharp_lights: bool) -> Handle<Image> {
    let mut data = vec![0u8; (size * size * 6 * 4) as usize];
    // Four stadium floodlight tower directions in the upper hemisphere
    let flood_dirs = [
        Vec3::new(0.55, 0.62, 0.56).normalize(),
        Vec3::new(-0.55, 0.62, 0.56).normalize(),
        Vec3::new(0.55, 0.62, -0.56).normalize(),
        Vec3::new(-0.55, 0.62, -0.56).normalize(),
    ];
    let sun_dir = Vec3::new(0.45, 0.78, 0.36).normalize();

    for face in 0..6u32 {
        for py in 0..size {
            for px in 0..size {
                let u = ((px as f32 + 0.5) / size as f32) * 2.0 - 1.0;
                let v = ((py as f32 + 0.5) / size as f32) * 2.0 - 1.0;
                // Standard cube-face basis (+X, -X, +Y, -Y, +Z, -Z)
                let dir = match face {
                    0 => Vec3::new(1.0, -v, -u),
                    1 => Vec3::new(-1.0, -v, u),
                    2 => Vec3::new(u, 1.0, v),
                    3 => Vec3::new(u, -1.0, -v),
                    4 => Vec3::new(u, -v, 1.0),
                    _ => Vec3::new(-u, -v, -1.0),
                }
                .normalize();

                let y = dir.y;
                let mut col = if y >= 0.0 {
                    // Horizon haze -> crisp stadium sky zenith
                    let horizon = Vec3::new(0.72, 0.80, 0.90);
                    let zenith = Vec3::new(0.24, 0.48, 0.84);
                    horizon.lerp(zenith, y.powf(0.55))
                } else {
                    // Lower hemisphere: stadium bowl walls near horizon -> subtle green turf bounce below
                    let bowl = Vec3::new(0.32, 0.34, 0.36);
                    let turf = Vec3::new(0.14, 0.30, 0.14);
                    bowl.lerp(turf, (-y).powf(0.65))
                };

                // Specular sun + 4 corner stadium floodlight highlights (for crisp helmet reflections!)
                let exp_sun = if sharp_lights { 48.0 } else { 5.0 };
                let exp_flood = if sharp_lights { 64.0 } else { 6.0 };
                let sun_glint = dir.dot(sun_dir).max(0.0).powf(exp_sun);
                col += Vec3::new(1.0, 0.96, 0.86) * sun_glint * if sharp_lights { 0.85 } else { 0.30 };
                for &fd in &flood_dirs {
                    let g = dir.dot(fd).max(0.0).powf(exp_flood);
                    col += Vec3::new(1.0, 0.95, 0.84) * g * if sharp_lights { 0.55 } else { 0.18 };
                }

                let idx = (((face * size + py) * size + px) * 4) as usize;
                data[idx] = (col.x.clamp(0.0, 1.0) * 255.0) as u8;
                data[idx + 1] = (col.y.clamp(0.0, 1.0) * 255.0) as u8;
                data[idx + 2] = (col.z.clamp(0.0, 1.0) * 255.0) as u8;
                data[idx + 3] = 255;
            }
        }
    }

    let mut img = Image::new(
        Extent3d {
            width: size,
            height: size * 6,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    let _ = img.reinterpret_stacked_2d_as_array(6);
    img.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::Cube),
        ..default()
    });
    images.add(img)
}

fn spawn_main_camera(
    mut commands: Commands,
    mut images: Option<ResMut<Assets<Image>>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let mut grading = ColorGrading::default();
    grading.global.post_saturation = 1.07;
    grading.global.exposure = 0.08;

    let mut cam = commands.spawn((
        MainGameCamera,
        Camera3d::default(),
        Hdr,
        Msaa::Sample4,
        Tonemapping::AcesFitted,
        grading,
        Bloom {
            intensity: 0.14,
            low_frequency_boost: 0.55,
            low_frequency_boost_curvature: 0.85,
            high_pass_frequency: 0.9,
            composite_mode: BloomCompositeMode::EnergyConserving,
            ..default()
        },
        Projection::Perspective(PerspectiveProjection {
            fov: 65.0_f32.to_radians(),
            ..default()
        }),
        Transform::from_xyz(0.0, 22.0, -36.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    if let Some(ref mut imgs) = images {
        let diffuse_map = create_stadium_env_cubemap(imgs, 16, false);
        let specular_map = create_stadium_env_cubemap(imgs, 48, true);
        cam.insert(EnvironmentMapLight {
            diffuse_map,
            specular_map,
            intensity: 480.0,
            ..default()
        });
    }

    // Spawn First-Person 3D QB Left Forearm + Team Sleeve + Neoprene Wrist Coach + Gloved Hand
    // as a child of the camera (hidden except during First-Person PlayCall inside the huddle).
    let neoprene_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.08, 0.09, 0.11),
        perceptual_roughness: 0.82,
        metallic: 0.04,
        ..default()
    });
    let tape_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.92, 0.93, 0.95),
        perceptual_roughness: 0.85,
        ..default()
    });
    let glove_palm_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.14, 0.15, 0.18),
        perceptual_roughness: 0.55,
        metallic: 0.08,
        ..default()
    });
    let fallback_jersey = materials.add(StandardMaterial {
        base_color: Color::srgb(0.10, 0.22, 0.45),
        perceptual_roughness: 0.70,
        ..default()
    });
    let fallback_accent = materials.add(StandardMaterial {
        base_color: Color::srgb(0.92, 0.76, 0.20),
        perceptual_roughness: 0.50,
        ..default()
    });
    let fallback_skin = materials.add(StandardMaterial {
        base_color: Color::srgb(0.62, 0.44, 0.31),
        perceptual_roughness: 0.76,
        ..default()
    });

    let sleeve_mesh = meshes.add(Cylinder::new(0.068, 0.26));
    let cuff_ring_mesh = meshes.add(Cylinder::new(0.070, 0.022));
    let forearm_mesh = meshes.add(Cylinder::new(0.046, 0.44));
    let wrist_coach_mesh = meshes.add(Cuboid::new(0.30, 0.085, 0.105));
    let coach_trim_mesh = meshes.add(Cylinder::new(0.053, 0.014));
    let wrist_tape_mesh = meshes.add(Cylinder::new(0.045, 0.036));
    let palm_mesh = meshes.add(Cuboid::new(0.092, 0.048, 0.078));
    let finger_mesh = meshes.add(Capsule3d::new(0.010, 0.044));
    let thumb_mesh = meshes.add(Capsule3d::new(0.011, 0.038));

    let z_to_x = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);

    cam.with_children(|parent| {
        parent
            .spawn((
                FirstPersonWristCoachRig,
                Transform::from_xyz(0.0, -0.245, -0.44)
                    .with_rotation(Quat::from_euler(EulerRot::YXZ, -0.05, 0.16, 0.04)),
                Visibility::Hidden,
            ))
            .with_children(|arm| {
                // Team jersey left sleeve sweeping in from bottom-left shoulder
                arm.spawn((
                    WristArmPart::JerseySleeve,
                    Mesh3d(sleeve_mesh),
                    MeshMaterial3d(fallback_jersey),
                    Transform::from_xyz(-0.33, -0.025, 0.035)
                        .with_rotation(Quat::from_euler(EulerRot::XYZ, 0.0, 0.22, 1.38)),
                ));
                // Team accent sleeve hem stripe
                arm.spawn((
                    WristArmPart::AccentTrim,
                    Mesh3d(cuff_ring_mesh),
                    MeshMaterial3d(fallback_accent.clone()),
                    Transform::from_xyz(-0.225, -0.005, 0.012)
                        .with_rotation(Quat::from_euler(EulerRot::XYZ, 0.0, 0.14, 1.44)),
                ));
                // Forearm bridging sleeve -> wrist coach -> wrist
                arm.spawn((
                    WristArmPart::Skin,
                    Mesh3d(forearm_mesh),
                    MeshMaterial3d(fallback_skin),
                    Transform::from_xyz(0.0, 0.0, 0.0).with_rotation(z_to_x),
                ));
                // Black neoprene QB wrist coach cuff wrapped around forearm
                arm.spawn((
                    Mesh3d(wrist_coach_mesh),
                    MeshMaterial3d(neoprene_mat),
                    Transform::from_xyz(-0.01, 0.008, 0.005),
                ));
                // Team-colored left & right elastic edge trims on the wristband
                arm.spawn((
                    WristArmPart::AccentTrim,
                    Mesh3d(coach_trim_mesh.clone()),
                    MeshMaterial3d(fallback_accent.clone()),
                    Transform::from_xyz(-0.162, 0.002, 0.0).with_rotation(z_to_x),
                ));
                arm.spawn((
                    WristArmPart::AccentTrim,
                    Mesh3d(coach_trim_mesh),
                    MeshMaterial3d(fallback_accent.clone()),
                    Transform::from_xyz(0.142, 0.002, 0.0).with_rotation(z_to_x),
                ));
                // White athletic wrist tape just past the wristband
                arm.spawn((
                    Mesh3d(wrist_tape_mesh),
                    MeshMaterial3d(tape_mat),
                    Transform::from_xyz(0.188, 0.0, 0.0).with_rotation(z_to_x),
                ));
                // Gloved left hand resting naturally on the right side
                arm.spawn((
                    Mesh3d(palm_mesh),
                    MeshMaterial3d(glove_palm_mat.clone()),
                    Transform::from_xyz(0.255, 0.004, -0.006)
                        .with_rotation(Quat::from_euler(EulerRot::XYZ, 0.20, -0.18, -0.08)),
                ));
                // Team-colored glove backhand accent patch
                arm.spawn((
                    WristArmPart::AccentTrim,
                    Mesh3d(meshes.add(Cuboid::new(0.068, 0.016, 0.056))),
                    MeshMaterial3d(fallback_accent),
                    Transform::from_xyz(0.252, 0.025, -0.006)
                        .with_rotation(Quat::from_euler(EulerRot::XYZ, 0.20, -0.18, -0.08)),
                ));
                // Four gently relaxed fingers + thumb on the gloved hand
                for (i, z_off) in [-0.028_f32, -0.010, 0.009, 0.027].into_iter().enumerate() {
                    let curl = 0.28 + (i as f32) * 0.06;
                    arm.spawn((
                        Mesh3d(finger_mesh.clone()),
                        MeshMaterial3d(glove_palm_mat.clone()),
                        Transform::from_xyz(0.312, -0.002 - (i as f32) * 0.003, z_off - 0.012)
                            .with_rotation(Quat::from_euler(EulerRot::XYZ, 0.15, -0.22, 1.57 - curl)),
                    ));
                }
                arm.spawn((
                    Mesh3d(thumb_mesh),
                    MeshMaterial3d(glove_palm_mat),
                    Transform::from_xyz(0.268, 0.016, -0.052)
                        .with_rotation(Quat::from_euler(EulerRot::XYZ, 0.55, 0.40, 1.10)),
                ));
            });
    });
}

fn update_first_person_wrist_coach_arm(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    pause_state: Option<Res<State<GamePauseState>>>,
    match_state: Res<MatchState>,
    rig: Res<CameraRig>,
    control: Res<ControlState>,
    visuals: Res<PlayerVisualAssets>,
    players: Query<&FootballPlayer>,
    mut arm_root: Query<(&mut Visibility, &mut Transform), With<FirstPersonWristCoachRig>>,
    mut parts: Query<(&WristArmPart, &mut MeshMaterial3d<StandardMaterial>)>,
) {
    let in_replay = pause_state
        .as_deref()
        .is_some_and(|ps| *ps.get() == GamePauseState::InstantReplay);
    let show = !in_replay
        && *phase.get() == PlayPhase::PlayCall
        && rig.mode == CameraMode::FirstPerson
        && !control.ai_takes_over_controlled;

    if let Ok((mut vis, mut tf)) = arm_root.single_mut() {
        let desired = if show {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != desired {
            *vis = desired;
        }
        if !show {
            return;
        }
        // Subtle organic breathing sway while holding the forearm/wristband up in the huddle
        let t = time.elapsed_secs();
        tf.translation = Vec3::new(
            (t * 0.95).sin() * 0.003,
            -0.185 + (t * 1.85).sin() * 0.0035,
            -0.37,
        );
    } else {
        return;
    }

    let team = control
        .controlled
        .and_then(|e| players.get(e).ok())
        .map(|p| p.team)
        .or(control.user_team)
        .unwrap_or(match_state.rules.possession);
    let uniform = visuals.uniforms(team);
    let skin_mat = visuals.skin_tones.first().cloned();

    for (part, mut mat) in &mut parts {
        match part {
            WristArmPart::JerseySleeve => {
                if mat.0 != uniform.jersey {
                    mat.0 = uniform.jersey.clone();
                }
            }
            WristArmPart::AccentTrim => {
                if mat.0 != uniform.accent {
                    mat.0 = uniform.accent.clone();
                }
            }
            WristArmPart::Skin => {
                if let Some(ref sm) = skin_mat {
                    if mat.0 != *sm {
                        mat.0 = sm.clone();
                    }
                }
            }
        }
    }
}

/// Aligns camera yaw & pitch downfield toward the opposing side of the line of scrimmage.
pub fn align_camera_for_side(
    rig: &mut CameraRig,
    possession: TeamSide,
    viewer_team: Option<TeamSide>,
) {
    let drive_z = drive_direction(possession);
    let target_dir = match viewer_team {
        Some(t) if t != possession => Vec3::new(0.0, 0.0, -drive_z),
        _ => Vec3::new(0.0, 0.0, drive_z),
    };
    rig.yaw = horizontal_dir_to_yaw(target_dir);
    rig.pitch = -0.04;
    rig.coach_pan = Vec3::ZERO;
    rig.initialized = false;
}

fn align_camera_on_presnap(
    match_state: Res<MatchState>,
    control: Res<ControlState>,
    huddle_break: Res<HuddleBreakState>,
    mut rig: ResMut<CameraRig>,
    players: Query<&FootballPlayer>,
) {
    if huddle_break.pending_break_from_huddle || huddle_break.active {
        // Keep smooth camera continuity as the QB / defender breaks out of the huddle!
        rig.pitch = -0.04;
        return;
    }
    let viewer_team = control.user_team.or_else(|| {
        control
            .controlled
            .and_then(|e| players.get(e).ok())
            .map(|p| p.team)
    });
    align_camera_for_side(&mut rig, match_state.rules.possession, viewer_team);
}

fn update_camera_transform(
    time: Res<Time>,
    real_time: Res<Time<Real>>,
    phase: Res<State<PlayPhase>>,
    pause_state: Option<Res<State<GamePauseState>>>,
    replay_playback: Option<Res<ReplayPlaybackState>>,
    settings: Option<Res<GameSettings>>,
    match_state: Res<MatchState>,
    control: Res<ControlState>,
    mut rig: ResMut<CameraRig>,
    mut cam_query: Query<(&mut Transform, &mut Projection), With<MainGameCamera>>,
    players: Query<
        (
            &FootballPlayer,
            &Transform,
            &RagdollBoneMap,
            Option<&ActiveRagdoll>,
        ),
        (Without<MainGameCamera>, Without<RagdollPart>),
    >,
    bone_gtfs: Query<
        &GlobalTransform,
        (
            Without<MainGameCamera>,
            Without<FootballPlayer>,
            Without<RagdollPart>,
        ),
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

    // Instant Replay cinematic camera (driven by Real time while Virtual/Physics time are paused!)
    if pause_state
        .as_deref()
        .is_some_and(|ps| *ps.get() == GamePauseState::InstantReplay)
    {
        if let Some(rp) = replay_playback.as_deref() {
            let focus = rp.focus_ball_pos + Vec3::Y * 0.8;
            let rdt = real_time.delta_secs();
            let desired_pos = match rp.camera_angle {
                ReplayCameraAngle::OrbitBall => {
                    let yaw = rp.orbit_yaw;
                    let pitch = rp.orbit_pitch.clamp(0.12, 1.1);
                    let dist = rp.orbit_dist;
                    focus
                        + Vec3::new(
                            yaw.cos() * pitch.cos() * dist,
                            pitch.sin() * dist + 1.8,
                            yaw.sin() * pitch.cos() * dist,
                        )
                }
                ReplayCameraAngle::SidelineTv => Vec3::new(28.0, 11.5, focus.z - 2.0),
                ReplayCameraAngle::EndzoneAll22 => {
                    let dz = drive_direction(match_state.rules.possession);
                    Vec3::new(focus.x * 0.4, 15.5, focus.z - dz * 24.0)
                }
                ReplayCameraAngle::FreeCam => rp.free_pos,
            };
            let blend = (rdt * 8.0).min(1.0);
            cam_tf.translation = cam_tf.translation.lerp(desired_pos, blend);
            cam_tf.look_at(focus, Vec3::Y);
            if let Projection::Perspective(ref mut persp) = *projection {
                persp.fov = 56.0_f32.to_radians();
            }
            return;
        }
    }

    let fov_deg = settings.as_deref().map_or(65.0, |s| s.fov_deg);
    let fov_offset_deg = fov_deg - 65.0;

    // Dramatic panoramic SkyCam orbit inside the stadium bowl while on Match Setup / Season Hub
    if matches!(*phase.get(), PlayPhase::MatchSetup | PlayPhase::SeasonHub) {
        let t = time.elapsed_secs() * 0.14;
        cam_tf.translation = Vec3::new(t.cos() * 26.0, 17.5, t.sin() * 44.0);
        cam_tf.look_at(Vec3::new(0.0, 5.5, 0.0), Vec3::Y);
        if let Projection::Perspective(ref mut persp) = *projection {
            persp.fov = persp
                .fov
                .lerp(fov_deg.clamp(55.0, 90.0).to_radians(), (dt * 10.0).min(1.0));
        }
        return;
    }

    if let Projection::Perspective(ref mut persp) = *projection {
        let base_fov_deg = match rig.mode {
            CameraMode::CoachCam => 55.0,
            CameraMode::FirstPerson if rig.aim_zoom => 52.0,
            _ if rig.aim_zoom => 48.0,
            CameraMode::FirstPerson => 76.0,
            CameraMode::ThirdPerson => 64.0,
        };
        let target_fov = (base_fov_deg + fov_offset_deg).clamp(38.0, 105.0).to_radians();
        persp.fov = persp.fov.lerp(target_fov, (dt * 10.0).min(1.0));
        persp.near = match rig.mode {
            CameraMode::FirstPerson => 0.06,
            _ => 0.1,
        };
    }

    // Huddle framing during PlayCall:
    // - FirstPerson: inside the QB/captain's eyes looking directly at all 10 huddled teammates!
    // - ThirdPerson: tight cinematic behind-the-huddle framing keeping all 11 players visible above the dock!
    // - CoachCam: elevated All-22 view showing both huddles across the Line of Scrimmage!
    if *phase.get() == PlayPhase::PlayCall {
        let possession = match_state.rules.possession;
        let los_yd = match_state.rules.line_of_scrimmage_yd;
        let drive_z = drive_direction(possession);
        let user_on_offense = control.user_team.is_none_or(|t| t == possession);

        match rig.mode {
            CameraMode::FirstPerson => {
                let look_dir = rig.look_direction();
                let horiz_fwd = rig.horizontal_forward();
                if let Some((p, tf, bone_map, _)) =
                    control.controlled.and_then(|e| players.get(e).ok())
                {
                    let base_eye = if let Some(head_world) = bone_map
                        .head
                        .and_then(|he| bone_gtfs.get(he).ok())
                        .map(|gtf| gtf.translation())
                    {
                        head_world + Vec3::Y * (0.14 * p.build_scale.y) + horiz_fwd * 0.10
                    } else {
                        let eye_height = p.attributes.height_m * 0.42;
                        tf.translation + Vec3::Y * eye_height + horiz_fwd * 0.16
                    };
                    let breath = (time.elapsed_secs() * 1.8).sin() * 0.008;
                    let clamped_eye =
                        Vec3::new(base_eye.x, (base_eye.y + breath).max(0.28), base_eye.z);
                    if !rig.initialized || rig.current_pos.distance_squared(clamped_eye) > 6.0 {
                        rig.current_pos = clamped_eye;
                        rig.initialized = true;
                    } else {
                        rig.current_pos = rig.current_pos.lerp(clamped_eye, (dt * 18.0).min(1.0));
                    }
                    cam_tf.translation = rig.current_pos;
                    cam_tf.look_to(look_dir, Vec3::Y);
                }
            }
            CameraMode::ThirdPerson => {
                let huddle_center = huddle_center_world(los_yd, possession, user_on_offense);
                let fwd_dir = Vec3::new(0.0, 0.0, if user_on_offense { drive_z } else { -drive_z });
                let right_dir = Vec3::new(
                    if user_on_offense {
                        offense_right_x(possession)
                    } else {
                        -offense_right_x(possession)
                    },
                    0.0,
                    0.0,
                );
                let sway = (time.elapsed_secs() * 0.28).sin() * 0.85;
                let desired = huddle_center - fwd_dir * 6.4
                    + right_dir * (1.45 + sway)
                    + Vec3::Y * 2.55;
                if !rig.initialized {
                    rig.current_pos = desired;
                    rig.initialized = true;
                } else {
                    rig.current_pos = rig.current_pos.lerp(desired, (dt * 5.0).min(1.0));
                }
                // Aim slightly low so the 11 huddled players sit cleanly in the upper 55% above the playcall bar!
                let focus = huddle_center + fwd_dir * 0.75 + Vec3::Y * 0.22;
                cam_tf.translation = rig.current_pos;
                cam_tf.look_at(focus, Vec3::Y);
            }
            CameraMode::CoachCam => {
                let los_z = offense_yard_to_z(los_yd, possession);
                let sway = (time.elapsed_secs() * 0.22).sin() * 2.4;
                let desired = Vec3::new(14.5 + sway, 13.8, los_z - drive_z * 2.0);
                if !rig.initialized {
                    rig.current_pos = desired;
                    rig.initialized = true;
                } else {
                    rig.current_pos = rig.current_pos.lerp(desired, (dt * 4.5).min(1.0));
                }
                cam_tf.translation = rig.current_pos;
                cam_tf.look_at(Vec3::new(0.0, 0.2, los_z - drive_z * 1.5), Vec3::Y);
            }
        }
        return;
    }

    let look_dir = rig.look_direction();
    let horiz_fwd = rig.horizontal_forward();
    let horiz_right = rig.horizontal_right();

    match rig.mode {
        CameraMode::ThirdPerson => {
            let target_pos = control
                .controlled
                .and_then(|e| players.get(e).ok())
                .map(|(p, tf, _, rag_opt)| {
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
            if let Some((p, tf, bone_map, rag_opt)) =
                control.controlled.and_then(|e| players.get(e).ok())
            {
                let desired_eye = if let Some(rag) = rag_opt {
                    ragdoll_tfs
                        .get(rag.head_rb)
                        .map(|htf| htf.translation + Vec3::Y * 0.08 + horiz_fwd * 0.12)
                        .unwrap_or(tf.translation + Vec3::Y * 0.65)
                } else if let Some(head_world) = bone_map
                    .head
                    .and_then(|he| bone_gtfs.get(he).ok())
                    .map(|gtf| gtf.translation())
                {
                    // True eye-level offset above animated Head bone (head/helmet hidden so zero clipping!)
                    head_world + Vec3::Y * (0.14 * p.build_scale.y) + horiz_fwd * 0.10
                } else {
                    let eye_height = p.attributes.height_m * 0.42;
                    tf.translation + Vec3::Y * eye_height + horiz_fwd * 0.16
                };

                let clamped_eye = Vec3::new(desired_eye.x, desired_eye.y.max(0.28), desired_eye.z);
                if !rig.initialized || rig.current_pos.distance_squared(clamped_eye) > 6.0 {
                    rig.current_pos = clamped_eye;
                    rig.initialized = true;
                } else {
                    // Tightly damped follow prevents micro-jitter while preserving sprint/stance height feel
                    rig.current_pos = rig.current_pos.lerp(clamped_eye, (dt * 26.0).min(1.0));
                }
                cam_tf.translation = rig.current_pos;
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
