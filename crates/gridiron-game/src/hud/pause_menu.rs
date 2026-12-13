use bevy::prelude::*;

use crate::audio::AudioEngine;
use crate::camera::CameraRig;
use crate::play::ResetFormationMessage;
use crate::player::PlayPhase;
use crate::replay::{GamePauseState, ReplayBuffer, ReplayPlaybackState};
use crate::settings::{CameraPreference, GameSettings, SettingsMenuState};

pub struct PauseMenuUiPlugin;

impl Plugin for PauseMenuUiPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<PauseMenuActionMessage>()
            .add_systems(OnEnter(GamePauseState::Paused), spawn_pause_menu_ui)
            .add_systems(OnEnter(GamePauseState::InstantReplay), spawn_replay_hud_bar)
            .add_systems(
                Update,
                (
                    handle_pause_menu_actions,
                    update_pause_menu_labels.run_if(in_state(GamePauseState::Paused)),
                    update_replay_hud_bar.run_if(in_state(GamePauseState::InstantReplay)),
                ),
            );
    }
}

#[derive(Component, Clone, Copy)]
enum PauseMenuAction {
    Resume,
    OpenReplay,
    OpenSettings,
    CycleCamera,
    ToggleMute,
    VolumeDown,
    VolumeUp,
    ResetPlay,
    ExitToMenu,
    ReplayTogglePlay,
    ReplayCycleSpeed,
    ReplayCycleCamera,
    ReplayExit,
}

#[derive(Message, Clone, Copy)]
struct PauseMenuActionMessage(PauseMenuAction);

#[derive(Component)]
struct PauseAudioLabel;

#[derive(Component)]
struct PauseCamLabel;

#[derive(Component)]
struct ReplayHudStatusText;

#[derive(Component)]
struct ReplayTimelineFill;

fn spawn_btn(
    commands: &mut Commands,
    label: &str,
    action: PauseMenuAction,
    base: Color,
    hover: Color,
) -> Entity {
    commands
        .spawn((
            action,
            Node {
                padding: UiRect::axes(px(16.0), px(9.0)),
                border: UiRect::all(px(1.5)),
                border_radius: BorderRadius::all(px(6.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(base),
            BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.22)),
            children![(
                Text::new(label),
                TextFont {
                    font_size: FontSize::Px(14.0),
                    ..default()
                },
                TextColor(Color::WHITE),
                Pickable::IGNORE,
            )],
        ))
        .observe(
            move |over: On<PointerOver>, mut bgs: Query<&mut BackgroundColor>| {
                if let Ok(mut bg) = bgs.get_mut(over.entity) {
                    bg.0 = hover;
                }
            },
        )
        .observe(
            move |out: On<PointerOut>, mut bgs: Query<&mut BackgroundColor>| {
                if let Ok(mut bg) = bgs.get_mut(out.entity) {
                    bg.0 = base;
                }
            },
        )
        .observe(
            move |_click: On<PointerClick>, mut writer: MessageWriter<PauseMenuActionMessage>| {
                writer.write(PauseMenuActionMessage(action));
            },
        )
        .id()
}

fn spawn_pause_menu_ui(
    mut commands: Commands,
    audio: Res<AudioEngine>,
    rig: Res<CameraRig>,
    buffer: Res<ReplayBuffer>,
) {
    let root = commands
        .spawn((
            DespawnOnExit(GamePauseState::Paused),
            GlobalZIndex(30),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100.0),
                height: percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                padding: UiRect::all(px(18.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.04, 0.08, 0.80)),
        ))
        .id();

    let card = commands
        .spawn((
            Node {
                width: px(640.0),
                max_width: percent(94.0),
                padding: UiRect::all(px(20.0)),
                flex_direction: FlexDirection::Column,
                row_gap: px(12.0),
                border: UiRect::all(px(2.0)),
                border_radius: BorderRadius::all(px(10.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.05, 0.08, 0.14, 0.97)),
            BorderColor::all(Color::srgb(0.97, 0.79, 0.19)),
        ))
        .id();
    commands.entity(root).add_child(card);

    // Header
    let header = commands
        .spawn((
            Node {
                width: percent(100.0),
                padding: UiRect::axes(px(12.0), px(8.0)),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                border_radius: BorderRadius::all(px(6.0)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.09, 0.14, 0.24)),
            children![
                (
                    Text::new("GAME PAUSED"),
                    TextFont {
                        font_size: FontSize::Px(22.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.99, 0.84, 0.24)),
                ),
                (
                    Text::new("[ESC] RESUME"),
                    TextFont {
                        font_size: FontSize::Px(13.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.75, 0.82, 0.92)),
                ),
            ],
        ))
        .id();
    commands.entity(card).add_child(header);

    // Primary buttons row
    let row1 = commands
        .spawn(Node {
            width: percent(100.0),
            column_gap: px(10.0),
            justify_content: JustifyContent::SpaceBetween,
            ..default()
        })
        .id();
    let resume_b = spawn_btn(
        &mut commands,
        "RESUME [ESC]",
        PauseMenuAction::Resume,
        Color::srgb(0.14, 0.48, 0.24),
        Color::srgb(0.20, 0.62, 0.32),
    );
    let replay_lbl = if buffer.is_available() {
        format!("INSTANT REPLAY ({:.1}s) [I]", buffer.duration_secs())
    } else {
        "INSTANT REPLAY (SNAP A PLAY FIRST)".to_string()
    };
    let replay_b = spawn_btn(
        &mut commands,
        &replay_lbl,
        PauseMenuAction::OpenReplay,
        if buffer.is_available() {
            Color::srgb(0.16, 0.36, 0.64)
        } else {
            Color::srgb(0.18, 0.20, 0.25)
        },
        Color::srgb(0.24, 0.48, 0.78),
    );
    let settings_b = spawn_btn(
        &mut commands,
        "SETTINGS [F10]",
        PauseMenuAction::OpenSettings,
        Color::srgb(0.62, 0.46, 0.10),
        Color::srgb(0.78, 0.60, 0.16),
    );
    commands
        .entity(row1)
        .add_children(&[resume_b, replay_b, settings_b]);
    commands.entity(card).add_child(row1);

    // Settings strip (Camera + Audio volume)
    let settings = commands
        .spawn((
            Node {
                width: percent(100.0),
                padding: UiRect::all(px(10.0)),
                flex_direction: FlexDirection::Column,
                row_gap: px(8.0),
                border_radius: BorderRadius::all(px(6.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.09, 0.13, 0.20, 0.9)),
        ))
        .id();
    let cam_row = commands
        .spawn(Node {
            width: percent(100.0),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            ..default()
        })
        .id();
    let cam_lbl = commands
        .spawn((
            PauseCamLabel,
            Text::new(format!("CAMERA: {}", rig.mode.label())),
            TextFont {
                font_size: FontSize::Px(13.5),
                ..default()
            },
            TextColor(Color::WHITE),
        ))
        .id();
    let cam_btn = spawn_btn(
        &mut commands,
        "CYCLE CAM",
        PauseMenuAction::CycleCamera,
        Color::srgb(0.18, 0.25, 0.38),
        Color::srgb(0.26, 0.35, 0.52),
    );
    commands.entity(cam_row).add_children(&[cam_lbl, cam_btn]);
    commands.entity(settings).add_child(cam_row);

    let vol_row = commands
        .spawn(Node {
            width: percent(100.0),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            ..default()
        })
        .id();
    let vol_pct = (audio.master_volume() * 100.0).round() as u32;
    let aud_lbl = commands
        .spawn((
            PauseAudioLabel,
            Text::new(format!(
                "AUDIO: {} ({}%)",
                if audio.muted { "MUTED" } else { "ON" },
                vol_pct
            )),
            TextFont {
                font_size: FontSize::Px(13.5),
                ..default()
            },
            TextColor(Color::WHITE),
        ))
        .id();
    let vol_btns = commands
        .spawn(Node {
            column_gap: px(6.0),
            ..default()
        })
        .id();
    let v_dn = spawn_btn(
        &mut commands,
        "VOL -",
        PauseMenuAction::VolumeDown,
        Color::srgb(0.18, 0.25, 0.38),
        Color::srgb(0.26, 0.35, 0.52),
    );
    let v_up = spawn_btn(
        &mut commands,
        "VOL +",
        PauseMenuAction::VolumeUp,
        Color::srgb(0.18, 0.25, 0.38),
        Color::srgb(0.26, 0.35, 0.52),
    );
    let mute_b = spawn_btn(
        &mut commands,
        "MUTE",
        PauseMenuAction::ToggleMute,
        Color::srgb(0.32, 0.22, 0.22),
        Color::srgb(0.46, 0.30, 0.30),
    );
    commands.entity(vol_btns).add_children(&[v_dn, v_up, mute_b]);
    commands.entity(vol_row).add_children(&[aud_lbl, vol_btns]);
    commands.entity(settings).add_child(vol_row);
    commands.entity(card).add_child(settings);

    // Controls Quick Reference
    let controls_box = commands
        .spawn((
            Node {
                width: percent(100.0),
                padding: UiRect::all(px(10.0)),
                border_radius: BorderRadius::all(px(6.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.07, 0.10, 0.16, 0.92)),
            children![(
                Text::new(
                    "CONTROLS QUICK REFERENCE (KB/M  &  GAMEPAD)\n\
                     • Pre-Snap: [Space/A] Snap | [X/LB] Flip | [M/RB] Motion | [U/X] Audible | [H/Y] Hot Route/Def | [O] Onside\n\
                     • Ball Carrier: [Z/X or R-Stick] Juke | [Q/B] Spin | [F/Y] Stiff-Arm/Truck | [K/X] QB Slide | [E/LB] Handoff/Lateral\n\
                     • Defense/Trench: [LMB/A] Tackle | [X/R-Stick Up] Hit-Stick | [E/RB] Strip | [Z/X/F] Swim/Bull | [H/Y] Fair Catch"
                ),
                TextFont {
                    font_size: FontSize::Px(12.0),
                    ..default()
                },
                TextColor(Color::srgb(0.80, 0.87, 0.95)),
            )],
        ))
        .id();
    commands.entity(card).add_child(controls_box);

    // Footer buttons
    let footer = commands
        .spawn(Node {
            width: percent(100.0),
            column_gap: px(10.0),
            justify_content: JustifyContent::SpaceBetween,
            ..default()
        })
        .id();
    let reset_b = spawn_btn(
        &mut commands,
        "RESET FORMATION",
        PauseMenuAction::ResetPlay,
        Color::srgb(0.22, 0.28, 0.38),
        Color::srgb(0.32, 0.40, 0.54),
    );
    let exit_b = spawn_btn(
        &mut commands,
        "EXIT TO MATCHUP",
        PauseMenuAction::ExitToMenu,
        Color::srgb(0.54, 0.18, 0.18),
        Color::srgb(0.70, 0.24, 0.24),
    );
    commands.entity(footer).add_children(&[reset_b, exit_b]);
    commands.entity(card).add_child(footer);
}

fn spawn_replay_hud_bar(mut commands: Commands) {
    let root = commands
        .spawn((
            DespawnOnExit(GamePauseState::InstantReplay),
            GlobalZIndex(30),
            Node {
                position_type: PositionType::Absolute,
                bottom: px(18.0),
                left: percent(50.0),
                margin: UiRect::left(px(-390.0)),
                width: px(780.0),
                padding: UiRect::all(px(12.0)),
                flex_direction: FlexDirection::Column,
                row_gap: px(8.0),
                border: UiRect::all(px(2.0)),
                border_radius: BorderRadius::all(px(8.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.07, 0.12, 0.93)),
            BorderColor::all(Color::srgb(0.97, 0.79, 0.19)),
        ))
        .id();

    let status = commands
        .spawn((
            ReplayHudStatusText,
            Text::new("PGFL INSTANT REPLAY  •  0.50x  •  ORBIT BALL"),
            TextFont {
                font_size: FontSize::Px(14.0),
                ..default()
            },
            TextColor(Color::srgb(0.99, 0.84, 0.24)),
        ))
        .id();
    commands.entity(root).add_child(status);

    // Timeline bar
    let track = commands
        .spawn((
            Node {
                width: percent(100.0),
                height: px(8.0),
                border_radius: BorderRadius::all(px(4.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.16)),
        ))
        .id();
    let fill = commands
        .spawn((
            ReplayTimelineFill,
            Node {
                width: percent(0.0),
                height: percent(100.0),
                border_radius: BorderRadius::all(px(4.0)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.97, 0.79, 0.19)),
        ))
        .id();
    commands.entity(track).add_child(fill);
    commands.entity(root).add_child(track);

    let btn_row = commands
        .spawn(Node {
            width: percent(100.0),
            column_gap: px(8.0),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            ..default()
        })
        .id();
    let b_play = spawn_btn(
        &mut commands,
        "PLAY/PAUSE [SPACE]",
        PauseMenuAction::ReplayTogglePlay,
        Color::srgb(0.16, 0.36, 0.62),
        Color::srgb(0.24, 0.48, 0.78),
    );
    let b_spd = spawn_btn(
        &mut commands,
        "SPEED [1-4]",
        PauseMenuAction::ReplayCycleSpeed,
        Color::srgb(0.20, 0.26, 0.36),
        Color::srgb(0.30, 0.38, 0.52),
    );
    let b_cam = spawn_btn(
        &mut commands,
        "ANGLE [C]",
        PauseMenuAction::ReplayCycleCamera,
        Color::srgb(0.20, 0.26, 0.36),
        Color::srgb(0.30, 0.38, 0.52),
    );
    let b_exit = spawn_btn(
        &mut commands,
        "EXIT [ESC]",
        PauseMenuAction::ReplayExit,
        Color::srgb(0.54, 0.18, 0.18),
        Color::srgb(0.70, 0.24, 0.24),
    );
    commands
        .entity(btn_row)
        .add_children(&[b_play, b_spd, b_cam, b_exit]);
    commands.entity(root).add_child(btn_row);
}

fn handle_pause_menu_actions(
    mut reader: MessageReader<PauseMenuActionMessage>,
    mut next_pause: ResMut<NextState<GamePauseState>>,
    mut next_phase: ResMut<NextState<PlayPhase>>,
    mut audio: ResMut<AudioEngine>,
    mut rig: ResMut<CameraRig>,
    mut settings: Option<ResMut<GameSettings>>,
    mut settings_menu: Option<ResMut<SettingsMenuState>>,
    buffer: Res<ReplayBuffer>,
    mut playback: ResMut<ReplayPlaybackState>,
    mut reset_writer: MessageWriter<ResetFormationMessage>,
) {
    for PauseMenuActionMessage(action) in reader.read().copied() {
        match action {
            PauseMenuAction::Resume | PauseMenuAction::ReplayExit => {
                if let Some(ref mut sm) = settings_menu {
                    sm.open = false;
                }
                next_pause.set(GamePauseState::Running);
            }
            PauseMenuAction::OpenReplay => {
                if buffer.is_available() {
                    if let Some(ref mut sm) = settings_menu {
                        sm.open = false;
                    }
                    next_pause.set(GamePauseState::InstantReplay);
                }
            }
            PauseMenuAction::OpenSettings => {
                if let Some(ref mut sm) = settings_menu {
                    sm.open = true;
                }
            }
            PauseMenuAction::CycleCamera => {
                rig.mode = rig.mode.next();
                rig.initialized = false;
                if let Some(ref mut s) = settings {
                    s.default_camera = CameraPreference::from_camera_mode(rig.mode);
                }
            }
            PauseMenuAction::ToggleMute => {
                audio.toggle_mute();
                if let Some(ref mut s) = settings {
                    s.muted = audio.muted;
                }
            }
            PauseMenuAction::VolumeDown => {
                let v = (audio.master_volume() - 0.1).clamp(0.0, 1.0);
                audio.set_master_volume(v);
                if let Some(ref mut s) = settings {
                    s.master_volume = v;
                }
            }
            PauseMenuAction::VolumeUp => {
                let v = (audio.master_volume() + 0.1).clamp(0.0, 1.0);
                audio.set_master_volume(v);
                if let Some(ref mut s) = settings {
                    s.master_volume = v;
                }
            }
            PauseMenuAction::ResetPlay => {
                next_pause.set(GamePauseState::Running);
                next_phase.set(PlayPhase::PreSnap);
                reset_writer.write(ResetFormationMessage);
            }
            PauseMenuAction::ExitToMenu => {
                next_pause.set(GamePauseState::Running);
                next_phase.set(PlayPhase::MatchSetup);
            }
            PauseMenuAction::ReplayTogglePlay => {
                playback.paused = !playback.paused;
            }
            PauseMenuAction::ReplayCycleSpeed => {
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
            PauseMenuAction::ReplayCycleCamera => {
                playback.camera_angle = playback.camera_angle.next();
            }
        }
    }
}

fn update_pause_menu_labels(
    audio: Res<AudioEngine>,
    rig: Res<CameraRig>,
    mut aud_q: Query<&mut Text, (With<PauseAudioLabel>, Without<PauseCamLabel>)>,
    mut cam_q: Query<&mut Text, (With<PauseCamLabel>, Without<PauseAudioLabel>)>,
) {
    if let Ok(mut t) = aud_q.single_mut() {
        let vol = (audio.master_volume() * 100.0).round() as u32;
        **t = format!(
            "AUDIO: {} ({}%)",
            if audio.muted { "MUTED" } else { "ON" },
            vol
        );
    }
    if let Ok(mut t) = cam_q.single_mut() {
        **t = format!("CAMERA: {}", rig.mode.label());
    }
}

fn update_replay_hud_bar(
    buffer: Res<ReplayBuffer>,
    playback: Res<ReplayPlaybackState>,
    mut status_q: Query<&mut Text, With<ReplayHudStatusText>>,
    mut fill_q: Query<&mut Node, With<ReplayTimelineFill>>,
) {
    let dur = buffer.duration_secs().max(0.01);
    let pct = ((playback.cursor_secs / dur) * 100.0).clamp(0.0, 100.0);
    if let Ok(mut n) = fill_q.single_mut() {
        n.width = percent(pct);
    }
    if let Ok(mut t) = status_q.single_mut() {
        let state_str = if playback.paused { "PAUSED" } else { "PLAYING" };
        **t = format!(
            "PGFL INSTANT REPLAY  •  {} ({:.2}x)  •  {}  •  {:.1}s / {:.1}s  •  [A/D] Scrub  [Q/E] Orbit",
            state_str,
            playback.speed,
            playback.camera_angle.label(),
            playback.cursor_secs,
            dur,
        );
    }
}
