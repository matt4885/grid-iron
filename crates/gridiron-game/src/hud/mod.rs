mod game_screens;
pub mod playbook_ui;
mod scorebug;
mod visor;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use gridiron_core::SnapKind;

use crate::audio::AudioEngine;
use crate::ball::ThrowChargeState;
use crate::camera::{CameraMode, CameraRig};
use crate::field::MatchState;
use crate::kicking::{KickMeterState, WindState};
use crate::officiating::OfficiatingState;
use crate::player::{ControlState, FootballPlayer, PlayPhase};
use crate::weather::WorldWeatherState;

use self::game_screens::GameScreensPlugin;
use self::playbook_ui::PlaybookUiPlugin;
use self::scorebug::{
    spawn_scorebug, update_scorebug_clock, update_scorebug_situation, update_scorebug_teams,
    ScoreBugAnimState,
};
use self::visor::{spawn_first_person_visor, update_first_person_visor, VisorAnimState};

pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ScoreBugAnimState>()
            .init_resource::<VisorAnimState>()
            .add_plugins((PlaybookUiPlugin, GameScreensPlugin))
            .add_systems(Startup, spawn_hud)
            .add_systems(
                Update,
                (
                    update_hud,
                    update_first_person_visor,
                    update_scorebug_teams,
                    update_scorebug_clock,
                    update_scorebug_situation,
                ),
            );
    }
}

#[derive(Component)]
struct HudRoot;

#[derive(Component)]
struct ConditionsText;

#[derive(Component)]
struct MutedBadge;

#[derive(Component)]
struct HeadlinePill;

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

fn spawn_hud(
    mut commands: Commands,
    mut images: Option<ResMut<Assets<Image>>>,
    mut visor_anim: ResMut<VisorAnimState>,
    windows: Query<&Window, With<PrimaryWindow>>,
) {
    let initial_aspect = windows
        .single()
        .ok()
        .filter(|w| w.width() > 1.0 && w.height() > 1.0)
        .map(|w| w.width() / w.height())
        .unwrap_or(16.0 / 9.0);
    visor_anim.generated_aspect_x100 = (initial_aspect * 100.0).round() as u32;
    let _visor_layer = spawn_first_person_visor(&mut commands, images.as_deref_mut(), initial_aspect);
    let scorebug_anchor = spawn_scorebug(&mut commands);

    let root = commands
        .spawn((
            HudRoot,
            GlobalZIndex(5),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100.0),
                height: percent(100.0),
                ..default()
            },
            Visibility::Hidden,
            children![
                // Top-Left Compact Field Conditions Chip (Weather / Time / Wind)
                (
                    Node {
                        position_type: PositionType::Absolute,
                        top: px(12.0),
                        left: px(14.0),
                        padding: UiRect::axes(px(10.0), px(6.0)),
                        border: UiRect::all(px(1.0)),
                        border_radius: BorderRadius::all(px(6.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.05, 0.08, 0.13, 0.80)),
                    BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.13)),
                    children![(
                        ConditionsText,
                        Text::new("PARTLY CLOUDY\nAFTERNOON  |  WIND 7 MPH NE"),
                        TextFont {
                            font_size: FontSize::Px(11.0),
                            ..default()
                        },
                        TextColor(Color::srgb(0.79, 0.85, 0.93)),
                    )],
                ),
                // Top-Right Audio Muted Indicator
                (
                    MutedBadge,
                    Node {
                        position_type: PositionType::Absolute,
                        top: px(14.0),
                        right: px(14.0),
                        padding: UiRect::axes(px(10.0), px(5.0)),
                        border: UiRect::all(px(1.0)),
                        border_radius: BorderRadius::all(px(5.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.66, 0.11, 0.15, 0.92)),
                    BorderColor::all(Color::srgba(1.0, 0.55, 0.55, 0.45)),
                    Visibility::Hidden,
                    children![(
                        Text::new("MUTED [F8]"),
                        TextFont {
                            font_size: FontSize::Px(11.0),
                            ..default()
                        },
                        TextColor(Color::WHITE),
                    )],
                ),
                // Center Headline / Decision Banner (pill-backed right below the Score Bug)
                (
                    Node {
                        position_type: PositionType::Absolute,
                        top: px(68.0),
                        left: px(0.0),
                        right: px(0.0),
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                    children![(
                        HeadlinePill,
                        Node {
                            padding: UiRect::axes(px(16.0), px(6.0)),
                            border: UiRect::all(px(1.0)),
                            border_radius: BorderRadius::all(px(5.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.04, 0.07, 0.12, 0.88)),
                        BorderColor::all(Color::srgba(0.97, 0.79, 0.19, 0.42)),
                        BoxShadow::new(
                            Color::srgba(0.0, 0.0, 0.0, 0.45),
                            px(0.0),
                            px(3.0),
                            px(0.0),
                            px(10.0),
                        ),
                        Visibility::Hidden,
                        children![(
                            HeadlineText,
                            Text::new(""),
                            TextFont {
                                font_size: FontSize::Px(16.0),
                                ..default()
                            },
                            TextColor(Color::srgb(1.0, 0.86, 0.24)),
                            TextShadow {
                                offset: Vec2::new(0.0, 1.5),
                                color: Color::srgba(0.0, 0.0, 0.0, 0.72),
                            },
                        )],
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
        ))
        .id();

    // Visor stays a top-level sibling (GlobalZIndex(1)) so it remains visible inside the
    // First-Person huddle during PlayCall even while HudRoot (GlobalZIndex(5)) is hidden!
    commands.entity(root).add_child(scorebug_anchor);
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
    mut hud_root: Query<
        &mut Visibility,
        (
            With<HudRoot>,
            Without<AimReticle>,
            Without<MutedBadge>,
            Without<HeadlinePill>,
        ),
    >,
    mut conditions_q: Query<
        &mut Text,
        (
            With<ConditionsText>,
            Without<HeadlineText>,
            Without<PlayerCardText>,
            Without<PlaybookCardText>,
        ),
    >,
    mut muted_badge: Query<
        &mut Visibility,
        (
            With<MutedBadge>,
            Without<HudRoot>,
            Without<AimReticle>,
            Without<HeadlinePill>,
        ),
    >,
    mut headline_pill: Query<
        (&mut Visibility, &mut BorderColor),
        (
            With<HeadlinePill>,
            Without<HudRoot>,
            Without<AimReticle>,
            Without<MutedBadge>,
        ),
    >,
    mut headline: Query<
        &mut Text,
        (
            With<HeadlineText>,
            Without<ConditionsText>,
            Without<PlayerCardText>,
            Without<PlaybookCardText>,
        ),
    >,
    mut player_card: Query<
        &mut Text,
        (
            With<PlayerCardText>,
            Without<ConditionsText>,
            Without<HeadlineText>,
            Without<PlaybookCardText>,
        ),
    >,
    mut playbook_card: Query<
        &mut Text,
        (
            With<PlaybookCardText>,
            Without<ConditionsText>,
            Without<HeadlineText>,
            Without<PlayerCardText>,
        ),
    >,
    mut stamina_bar: Query<&mut Node, (With<StaminaFill>, Without<PowerBarFill>)>,
    mut power_bar: Query<
        (&mut Node, &mut BackgroundColor),
        (With<PowerBarFill>, Without<StaminaFill>),
    >,
    mut reticle: Query<
        &mut Visibility,
        (
            With<AimReticle>,
            Without<HudRoot>,
            Without<MutedBadge>,
            Without<HeadlinePill>,
        ),
    >,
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
    let hide_hud = matches!(*phase.get(), PlayPhase::MatchSetup | PlayPhase::PlayCall)
        || matches!(
            match_state.rules.snap_kind,
            SnapKind::Halftime | SnapKind::GameOver
        );
    if let Ok(mut vis) = hud_root.single_mut() {
        *vis = if hide_hud {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
    }
    if hide_hud {
        return;
    }

    let rules = &match_state.rules;

    if let Ok(mut text) = conditions_q.single_mut() {
        let stadium = match_state.active_stadium();
        let cond = if stadium.is_dome {
            format!("{}\nINDOOR DOME  |  WIND 0 MPH", stadium.name.to_uppercase())
        } else {
            format!(
                "{}\n{}  |  {}  |  {}",
                stadium.name.to_uppercase(),
                weather.displayed_kind().label(),
                weather.time_of_day.label(),
                wind.label(),
            )
        };
        if **text != cond {
            **text = cond;
        }
    }

    if let Ok(mut vis) = muted_badge.single_mut() {
        *vis = if audio.muted {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
    }

    let has_headline = !match_state.last_headline.trim().is_empty();
    if let Ok((mut vis, mut border)) = headline_pill.single_mut() {
        *vis = if has_headline {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        border.set_all(if officiating.pending_decision.is_some() {
            Color::srgb(0.99, 0.82, 0.06)
        } else {
            Color::srgba(0.97, 0.79, 0.19, 0.42)
        });
    }

    if let Ok(mut text) = headline.single_mut()
        && **text != match_state.last_headline
    {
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
            let star = if p.is_star { "* " } else { "" };
            **text = format!(
                "{}#{} {}  {} {} OVR [{} - {}]\nCAM: {}  |  {}\n{}",
                star,
                p.jersey,
                p.name,
                p.position.short_name(),
                p.overall,
                match_state.team_abbr(p.team),
                side_tag,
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
        let user_team = control.user_team;
        let user_on_offense = user_team.is_none_or(|t| t == rules.possession);

        let details = match rules.snap_kind {
            SnapKind::ExtraPointChoice => {
                if user_on_offense {
                    "POST-TD TRY:\n[1] Kick Extra Point (+1)\n[2] Go For 2-Point Conversion (+2)"
                        .to_string()
                } else {
                    "POST-TD TRY:\nCPU deciding Extra Point vs 2-Point Conversion..."
                        .to_string()
                }
            }
            SnapKind::Kickoff { .. }
            | SnapKind::Punt
            | SnapKind::FieldGoal
            | SnapKind::ExtraPointKick => {
                if user_on_offense {
                    format!(
                        "SPECIAL TEAMS (KICKING): {}\nA/D: Aim Kick  |  W/S: Loft Angle\nHold & Release SPACE or LMB: Kick\n(Switch back on 4th down with [1-6])\nC: Cam | Tab: Switch Team | Shift+R: Setup",
                        off_play.name
                    )
                } else {
                    format!(
                        "SPECIAL TEAMS ({}): {}\nWASD+Shift: Return / Rush  |  LMB: Tackle/Shove\nSpace: Dive | Q: Nearest Def | Tab: Switch Team\nC: Cam | Shift+R: Setup",
                        if matches!(rules.snap_kind, SnapKind::FieldGoal | SnapKind::ExtraPointKick) {
                            "BLOCK"
                        } else {
                            "RETURN"
                        },
                        def_play.name
                    )
                }
            }
            SnapKind::Halftime => "HALFTIME — Press [ENTER] to start 2nd Half!".to_string(),
            SnapKind::GameOver => "GAME OVER — Press [ENTER] for Match Setup!".to_string(),
            SnapKind::Scrimmage | SnapKind::TwoPointConversion => match user_team {
                Some(t) if t == rules.possession => format!(
                    "YOUR OFFENSE ({}) [B: Huddle]: {} [{}]  |  [P] Punt [F] FG\nDEFENSE: {} CPU COORDINATOR\n------------------------------------------\nSpace: Snap/Dive | WASD+Shift: Move | E: Handoff\nLMB: Throw/Shove | RMB: Zoom | Q: Carrier | T: Timeout\nC: Cam | Tab: Switch ({}) | G: Play Art | Shift+R: Setup",
                    match_state.team_abbr(t),
                    off_play.name,
                    off_play.category.tag(),
                    match_state.team_abbr(t.opponent()),
                    match_state.team_abbr(t),
                ),
                Some(t) => format!(
                    "YOUR DEFENSE ({}) [B: Huddle]: {}\nOFFENSE: {} CPU COORDINATOR (Auto-Snap)\n------------------------------------------\nWASD: Shift Pre-Snap / Move | Space: Ready / Dive\nLMB: Tackle / Shed | F: Jump/Swat | Q: Nearest Def\nC: Cam | Tab: Switch ({}) | T: Timeout | Shift+R: Setup",
                    match_state.team_abbr(t),
                    def_play.name,
                    match_state.team_abbr(t.opponent()),
                    match_state.team_abbr(t),
                ),
                None => format!(
                    "COACH WATCH — OFF [1-6]: {} [{}] | [P] Punt [F] FG\nDEF [F1-F5]: {}\n------------------------------------------\nSpace: Snap | C: Cam | V: Toggle AI | T: Timeout\nF6: Weather | F7: Time | F8: Mute | Shift+R: Setup",
                    off_play.name,
                    off_play.category.tag(),
                    def_play.name,
                ),
            },
        };
        **text = details;
    }
}
