use std::collections::{HashMap, HashSet, VecDeque};

use avian3d::prelude::{Physics, PhysicsTime, Position as PhysPosition, Rotation as PhysRotation};
use bevy::animation::animate_targets;
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions};
use gridiron_core::TeamSide;

use crate::audio::AudioEngine;
use crate::ball::Football;
use crate::gamepad::GamepadFrameState;
use crate::officials::Official;
use crate::officiating::PenaltyFlagVisual;
use crate::player::mesh::apply_procedural_motion_polish;
use crate::player::{FootballPlayer, PlayPhase, RagdollBoneMap};
use crate::settings::SettingsMenuState;

pub struct PauseReplayPlugin;

impl Plugin for PauseReplayPlugin {
    fn build(&self, app: &mut App) {
        app.init_state::<GamePauseState>()
            .init_resource::<ReplayBuffer>()
            .init_resource::<ReplayPlaybackState>()
            .add_systems(OnEnter(PlayPhase::MatchSetup), force_unpause_on_menu)
            .add_systems(OnEnter(PlayPhase::SeasonHub), force_unpause_on_menu)
            .add_systems(OnEnter(PlayPhase::LivePlay), clear_replay_buffer_on_snap)
            .add_systems(OnEnter(GamePauseState::Paused), on_enter_paused)
            .add_systems(OnEnter(GamePauseState::InstantReplay), on_enter_replay)
            .add_systems(OnEnter(GamePauseState::Running), on_enter_running)
            .add_systems(
                Update,
                (
                    handle_pause_and_replay_hotkeys,
                    tick_instant_replay_playback.run_if(in_state(GamePauseState::InstantReplay)),
                )
                    .chain(),
            )
            .add_systems(
                PostUpdate,
                (
                    capture_replay_frame
                        .after(animate_targets)
                        .after(apply_procedural_motion_polish)
                        .before(TransformSystems::Propagate)
                        .run_if(in_state(GamePauseState::Running)),
                    apply_instant_replay_frame
                        .after(animate_targets)
                        .after(apply_procedural_motion_polish)
                        .before(TransformSystems::Propagate)
                        .run_if(in_state(GamePauseState::InstantReplay)),
                ),
            );
    }
}

/// Top-level runtime pause / instant-replay state orthogonal to `PlayPhase`.
#[derive(States, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GamePauseState {
    #[default]
    Running,
    Paused,
    InstantReplay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReplayCameraAngle {
    #[default]
    OrbitBall,
    SidelineTv,
    EndzoneAll22,
    FreeCam,
}

impl ReplayCameraAngle {
    pub fn label(self) -> &'static str {
        match self {
            ReplayCameraAngle::OrbitBall => "ORBIT BALL",
            ReplayCameraAngle::SidelineTv => "SIDELINE TV",
            ReplayCameraAngle::EndzoneAll22 => "ALL-22 ENDZONE",
            ReplayCameraAngle::FreeCam => "FREE CAM",
        }
    }

    pub fn next(self) -> Self {
        match self {
            ReplayCameraAngle::OrbitBall => ReplayCameraAngle::SidelineTv,
            ReplayCameraAngle::SidelineTv => ReplayCameraAngle::EndzoneAll22,
            ReplayCameraAngle::EndzoneAll22 => ReplayCameraAngle::FreeCam,
            ReplayCameraAngle::FreeCam => ReplayCameraAngle::OrbitBall,
        }
    }
}

const REPLAY_BONE_SLOTS: usize = 18;

#[derive(Clone)]
pub struct PlayerPoseFrame {
    pub entity: Entity,
    pub team: TeamSide,
    pub slot_index: usize,
    pub jersey: u8,
    pub root_tf: Transform,
    pub bones: [Option<Transform>; REPLAY_BONE_SLOTS],
}

#[derive(Clone)]
pub struct ReplayFrame {
    pub sim_time: f32,
    pub ball_tf: Option<Transform>,
    pub players: Vec<PlayerPoseFrame>,
    pub officials: Vec<(Entity, Transform)>,
    pub flags: Vec<(Entity, Transform)>,
}

const MAX_REPLAY_FRAMES: usize = 300; // 10 seconds at 30 Hz
const REPLAY_SAMPLE_INTERVAL: f32 = 1.0 / 30.0;

#[derive(Resource, Default)]
pub struct ReplayBuffer {
    pub frames: VecDeque<ReplayFrame>,
    pub sample_accum: f32,
    pub sim_clock: f32,
    pub post_whistle_elapsed: f32,
}

impl ReplayBuffer {
    pub fn clear(&mut self) {
        self.frames.clear();
        self.sample_accum = 0.0;
        self.sim_clock = 0.0;
        self.post_whistle_elapsed = 0.0;
    }

    pub fn duration_secs(&self) -> f32 {
        match (self.frames.front(), self.frames.back()) {
            (Some(a), Some(b)) => (b.sim_time - a.sim_time).max(0.0),
            _ => 0.0,
        }
    }

    pub fn is_available(&self) -> bool {
        self.frames.len() >= 2
    }
}

#[derive(Resource)]
pub struct ReplayPlaybackState {
    pub cursor_secs: f32,
    pub frame_idx: usize,
    pub next_frame_idx: usize,
    pub frame_alpha: f32,
    pub speed: f32,
    pub paused: bool,
    pub camera_angle: ReplayCameraAngle,
    pub orbit_yaw: f32,
    pub orbit_pitch: f32,
    pub orbit_dist: f32,
    pub free_pos: Vec3,
    pub focus_ball_pos: Vec3,
    pub saved_live: Option<ReplayFrame>,
    /// Maps each recorded player `Entity` in `ReplayBuffer` to a currently-alive `FootballPlayer`
    /// `Entity` so replays still render all 22 players even after `PlayCall` / `PreSnap` respawned them!
    pub player_bindings: HashMap<Entity, Entity>,
    /// Lazily records the pre-replay `Transform` of every bone entity modified during playback so
    /// exiting replay restores every rig (including newly-instantiated glTF rigs) cleanly.
    pub saved_bone_originals: HashMap<Entity, Transform>,
}

impl Default for ReplayPlaybackState {
    fn default() -> Self {
        Self {
            cursor_secs: 0.0,
            frame_idx: 0,
            next_frame_idx: 0,
            frame_alpha: 0.0,
            speed: 0.5,
            paused: false,
            camera_angle: ReplayCameraAngle::OrbitBall,
            orbit_yaw: 0.75,
            orbit_pitch: 0.34,
            orbit_dist: 13.5,
            free_pos: Vec3::new(0.0, 9.0, 0.0),
            focus_ball_pos: Vec3::new(0.0, 1.0, 0.0),
            saved_live: None,
            player_bindings: HashMap::new(),
            saved_bone_originals: HashMap::new(),
        }
    }
}

fn collect_bone_entities(
    fp: &FootballPlayer,
    bm: &RagdollBoneMap,
) -> [Option<Entity>; REPLAY_BONE_SLOTS] {
    [
        bm.rig_root,
        bm.hips,
        bm.spine,
        bm.chest,
        bm.neck,
        bm.head,
        bm.shoulder_l,
        bm.upper_arm_l,
        bm.lower_arm_l,
        bm.shoulder_r,
        bm.upper_arm_r,
        bm.lower_arm_r,
        bm.upper_leg_l,
        bm.lower_leg_l,
        bm.upper_leg_r,
        bm.lower_leg_r,
        fp.left_hand_bone,
        fp.right_hand_bone,
    ]
}

fn lerp_transform(a: Transform, b: Transform, t: f32) -> Transform {
    if t <= 0.0001 {
        return a;
    }
    if t >= 0.9999 {
        return b;
    }
    Transform {
        translation: a.translation.lerp(b.translation, t),
        rotation: a.rotation.slerp(b.rotation, t),
        scale: a.scale.lerp(b.scale, t),
    }
}

fn build_player_bindings(
    recorded: &[PlayerPoseFrame],
    live_players: &[(Entity, TeamSide, usize, u8)],
) -> HashMap<Entity, Entity> {
    let mut bindings = HashMap::with_capacity(recorded.len());
    let mut used_live = HashSet::with_capacity(live_players.len());
    let mut unmatched_indices = Vec::new();

    // Pass 1: Exact Entity match (hits 22/22 during LivePlay / PlayDead).
    for (idx, rec) in recorded.iter().enumerate() {
        if live_players.iter().any(|&(e, _, _, _)| e == rec.entity) && used_live.insert(rec.entity)
        {
            bindings.insert(rec.entity, rec.entity);
        } else {
            unmatched_indices.push(idx);
        }
    }

    // Pass 2: Same (team, jersey) — matches returning players after PlayCall / PreSnap respawn.
    let mut still_unmatched = Vec::new();
    for idx in unmatched_indices {
        let rec = &recorded[idx];
        if let Some(&(live_e, _, _, _)) = live_players.iter().find(|&&(e, team, _, jersey)| {
            !used_live.contains(&e) && team == rec.team && jersey == rec.jersey
        }) {
            used_live.insert(live_e);
            bindings.insert(rec.entity, live_e);
        } else {
            still_unmatched.push(idx);
        }
    }

    // Pass 3: Same (team, slot_index) — matches personnel substitutions (e.g. kickoff -> scrimmage).
    let mut pass3_unmatched = Vec::new();
    for idx in still_unmatched {
        let rec = &recorded[idx];
        if let Some(&(live_e, _, _, _)) = live_players.iter().find(|&&(e, team, slot, _)| {
            !used_live.contains(&e) && team == rec.team && slot == rec.slot_index
        }) {
            used_live.insert(live_e);
            bindings.insert(rec.entity, live_e);
        } else {
            pass3_unmatched.push(idx);
        }
    }

    // Pass 4: Any remaining live player on the same team (preserves Home vs Away uniforms).
    let mut pass4_unmatched = Vec::new();
    for idx in pass3_unmatched {
        let rec = &recorded[idx];
        if let Some(&(live_e, _, _, _)) = live_players
            .iter()
            .find(|&&(e, team, _, _)| !used_live.contains(&e) && team == rec.team)
        {
            used_live.insert(live_e);
            bindings.insert(rec.entity, live_e);
        } else {
            pass4_unmatched.push(idx);
        }
    }

    // Pass 5: Defensive fallback to any remaining unassigned live player.
    for idx in pass4_unmatched {
        let rec = &recorded[idx];
        if let Some(&(live_e, _, _, _)) = live_players
            .iter()
            .find(|&&(e, _, _, _)| !used_live.contains(&e))
        {
            used_live.insert(live_e);
            bindings.insert(rec.entity, live_e);
        }
    }

    bindings
}

fn snapshot_current_world(
    sim_time: f32,
    ball_q: &Query<&Transform, With<Football>>,
    players_q: &Query<(Entity, &FootballPlayer, &Transform, &RagdollBoneMap)>,
    officials_q: &Query<(Entity, &Transform), With<Official>>,
    flags_q: &Query<(Entity, &Transform), With<PenaltyFlagVisual>>,
    all_tfs: &Query<
        &Transform,
        (
            Without<Football>,
            Without<FootballPlayer>,
            Without<Official>,
            Without<PenaltyFlagVisual>,
        ),
    >,
) -> ReplayFrame {
    let ball_tf = ball_q.single().ok().copied();
    let mut players = Vec::with_capacity(22);
    for (e, fp, tf, bm) in players_q.iter() {
        let bone_entities = collect_bone_entities(fp, bm);
        let mut bones = [None; REPLAY_BONE_SLOTS];
        for (slot_i, bone_e_opt) in bone_entities.into_iter().enumerate() {
            if let Some(bone_e) = bone_e_opt {
                if let Ok(btf) = all_tfs.get(bone_e) {
                    bones[slot_i] = Some(*btf);
                }
            }
        }
        players.push(PlayerPoseFrame {
            entity: e,
            team: fp.team,
            slot_index: fp.slot_index,
            jersey: fp.jersey,
            root_tf: *tf,
            bones,
        });
    }
    let officials = officials_q.iter().map(|(e, tf)| (e, *tf)).collect();
    let flags = flags_q.iter().map(|(e, tf)| (e, *tf)).collect();
    ReplayFrame {
        sim_time,
        ball_tf,
        players,
        officials,
        flags,
    }
}

fn set_entity_transform_and_physics(
    tf: &mut Transform,
    phys_pos: Option<Mut<'_, PhysPosition>>,
    phys_rot: Option<Mut<'_, PhysRotation>>,
    target: Transform,
) {
    *tf = target;
    if let Some(mut pos) = phys_pos {
        pos.0 = target.translation;
    }
    if let Some(mut rot) = phys_rot {
        rot.0 = target.rotation;
    }
}

fn clear_replay_buffer_on_snap(mut buffer: ResMut<ReplayBuffer>) {
    buffer.clear();
}

fn force_unpause_on_menu(
    pause_state: Res<State<GamePauseState>>,
    mut next_pause: ResMut<NextState<GamePauseState>>,
    mut buffer: ResMut<ReplayBuffer>,
    mut playback: ResMut<ReplayPlaybackState>,
) {
    buffer.clear();
    playback.saved_live = None;
    playback.player_bindings.clear();
    playback.saved_bone_originals.clear();
    if *pause_state.get() != GamePauseState::Running {
        next_pause.set(GamePauseState::Running);
    }
}

fn capture_replay_frame(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    mut buffer: ResMut<ReplayBuffer>,
    ball_q: Query<&Transform, With<Football>>,
    players_q: Query<(Entity, &FootballPlayer, &Transform, &RagdollBoneMap)>,
    officials_q: Query<(Entity, &Transform), With<Official>>,
    flags_q: Query<(Entity, &Transform), With<PenaltyFlagVisual>>,
    all_tfs: Query<
        &Transform,
        (
            Without<Football>,
            Without<FootballPlayer>,
            Without<Official>,
            Without<PenaltyFlagVisual>,
        ),
    >,
) {
    let cur = *phase.get();
    if !matches!(cur, PlayPhase::LivePlay | PlayPhase::PlayDead) {
        return;
    }
    let dt = time.delta_secs();
    if dt <= 0.0 {
        return;
    }
    if cur == PlayPhase::PlayDead {
        buffer.post_whistle_elapsed += dt;
        if buffer.post_whistle_elapsed > 1.6 {
            return;
        }
    } else {
        buffer.post_whistle_elapsed = 0.0;
    }

    buffer.sim_clock += dt;
    buffer.sample_accum += dt;
    if buffer.sample_accum < REPLAY_SAMPLE_INTERVAL {
        return;
    }
    buffer.sample_accum -= REPLAY_SAMPLE_INTERVAL;

    let frame = snapshot_current_world(
        buffer.sim_clock,
        &ball_q,
        &players_q,
        &officials_q,
        &flags_q,
        &all_tfs,
    );
    if buffer.frames.len() >= MAX_REPLAY_FRAMES {
        buffer.frames.pop_front();
    }
    buffer.frames.push_back(frame);
}

fn on_enter_paused(
    mut vtime: ResMut<Time<Virtual>>,
    mut ptime: ResMut<Time<Physics>>,
    mut audio: ResMut<AudioEngine>,
    mut cursor_q: Query<&mut CursorOptions>,
) {
    vtime.pause();
    ptime.pause();
    audio.set_paused(true);
    if let Ok(mut co) = cursor_q.single_mut() {
        co.visible = true;
        co.grab_mode = CursorGrabMode::None;
    }
}

fn on_enter_replay(
    mut vtime: ResMut<Time<Virtual>>,
    mut ptime: ResMut<Time<Physics>>,
    mut audio: ResMut<AudioEngine>,
    mut cursor_q: Query<&mut CursorOptions>,
    buffer: Res<ReplayBuffer>,
    mut playback: ResMut<ReplayPlaybackState>,
    ball_q: Query<&Transform, With<Football>>,
    players_q: Query<(Entity, &FootballPlayer, &Transform, &RagdollBoneMap)>,
    officials_q: Query<(Entity, &Transform), With<Official>>,
    flags_q: Query<(Entity, &Transform), With<PenaltyFlagVisual>>,
    all_tfs: Query<
        &Transform,
        (
            Without<Football>,
            Without<FootballPlayer>,
            Without<Official>,
            Without<PenaltyFlagVisual>,
        ),
    >,
) {
    vtime.pause();
    ptime.pause();
    audio.set_paused(true);
    if let Ok(mut co) = cursor_q.single_mut() {
        co.visible = true;
        co.grab_mode = CursorGrabMode::None;
    }

    if playback.saved_live.is_none() {
        playback.saved_live = Some(snapshot_current_world(
            buffer.sim_clock,
            &ball_q,
            &players_q,
            &officials_q,
            &flags_q,
            &all_tfs,
        ));
    }

    playback.saved_bone_originals.clear();
    let live_players: Vec<(Entity, TeamSide, usize, u8)> = players_q
        .iter()
        .map(|(e, fp, _, _)| (e, fp.team, fp.slot_index, fp.jersey))
        .collect();
    if let Some(first) = buffer.frames.front() {
        playback.player_bindings = build_player_bindings(&first.players, &live_players);
        if let Some(btf) = first.ball_tf {
            playback.focus_ball_pos = btf.translation;
            playback.free_pos = btf.translation + Vec3::new(12.0, 9.0, -10.0);
        }
    } else {
        playback.player_bindings.clear();
    }

    playback.cursor_secs = 0.0;
    playback.frame_idx = 0;
    playback.next_frame_idx = 0;
    playback.frame_alpha = 0.0;
    playback.speed = 0.5;
    playback.paused = false;
}

fn on_enter_running(
    mut vtime: ResMut<Time<Virtual>>,
    mut ptime: ResMut<Time<Physics>>,
    mut audio: ResMut<AudioEngine>,
    mut playback: ResMut<ReplayPlaybackState>,
    mut ball_q: Query<
        (
            &mut Transform,
            Option<&mut PhysPosition>,
            Option<&mut PhysRotation>,
        ),
        With<Football>,
    >,
    mut players_q: Query<
        (
            &FootballPlayer,
            &RagdollBoneMap,
            &mut Transform,
            Option<&mut PhysPosition>,
            Option<&mut PhysRotation>,
        ),
        Without<Football>,
    >,
    mut other_tfs: Query<
        (
            &mut Transform,
            Option<&mut PhysPosition>,
            Option<&mut PhysRotation>,
        ),
        (Without<Football>, Without<FootballPlayer>),
    >,
) {
    if let Some(saved) = playback.saved_live.take() {
        if let Some(btf) = saved.ball_tf {
            if let Ok((mut cur_ball, pos, rot)) = ball_q.single_mut() {
                set_entity_transform_and_physics(&mut cur_ball, pos, rot, btf);
            }
        }
        for p in &saved.players {
            if let Ok((fp, bm, mut tf, pos, rot)) = players_q.get_mut(p.entity) {
                set_entity_transform_and_physics(&mut tf, pos, rot, p.root_tf);
                let bone_entities = collect_bone_entities(fp, bm);
                for (slot_i, bone_e_opt) in bone_entities.into_iter().enumerate() {
                    if let (Some(bone_e), Some(btf)) = (bone_e_opt, p.bones[slot_i]) {
                        if let Ok((mut cur_b, _, _)) = other_tfs.get_mut(bone_e) {
                            *cur_b = btf;
                        }
                    }
                }
            }
        }
        for &(oe, otf) in &saved.officials {
            if let Ok((mut cur_o, pos, rot)) = other_tfs.get_mut(oe) {
                set_entity_transform_and_physics(&mut cur_o, pos, rot, otf);
            }
        }
        for &(fe, ftf) in &saved.flags {
            if let Ok((mut cur_f, pos, rot)) = other_tfs.get_mut(fe) {
                set_entity_transform_and_physics(&mut cur_f, pos, rot, ftf);
            }
        }
    }

    // Restore any bone entity whose pre-replay transform was captured lazily (e.g. a rig whose
    // glTF scene finished instantiating after on_enter_replay ran).
    for (bone_e, orig_tf) in playback.saved_bone_originals.drain() {
        if let Ok((mut cur_b, _, _)) = other_tfs.get_mut(bone_e) {
            *cur_b = orig_tf;
        }
    }
    playback.player_bindings.clear();

    vtime.unpause();
    ptime.unpause();
    audio.set_paused(false);
}

fn handle_pause_and_replay_hotkeys(
    keys: Res<ButtonInput<KeyCode>>,
    gp: Res<GamepadFrameState>,
    settings_menu: Option<Res<SettingsMenuState>>,
    phase: Res<State<PlayPhase>>,
    pause_state: Res<State<GamePauseState>>,
    mut next_pause: ResMut<NextState<GamePauseState>>,
    buffer: Res<ReplayBuffer>,
) {
    if settings_menu
        .as_deref()
        .is_some_and(|m| m.blocks_underlying_input())
    {
        return;
    }
    let in_match = matches!(
        *phase.get(),
        PlayPhase::PlayCall | PlayPhase::PreSnap | PlayPhase::LivePlay | PlayPhase::PlayDead
    );
    if !in_match {
        return;
    }

    if keys.just_pressed(KeyCode::Escape)
        || gp.start_just_pressed
        || (*pause_state.get() == GamePauseState::InstantReplay && gp.east_just_pressed)
    {
        match *pause_state.get() {
            GamePauseState::Running => next_pause.set(GamePauseState::Paused),
            GamePauseState::Paused | GamePauseState::InstantReplay => {
                next_pause.set(GamePauseState::Running);
            }
        }
        return;
    }

    // `I` or Gamepad `Select`: Launch Instant Replay during PlayDead/PreSnap/PlayCall or from Pause Menu
    if keys.just_pressed(KeyCode::KeyI) || gp.select_just_pressed {
        match *pause_state.get() {
            GamePauseState::Running
                if matches!(
                    *phase.get(),
                    PlayPhase::PlayDead | PlayPhase::PreSnap | PlayPhase::PlayCall
                ) && buffer.is_available() =>
            {
                next_pause.set(GamePauseState::InstantReplay);
            }
            GamePauseState::Paused if buffer.is_available() => {
                next_pause.set(GamePauseState::InstantReplay);
            }
            GamePauseState::InstantReplay => {
                next_pause.set(GamePauseState::Running);
            }
            _ => {}
        }
    }
}

fn tick_instant_replay_playback(
    real_time: Res<Time<Real>>,
    keys: Res<ButtonInput<KeyCode>>,
    gp: Res<GamepadFrameState>,
    buffer: Res<ReplayBuffer>,
    mut playback: ResMut<ReplayPlaybackState>,
) {
    if buffer.frames.is_empty() {
        return;
    }
    let dt = real_time.delta_secs();
    let dur = buffer.duration_secs().max(0.01);

    if keys.just_pressed(KeyCode::Space) || gp.south_just_pressed {
        playback.paused = !playback.paused;
    }
    if keys.just_pressed(KeyCode::Digit1) {
        playback.speed = 0.25;
        playback.paused = false;
    } else if keys.just_pressed(KeyCode::Digit2) {
        playback.speed = 0.5;
        playback.paused = false;
    } else if keys.just_pressed(KeyCode::Digit3) {
        playback.speed = 1.0;
        playback.paused = false;
    } else if keys.just_pressed(KeyCode::Digit4) {
        playback.speed = -0.5;
        playback.paused = false;
    } else if gp.lb_just_pressed || gp.rb_just_pressed {
        playback.speed = if (playback.speed - 0.25).abs() < 0.05 {
            0.5
        } else if (playback.speed - 0.5).abs() < 0.05 {
            1.0
        } else if (playback.speed - 1.0).abs() < 0.05 {
            -0.5
        } else {
            0.25
        };
        playback.paused = false;
    }
    if keys.just_pressed(KeyCode::KeyC) || gp.north_just_pressed {
        playback.camera_angle = playback.camera_angle.next();
    }

    // Orbit/FreeCam controls using Q/E, W/S, or Gamepad Right Stick
    if keys.pressed(KeyCode::KeyQ) {
        playback.orbit_yaw -= 1.4 * dt;
    }
    if keys.pressed(KeyCode::KeyE) {
        playback.orbit_yaw += 1.4 * dt;
    }
    if gp.right_stick.x.abs() > 0.05 {
        playback.orbit_yaw += gp.right_stick.x * 1.8 * dt;
    }
    if gp.right_stick.y.abs() > 0.05 {
        playback.orbit_pitch = (playback.orbit_pitch - gp.right_stick.y * 0.9 * dt).clamp(0.12, 1.1);
    }
    if keys.pressed(KeyCode::KeyW) {
        if playback.camera_angle == ReplayCameraAngle::FreeCam {
            playback.free_pos.z += 12.0 * dt;
        } else {
            playback.orbit_dist = (playback.orbit_dist - 8.0 * dt).clamp(4.5, 32.0);
        }
    }
    if keys.pressed(KeyCode::KeyS) {
        if playback.camera_angle == ReplayCameraAngle::FreeCam {
            playback.free_pos.z -= 12.0 * dt;
        } else {
            playback.orbit_dist = (playback.orbit_dist + 8.0 * dt).clamp(4.5, 32.0);
        }
    }

    let scrub_back = keys.pressed(KeyCode::KeyA) || keys.pressed(KeyCode::ArrowLeft) || gp.lt_pressed;
    let scrub_fwd = keys.pressed(KeyCode::KeyD) || keys.pressed(KeyCode::ArrowRight) || gp.rt_pressed;
    if scrub_back {
        playback.cursor_secs = (playback.cursor_secs - dt * 1.4).max(0.0);
    } else if scrub_fwd {
        playback.cursor_secs = (playback.cursor_secs + dt * 1.4).min(dur);
    } else if !playback.paused {
        playback.cursor_secs += dt * playback.speed;
        if playback.cursor_secs > dur {
            playback.cursor_secs = 0.0;
        } else if playback.cursor_secs < 0.0 {
            playback.cursor_secs = dur;
        }
    }

    let first_t = buffer.frames.front().map_or(0.0, |f| f.sim_time);
    let target_t = first_t + playback.cursor_secs;
    let last_idx = buffer.frames.len() - 1;
    let hi = buffer
        .frames
        .iter()
        .position(|f| f.sim_time >= target_t)
        .unwrap_or(last_idx);
    let (idx_a, idx_b, alpha) = if hi == 0 {
        (0, 0, 0.0)
    } else {
        let lo = hi - 1;
        let t0 = buffer.frames[lo].sim_time;
        let t1 = buffer.frames[hi].sim_time;
        let span = (t1 - t0).max(1e-5);
        (lo, hi, ((target_t - t0) / span).clamp(0.0, 1.0))
    };

    playback.frame_idx = idx_a;
    playback.next_frame_idx = idx_b;
    playback.frame_alpha = alpha;

    if let (Some(frame_a), Some(frame_b)) = (buffer.frames.get(idx_a), buffer.frames.get(idx_b)) {
        if let Some(btf_a) = frame_a.ball_tf {
            let btf = frame_b
                .ball_tf
                .map_or(btf_a, |btf_b| lerp_transform(btf_a, btf_b, alpha));
            playback.focus_ball_pos = btf.translation;
        }
    }
}

/// Applies the interpolated instant-replay world pose in `PostUpdate` AFTER `animate_targets` and
/// `apply_procedural_motion_polish` (and BEFORE `TransformSystems::Propagate`), so neither
/// `AnimationGraph` evaluation nor physics/ragdoll systems overwrite the recorded player poses!
fn apply_instant_replay_frame(
    buffer: Res<ReplayBuffer>,
    mut playback: ResMut<ReplayPlaybackState>,
    mut ball_q: Query<
        (
            &mut Transform,
            Option<&mut PhysPosition>,
            Option<&mut PhysRotation>,
        ),
        With<Football>,
    >,
    mut players_q: Query<
        (
            Entity,
            &FootballPlayer,
            &RagdollBoneMap,
            &mut Transform,
            Option<&mut PhysPosition>,
            Option<&mut PhysRotation>,
        ),
        Without<Football>,
    >,
    mut other_tfs: Query<
        (
            &mut Transform,
            Option<&mut PhysPosition>,
            Option<&mut PhysRotation>,
        ),
        (Without<Football>, Without<FootballPlayer>),
    >,
) {
    let Some(frame_a) = buffer.frames.get(playback.frame_idx) else {
        return;
    };
    let frame_b = buffer.frames.get(playback.next_frame_idx).unwrap_or(frame_a);
    let alpha = playback.frame_alpha;

    // Ensure bindings are populated & point to currently-alive FootballPlayer entities.
    let needs_rebind = playback.player_bindings.len() < frame_a.players.len()
        || playback
            .player_bindings
            .values()
            .any(|&live_e| players_q.get(live_e).is_err());
    if needs_rebind {
        let live_players: Vec<(Entity, TeamSide, usize, u8)> = players_q
            .iter()
            .map(|(e, fp, _, _, _, _)| (e, fp.team, fp.slot_index, fp.jersey))
            .collect();
        playback.player_bindings = build_player_bindings(&frame_a.players, &live_players);
    }

    if let Some(btf_a) = frame_a.ball_tf {
        let btf = frame_b
            .ball_tf
            .map_or(btf_a, |btf_b| lerp_transform(btf_a, btf_b, alpha));
        if let Ok((mut cur_ball, pos, rot)) = ball_q.single_mut() {
            set_entity_transform_and_physics(&mut cur_ball, pos, rot, btf);
        }
    }

    for (p_idx, pa) in frame_a.players.iter().enumerate() {
        let target_entity = playback
            .player_bindings
            .get(&pa.entity)
            .copied()
            .unwrap_or(pa.entity);
        let pb = frame_b
            .players
            .get(p_idx)
            .filter(|cand| cand.entity == pa.entity)
            .or_else(|| frame_b.players.iter().find(|cand| cand.entity == pa.entity));

        let root_tf = pb.map_or(pa.root_tf, |b| lerp_transform(pa.root_tf, b.root_tf, alpha));

        let Ok((_, fp, bm, mut tf, pos, rot)) = players_q.get_mut(target_entity) else {
            continue;
        };
        set_entity_transform_and_physics(&mut tf, pos, rot, root_tf);

        let target_bones = collect_bone_entities(fp, bm);
        for (slot_i, target_bone_opt) in target_bones.into_iter().enumerate() {
            let (Some(bone_e), Some(btf_a)) = (target_bone_opt, pa.bones[slot_i]) else {
                continue;
            };
            let btf = pb
                .and_then(|b| b.bones[slot_i])
                .map_or(btf_a, |btf_b| lerp_transform(btf_a, btf_b, alpha));
            if let Ok((mut cur_b, _, _)) = other_tfs.get_mut(bone_e) {
                playback
                    .saved_bone_originals
                    .entry(bone_e)
                    .or_insert(*cur_b);
                *cur_b = btf;
            }
        }
    }

    for (o_idx, &(oe, otf_a)) in frame_a.officials.iter().enumerate() {
        let otf_b = frame_b
            .officials
            .get(o_idx)
            .filter(|&&(cand_e, _)| cand_e == oe)
            .map(|&(_, tf)| tf)
            .or_else(|| {
                frame_b
                    .officials
                    .iter()
                    .find(|&&(cand_e, _)| cand_e == oe)
                    .map(|&(_, tf)| tf)
            });
        let otf = otf_b.map_or(otf_a, |b| lerp_transform(otf_a, b, alpha));
        if let Ok((mut cur_o, pos, rot)) = other_tfs.get_mut(oe) {
            set_entity_transform_and_physics(&mut cur_o, pos, rot, otf);
        }
    }

    for (f_idx, &(fe, ftf_a)) in frame_a.flags.iter().enumerate() {
        let ftf_b = frame_b
            .flags
            .get(f_idx)
            .filter(|&&(cand_e, _)| cand_e == fe)
            .map(|&(_, tf)| tf)
            .or_else(|| {
                frame_b
                    .flags
                    .iter()
                    .find(|&&(cand_e, _)| cand_e == fe)
                    .map(|&(_, tf)| tf)
            });
        let ftf = ftf_b.map_or(ftf_a, |b| lerp_transform(ftf_a, b, alpha));
        if let Ok((mut cur_f, pos, rot)) = other_tfs.get_mut(fe) {
            set_entity_transform_and_physics(&mut cur_f, pos, rot, ftf);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_bindings_survive_despawn_and_respawn_preserving_teams_and_jerseys() {
        let mut world = World::new();
        let mut recorded = Vec::new();
        for slot in 0..11 {
            recorded.push(PlayerPoseFrame {
                entity: world.spawn_empty().id(),
                team: TeamSide::Home,
                slot_index: slot,
                jersey: (10 + slot) as u8,
                root_tf: Transform::from_xyz(slot as f32, 0.94, -5.0),
                bones: [None; REPLAY_BONE_SLOTS],
            });
            recorded.push(PlayerPoseFrame {
                entity: world.spawn_empty().id(),
                team: TeamSide::Away,
                slot_index: slot,
                jersey: (50 + slot) as u8,
                root_tf: Transform::from_xyz(slot as f32, 0.94, 5.0),
                bones: [None; REPLAY_BONE_SLOTS],
            });
        }

        // Simulate a complete despawn & respawn with 22 brand-new entities and two personnel subs
        let mut live = Vec::new();
        for slot in 0..11 {
            let home_jersey = if slot == 0 { 99 } else { (10 + slot) as u8 };
            let away_jersey = if slot == 10 { 88 } else { (50 + slot) as u8 };
            live.push((world.spawn_empty().id(), TeamSide::Home, slot, home_jersey));
            live.push((world.spawn_empty().id(), TeamSide::Away, slot, away_jersey));
        }

        let bindings = build_player_bindings(&recorded, &live);
        assert_eq!(bindings.len(), 22, "All 22 recorded players must bind");

        let unique_targets: HashSet<Entity> = bindings.values().copied().collect();
        assert_eq!(
            unique_targets.len(),
            22,
            "Every recorded player must bind to a distinct live player entity"
        );

        let live_by_e: HashMap<Entity, (TeamSide, usize, u8)> = live
            .iter()
            .map(|&(e, t, s, j)| (e, (t, s, j)))
            .collect();
        for rec in &recorded {
            let target = bindings[&rec.entity];
            let &(t, s, j) = &live_by_e[&target];
            assert_eq!(t, rec.team, "Bound player must keep same team uniform");
            if !(rec.team == TeamSide::Home && rec.slot_index == 0)
                && !(rec.team == TeamSide::Away && rec.slot_index == 10)
            {
                assert_eq!(j, rec.jersey, "Returning player must match exact jersey");
            } else {
                assert_eq!(s, rec.slot_index, "Subbed slot should fall back to same slot");
            }
        }
    }
}

