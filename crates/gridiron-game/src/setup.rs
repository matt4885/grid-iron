use bevy::prelude::*;
use gridiron_core::*;

use crate::camera::{CameraMode, CameraRig};
use crate::field::MatchState;
use crate::kicking::WindState;
use crate::player::{ControlState, PlayPhase};
use crate::weather::WorldWeatherState;

pub struct MatchSetupPlugin;

impl Plugin for MatchSetupPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SetupDraft>()
            .add_message::<StartMatchMessage>()
            .add_systems(OnEnter(PlayPhase::MatchSetup), spawn_setup_ui)
            .add_systems(
                Update,
                (
                    handle_setup_keyboard,
                    handle_start_match,
                    update_setup_ui_labels,
                )
                    .chain()
                    .run_if(in_state(PlayPhase::MatchSetup)),
            );
    }
}

#[derive(Message)]
struct StartMatchMessage;

#[derive(Resource)]
pub struct SetupDraft {
    pub length: GameLengthPreset,
    pub wind: WindPreset,
    pub weather: WeatherKind,
    pub time_of_day: TimeOfDayPreset,
    pub dynamic_weather: bool,
    pub officiating_mode: OfficiatingMode,
    pub opening_kicker: TeamSide,
    pub coach_watch: bool,
    pub auto_switch_to_receiver: bool,
}

impl Default for SetupDraft {
    fn default() -> Self {
        Self {
            length: GameLengthPreset::Quick,
            wind: WindPreset::Breezy,
            weather: WeatherKind::PartlyCloudy,
            time_of_day: TimeOfDayPreset::Afternoon,
            dynamic_weather: true,
            officiating_mode: OfficiatingMode::AuthenticFlags,
            opening_kicker: TeamSide::Home,
            coach_watch: false,
            auto_switch_to_receiver: false,
        }
    }
}

#[derive(Component, Clone, Copy)]
enum SetupAction {
    CycleLength,
    CycleWeather,
    CycleTimeOfDay,
    CycleWind,
    CycleRulebook,
    ToggleKickoff,
    ToggleMode,
    ToggleAutoSwitch,
    StartMatch,
}

#[derive(Component)]
struct SetupSummaryText;

fn spawn_setup_ui(mut commands: Commands) {
    let root = commands
        .spawn((
            DespawnOnExit(PlayPhase::MatchSetup),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100.0),
                height: percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.05, 0.10, 0.62)),
        ))
        .id();

    let panel = commands
        .spawn((
            Node {
                width: px(540.0),
                padding: UiRect::all(px(26.0)),
                flex_direction: FlexDirection::Column,
                row_gap: px(12.0),
                border_radius: BorderRadius::all(px(10.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.06, 0.09, 0.16, 0.96)),
            children![
                (
                    Text::new("GRID-IRON — PGFL MATCH SETUP"),
                    TextFont {
                        font_size: FontSize::Px(24.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.98, 0.82, 0.22)),
                ),
                (
                    SetupSummaryText,
                    Text::new("Configure match length, wind, and kickoff options"),
                    TextFont {
                        font_size: FontSize::Px(15.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.88, 0.92, 0.98)),
                ),
            ],
        ))
        .id();

    commands.entity(root).add_child(panel);

    let buttons = [
        ("[1/2/3] Cycle Quarter Length", SetupAction::CycleLength, false),
        ("[E] Cycle Weather Front (Clear / Rain / Storm / Snow / Fog)", SetupAction::CycleWeather, false),
        ("[T] Cycle Time of Day (Afternoon / Golden Hour / Night Lights)", SetupAction::CycleTimeOfDay, false),
        ("[W] Cycle Wind Strength", SetupAction::CycleWind, false),
        ("[R] Cycle Rulebook Officiating (Authentic / Guardrails / Off)", SetupAction::CycleRulebook, false),
        (
            "[K] Toggle Opening Kickoff (Home Kicks / Receives)",
            SetupAction::ToggleKickoff,
            false,
        ),
        (
            "[M] Toggle Mode (Player Control / Coach AI Watch)",
            SetupAction::ToggleMode,
            false,
        ),
        (
            "[L] Toggle Auto-Switch to Receiver (Player Lock ON / OFF)",
            SetupAction::ToggleAutoSwitch,
            false,
        ),
        ("[ENTER / SPACE] KICK OFF!", SetupAction::StartMatch, true),
    ];

    for (label, action, is_start) in buttons {
        let base_color = if is_start {
            Color::srgb(0.14, 0.52, 0.25)
        } else {
            Color::srgb(0.14, 0.22, 0.36)
        };
        let hover_color = if is_start {
            Color::srgb(0.20, 0.68, 0.34)
        } else {
            Color::srgb(0.22, 0.34, 0.54)
        };

        let btn = commands
            .spawn((
                action,
                Node {
                    width: percent(100.0),
                    padding: UiRect::axes(px(14.0), px(10.0)),
                    justify_content: JustifyContent::Center,
                    border_radius: BorderRadius::all(px(6.0)),
                    ..default()
                },
                BackgroundColor(base_color),
                children![(
                    Text::new(label),
                    TextFont {
                        font_size: FontSize::Px(15.0),
                        ..default()
                    },
                    TextColor(Color::WHITE),
                )],
            ))
            .observe(
                move |over: On<PointerOver>, mut bgs: Query<&mut BackgroundColor>| {
                    if let Ok(mut bg) = bgs.get_mut(over.entity) {
                        bg.0 = hover_color;
                    }
                },
            )
            .observe(
                move |out: On<PointerOut>, mut bgs: Query<&mut BackgroundColor>| {
                    if let Ok(mut bg) = bgs.get_mut(out.entity) {
                        bg.0 = base_color;
                    }
                },
            )
            .observe(
                move |_click: On<PointerClick>,
                      mut draft: ResMut<SetupDraft>,
                      mut weather: ResMut<WorldWeatherState>,
                      mut start_writer: MessageWriter<StartMatchMessage>| {
                    match action {
                        SetupAction::CycleLength => {
                            draft.length = match draft.length {
                                GameLengthPreset::Quick => GameLengthPreset::Standard,
                                GameLengthPreset::Standard => GameLengthPreset::Realistic,
                                GameLengthPreset::Realistic => GameLengthPreset::Quick,
                            };
                        }
                        SetupAction::CycleWeather => {
                            draft.weather = draft.weather.next();
                            weather.transition_to(draft.weather, 2.2);
                        }
                        SetupAction::CycleTimeOfDay => {
                            draft.time_of_day = draft.time_of_day.next();
                            weather.time_of_day = draft.time_of_day;
                        }
                        SetupAction::CycleWind => {
                            draft.wind = match draft.wind {
                                WindPreset::Calm => WindPreset::Breezy,
                                WindPreset::Breezy => WindPreset::Windy,
                                WindPreset::Windy => WindPreset::Calm,
                            };
                            weather.base_wind_preset = draft.wind;
                        }
                        SetupAction::CycleRulebook => {
                            draft.officiating_mode = draft.officiating_mode.next();
                        }
                        SetupAction::ToggleKickoff => {
                            draft.opening_kicker = draft.opening_kicker.opponent();
                        }
                        SetupAction::ToggleMode => {
                            draft.coach_watch = !draft.coach_watch;
                        }
                        SetupAction::ToggleAutoSwitch => {
                            draft.auto_switch_to_receiver = !draft.auto_switch_to_receiver;
                        }
                        SetupAction::StartMatch => {
                            start_writer.write(StartMatchMessage);
                        }
                    }
                },
            )
            .id();

        commands.entity(panel).add_child(btn);
    }
}

fn handle_setup_keyboard(
    keys: Res<ButtonInput<KeyCode>>,
    mut draft: ResMut<SetupDraft>,
    mut weather: ResMut<WorldWeatherState>,
    mut start_writer: MessageWriter<StartMatchMessage>,
) {
    if keys.just_pressed(KeyCode::Digit1) {
        draft.length = GameLengthPreset::Quick;
    } else if keys.just_pressed(KeyCode::Digit2) {
        draft.length = GameLengthPreset::Standard;
    } else if keys.just_pressed(KeyCode::Digit3) {
        draft.length = GameLengthPreset::Realistic;
    }
    if keys.just_pressed(KeyCode::KeyE) {
        draft.weather = draft.weather.next();
        weather.transition_to(draft.weather, 2.2);
    }
    if keys.just_pressed(KeyCode::KeyT) {
        draft.time_of_day = draft.time_of_day.next();
        weather.time_of_day = draft.time_of_day;
    }
    if keys.just_pressed(KeyCode::KeyW) {
        draft.wind = match draft.wind {
            WindPreset::Calm => WindPreset::Breezy,
            WindPreset::Breezy => WindPreset::Windy,
            WindPreset::Windy => WindPreset::Calm,
        };
        weather.base_wind_preset = draft.wind;
    }
    if keys.just_pressed(KeyCode::KeyR) {
        draft.officiating_mode = draft.officiating_mode.next();
    }
    if keys.just_pressed(KeyCode::KeyK) {
        draft.opening_kicker = draft.opening_kicker.opponent();
    }
    if keys.just_pressed(KeyCode::KeyM) {
        draft.coach_watch = !draft.coach_watch;
    }
    if keys.just_pressed(KeyCode::KeyL) {
        draft.auto_switch_to_receiver = !draft.auto_switch_to_receiver;
    }
    if keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::Space) {
        start_writer.write(StartMatchMessage);
    }
}

fn handle_start_match(
    mut reader: MessageReader<StartMatchMessage>,
    draft: Res<SetupDraft>,
    mut match_state: ResMut<MatchState>,
    mut wind_state: ResMut<WindState>,
    mut weather: ResMut<WorldWeatherState>,
    mut control: ResMut<ControlState>,
    mut rig: ResMut<CameraRig>,
    mut next_phase: ResMut<NextState<PlayPhase>>,
) {
    if reader.read().count() == 0 {
        return;
    }

    let cfg = MatchConfig {
        length: draft.length,
        wind: draft.wind,
        weather: draft.weather,
        time_of_day: draft.time_of_day,
        dynamic_weather: draft.dynamic_weather,
        rulebook: RulebookConfig {
            mode: draft.officiating_mode,
            ..default()
        },
        opening_kicker: draft.opening_kicker,
        timeouts_per_half: 3,
    };
    wind_state.set_from_preset(cfg.wind);
    weather.apply_match_config(&cfg);
    match_state.start_new_match(cfg);
    control.ai_takes_over_controlled = draft.coach_watch;
    control.auto_switch_to_receiver = draft.auto_switch_to_receiver;
    rig.mode = if draft.coach_watch {
        CameraMode::CoachCam
    } else {
        CameraMode::ThirdPerson
    };
    rig.initialized = false;
    next_phase.set(PlayPhase::PreSnap);
}

fn update_setup_ui_labels(
    draft: Res<SetupDraft>,
    mut summary: Query<&mut Text, With<SetupSummaryText>>,
) {
    if let Ok(mut text) = summary.single_mut() {
        let kick_str = match draft.opening_kicker {
            TeamSide::Home => "HOME Kicks Off (You Kick First!)",
            TeamSide::Away => "AWAY Kicks Off (HOME Receives!)",
        };
        let mode_str = if draft.coach_watch {
            "Coach AI Watch (All 22 AI / Coach Cam)"
        } else {
            "Player Control (3rd-Person / Switch Any Player)"
        };
        let switch_str = if draft.auto_switch_to_receiver {
            "ON (Auto-Switch to Receiver / Ball Carrier)"
        } else {
            "OFF (Player Lock — Stay on Your Player)"
        };
        **text = format!(
            "Game Length:  {}   (Play Clock: {}s)\nWeather:      {}  |  {}  |  {}\nRulebook:     {}\nOpening:      {}\nControl Mode: {}\nAuto-Switch:  {}",
            draft.length.label(),
            draft.length.play_clock_secs() as u32,
            draft.weather.label(),
            draft.time_of_day.label(),
            draft.wind.label(),
            draft.officiating_mode.label(),
            kick_str,
            mode_str,
            switch_str,
        );
    }
}
