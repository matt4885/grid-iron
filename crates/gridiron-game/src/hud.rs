use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use gridiron_core::SnapKind;

use crate::audio::AudioEngine;
use crate::ball::ThrowChargeState;
use crate::camera::{CameraMode, CameraRig};
use crate::field::MatchState;
use crate::kicking::{KickMeterState, WindState};
use crate::officiating::OfficiatingState;
use crate::player::{ControlState, FootballPlayer, PlayPhase};
use crate::weather::WorldWeatherState;

pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_hud)
            .add_systems(Update, update_hud);
    }
}

#[derive(Component)]
struct HudRoot;

#[derive(Component)]
struct ScoreboardText;

#[derive(Component)]
struct HeadlineText;

#[derive(Component)]
struct PlayerCardText;

#[derive(Component)]
struct StaminaFill;

#[derive(Component)]
struct PowerBarFill;

#[derive(Component)]
struct PlaybookCardText;

#[derive(Component)]
struct AimReticle;

#[derive(Component)]
struct FlagBugNode;

fn spawn_hud(mut commands: Commands) {
    commands.spawn((
        HudRoot,
        Node {
            position_type: PositionType::Absolute,
            width: percent(100.0),
            height: percent(100.0),
            ..default()
        },
        Visibility::Hidden,
        children![
            // Top Broadcast Scoreboard Bar
            (
                Node {
                    position_type: PositionType::Absolute,
                    top: px(10.0),
                    left: px(0.0),
                    right: px(0.0),
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                children![
                    (
                        Node {
                            padding: UiRect::axes(px(18.0), px(9.0)),
                            border_radius: BorderRadius::all(px(6.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.05, 0.08, 0.14, 0.88)),
                        children![(
                            ScoreboardText,
                            Text::new("PGFL"),
                            TextFont {
                                font_size: FontSize::Px(16.0),
                                ..default()
                            },
                            TextColor(Color::srgb(0.95, 0.96, 0.98)),
                        )],
                    ),
                    (
                        FlagBugNode,
                        Node {
                            margin: UiRect::left(px(10.0)),
                            padding: UiRect::axes(px(14.0), px(9.0)),
                            border_radius: BorderRadius::all(px(6.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.98, 0.82, 0.06)),
                        Visibility::Hidden,
                        children![(
                            Text::new("FLAG"),
                            TextFont {
                                font_size: FontSize::Px(16.0),
                                ..default()
                            },
                            TextColor(Color::srgb(0.06, 0.06, 0.08)),
                        )],
                    ),
                ],
            ),
            // Center Headline / Decision Banner
            (
                Node {
                    position_type: PositionType::Absolute,
                    top: px(60.0),
                    left: px(0.0),
                    right: px(0.0),
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                children![(
                    HeadlineText,
                    Text::new(""),
                    TextFont {
                        font_size: FontSize::Px(22.0),
                        ..default()
                    },
                    TextColor(Color::srgb(1.0, 0.86, 0.20)),
                )],
            ),
            // Center Aim Reticle
            (
                AimReticle,
                Node {
                    position_type: PositionType::Absolute,
                    left: percent(50.0),
                    top: percent(50.0),
                    width: px(8.0),
                    height: px(8.0),
                    margin: UiRect {
                        left: px(-4.0),
                        top: px(-4.0),
                        ..default()
                    },
                    border_radius: BorderRadius::all(px(4.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.78)),
            ),
            // Bottom-Left Controlled Player & Stamina/Power Card
            (
                Node {
                    position_type: PositionType::Absolute,
                    bottom: px(14.0),
                    left: px(14.0),
                    width: px(300.0),
                    padding: UiRect::all(px(12.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: px(7.0),
                    border_radius: BorderRadius::all(px(6.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.05, 0.08, 0.14, 0.85)),
                children![
                    (
                        PlayerCardText,
                        Text::new("Player"),
                        TextFont {
                            font_size: FontSize::Px(14.0),
                            ..default()
                        },
                        TextColor(Color::srgb(0.92, 0.95, 1.0)),
                    ),
                    (
                        Node {
                            width: percent(100.0),
                            height: px(9.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.20, 0.24, 0.30, 0.9)),
                        children![(
                            StaminaFill,
                            Node {
                                width: percent(100.0),
                                height: percent(100.0),
                                ..default()
                            },
                            BackgroundColor(Color::srgb(0.22, 0.82, 0.42)),
                        )],
                    ),
                    (
                        Node {
                            width: percent(100.0),
                            height: px(10.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.20, 0.24, 0.30, 0.9)),
                        children![(
                            PowerBarFill,
                            Node {
                                width: percent(0.0),
                                height: percent(100.0),
                                ..default()
                            },
                            BackgroundColor(Color::srgb(0.18, 0.85, 1.0)),
                        )],
                    ),
                ],
            ),
            // Bottom-Right Playbook & Situation Controls Card
            (
                Node {
                    position_type: PositionType::Absolute,
                    bottom: px(14.0),
                    right: px(14.0),
                    width: px(400.0),
                    padding: UiRect::all(px(12.0)),
                    border_radius: BorderRadius::all(px(6.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.05, 0.08, 0.14, 0.85)),
                children![(
                    PlaybookCardText,
                    Text::new("Playbook"),
                    TextFont {
                        font_size: FontSize::Px(13.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.86, 0.90, 0.95)),
                )],
            ),
        ],
    ));
}

fn timeout_dots(count: u8) -> &'static str {
    match count {
        0 => "---",
        1 => "*--",
        2 => "**-",
        _ => "***",
    }
}

#[derive(SystemParam)]
struct HudStateParams<'w> {
    phase: Res<'w, State<PlayPhase>>,
    match_state: Res<'w, MatchState>,
    wind: Res<'w, WindState>,
    weather: Res<'w, WorldWeatherState>,
    officiating: Res<'w, OfficiatingState>,
    audio: Res<'w, AudioEngine>,
    rig: Res<'w, CameraRig>,
    control: Res<'w, ControlState>,
    throw_charge: Res<'w, ThrowChargeState>,
    kick_meter: Res<'w, KickMeterState>,
}

fn update_hud(
    hud: HudStateParams,
    players: Query<&FootballPlayer>,
    mut hud_root: Query<&mut Visibility, (With<HudRoot>, Without<AimReticle>, Without<FlagBugNode>)>,
    mut scoreboard: Query<
        &mut Text,
        (
            With<ScoreboardText>,
            Without<HeadlineText>,
            Without<PlayerCardText>,
            Without<PlaybookCardText>,
        ),
    >,
    mut headline: Query<
        &mut Text,
        (
            With<HeadlineText>,
            Without<ScoreboardText>,
            Without<PlayerCardText>,
            Without<PlaybookCardText>,
        ),
    >,
    mut player_card: Query<
        &mut Text,
        (
            With<PlayerCardText>,
            Without<ScoreboardText>,
            Without<HeadlineText>,
            Without<PlaybookCardText>,
        ),
    >,
    mut playbook_card: Query<
        &mut Text,
        (
            With<PlaybookCardText>,
            Without<ScoreboardText>,
            Without<HeadlineText>,
            Without<PlayerCardText>,
        ),
    >,
    mut stamina_bar: Query<&mut Node, (With<StaminaFill>, Without<PowerBarFill>)>,
    mut power_bar: Query<
        (&mut Node, &mut BackgroundColor),
        (With<PowerBarFill>, Without<StaminaFill>),
    >,
    mut reticle: Query<&mut Visibility, (With<AimReticle>, Without<HudRoot>, Without<FlagBugNode>)>,
    mut flag_bug: Query<&mut Visibility, (With<FlagBugNode>, Without<HudRoot>, Without<AimReticle>)>,
) {
    let HudStateParams {
        phase,
        match_state,
        wind,
        weather,
        officiating,
        audio,
        rig,
        control,
        throw_charge,
        kick_meter,
    } = hud;
    let in_setup = *phase.get() == PlayPhase::MatchSetup;
    if let Ok(mut vis) = hud_root.single_mut() {
        *vis = if in_setup {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
    }
    if in_setup {
        return;
    }

    let rules = &match_state.rules;
    let clock_str = rules.clock.format_game_clock();
    let play_clk_str = rules.clock.format_play_clock();

    if let Ok(mut text) = scoreboard.single_mut() {
        let mute_tag = if audio.muted { " [MUTED]" } else { "" };
        **text = format!(
            "HOME {} [{}] - [{}] {} AWAY  |  {} ({})  |  {} {}  |  {}  |  {} / {}  |  {}{}",
            rules.home_score,
            timeout_dots(rules.clock.home_timeouts),
            timeout_dots(rules.clock.away_timeouts),
            rules.away_score,
            clock_str,
            play_clk_str,
            rules.possession.label(),
            rules.down_and_distance_label(),
            rules.yard_line_label(),
            weather.displayed_kind().label(),
            weather.time_of_day.label(),
            wind.label(),
            mute_tag,
        );
    }

    if let Ok(mut vis) = flag_bug.single_mut() {
        let show_flag = officiating.ledger.has_live_flags() || officiating.pending_decision.is_some();
        *vis = if show_flag {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
    }

    if let Ok(mut text) = headline.single_mut() {
        **text = match_state.last_headline.clone();
    }

    let is_kick_presnap = rules.snap_kind.is_kick_play() && *phase.get() == PlayPhase::PreSnap;

    let mut stamina_pct = 100.0;
    if let Ok(mut text) = player_card.single_mut() {
        if control.ai_takes_over_controlled {
            **text = format!(
                "AI COACH WATCH (ALL 22 AI)\nCAM: {}\n[V] Take Manual Control",
                rig.mode.label()
            );
        } else if let Some(p) = control.controlled.and_then(|e| players.get(e).ok()) {
            stamina_pct = (p.stamina * 100.0).clamp(0.0, 100.0);
            let side_tag = if p.team == rules.possession {
                "OFF"
            } else {
                "DEF"
            };
            let meter_label = if is_kick_presnap {
                format!("KICK POWER (LOFT {:.0} deg)", kick_meter.loft_deg)
            } else {
                "STAMINA / THROW POWER".to_string()
            };
            let lock_tag = if control.auto_switch_to_receiver {
                "AUTO-SWITCH [L]"
            } else {
                "PLAYER LOCK [L]"
            };
            **text = format!(
                "#{} {} [{} - {}]  ({:.0} kg)\nCAM: {}  |  {}\n{}",
                p.jersey,
                p.position.short_name(),
                p.team.label(),
                side_tag,
                p.attributes.mass_kg,
                rig.mode.label(),
                lock_tag,
                meter_label,
            );
        }
    }

    if let Ok(mut node) = stamina_bar.single_mut() {
        node.width = percent(stamina_pct);
    }

    if let Ok((mut node, mut bg)) = power_bar.single_mut() {
        if is_kick_presnap && kick_meter.charging {
            node.width = percent((kick_meter.power * 100.0).clamp(0.0, 100.0));
            // Green sweet spot above 80% power!
            bg.0 = if kick_meter.power >= 0.80 {
                Color::srgb(0.25, 0.95, 0.42)
            } else {
                Color::srgb(1.0, 0.78, 0.16)
            };
        } else if throw_charge.charging {
            node.width = percent((throw_charge.charge * 100.0).clamp(0.0, 100.0));
            bg.0 = if throw_charge.charge > 0.75 {
                Color::srgb(1.0, 0.72, 0.12)
            } else {
                Color::srgb(0.18, 0.85, 1.0)
            };
        } else {
            node.width = percent(0.0);
        }
    }

    if let Ok(mut vis) = reticle.single_mut() {
        *vis = if rig.mode == CameraMode::CoachCam || is_kick_presnap {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
    }

    if let Ok(mut text) = playbook_card.single_mut() {
        let off_play = match_state.active_offensive_play();
        let def_play = match_state.active_defensive_play();
        let details = match rules.snap_kind {
            SnapKind::ExtraPointChoice => {
                "POST-TD TRY:\n[1] Kick Extra Point (+1)\n[2] Go For 2-Point Conversion (+2)".to_string()
            }
            SnapKind::Kickoff { .. } | SnapKind::Punt | SnapKind::FieldGoal | SnapKind::ExtraPointKick => {
                format!(
                    "SPECIAL TEAMS: {} vs {}\nA/D: Aim Kick  |  W/S: Loft Angle\nHold & Release SPACE or LMB: Kick\n(Switch back on 4th down with [1-6])\nC: Cam | Tab: Switch Player | Shift+R: Setup",
                    off_play.name, def_play.name
                )
            }
            SnapKind::Halftime => "HALFTIME — Press [ENTER] to start 2nd Half!".to_string(),
            SnapKind::GameOver => "GAME OVER — Press [ENTER] for Match Setup!".to_string(),
            SnapKind::Scrimmage | SnapKind::TwoPointConversion => {
                format!(
                    "OFF [1-6]: {} [{}]   |  [P] Punt  [F] FG\nDEF [F1-F5]: {}\n------------------------------------------\nSpace: Snap/Dive | WASD+Shift: Move | E: Handoff\nLMB: Throw/Tackle/Shove | RMB: Zoom | T: Timeout\nF6: Weather | F7: Time | F8: Mute | C: Cam | Tab: Switch",
                    off_play.name,
                    off_play.category.tag(),
                    def_play.name,
                )
            }
        };
        **text = details;
    }
}
