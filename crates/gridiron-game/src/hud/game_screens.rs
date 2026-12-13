use bevy::prelude::*;
use gridiron_core::{SnapKind, TeamSide};

use crate::field::MatchState;
use crate::gamepad::GamepadFrameState;
use crate::play::{CpuCoordinatorState, ResetFormationMessage};
use crate::player::PlayPhase;
use crate::season_ui::ActiveSeasonSession;
use crate::setup::StartMatchMessage;

pub struct GameScreensPlugin;

impl Plugin for GameScreensPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ActiveGameScreen>()
            .add_message::<GameScreenActionMessage>()
            .add_systems(
                Update,
                (
                    sync_halftime_and_postgame_screen,
                    handle_game_screen_actions,
                )
                    .chain(),
            );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ScreenKind {
    #[default]
    None,
    Halftime,
    PostGame,
}

#[derive(Resource, Default)]
struct ActiveGameScreen {
    kind: ScreenKind,
    entity: Option<Entity>,
}

#[derive(Component)]
struct GameScreenOverlayRoot;

#[derive(Component, Clone, Copy)]
enum GameScreenAction {
    StartSecondHalf,
    Rematch,
    NewMatchup,
    ReturnToSeasonHub,
}

#[derive(Message, Clone, Copy)]
struct GameScreenActionMessage(GameScreenAction);

fn sync_halftime_and_postgame_screen(
    mut commands: Commands,
    phase: Res<State<PlayPhase>>,
    match_state: Res<MatchState>,
    mut season_session: Option<ResMut<ActiveSeasonSession>>,
    mut active: ResMut<ActiveGameScreen>,
) {
    let desired = if *phase.get() == PlayPhase::PreSnap {
        match match_state.rules.snap_kind {
            SnapKind::Halftime => ScreenKind::Halftime,
            SnapKind::GameOver => ScreenKind::PostGame,
            _ => ScreenKind::None,
        }
    } else {
        ScreenKind::None
    };

    if active.kind == desired {
        return;
    }

    if let Some(old_e) = active.entity.take() {
        commands.entity(old_e).despawn();
    }
    active.kind = desired;

    if desired == ScreenKind::None {
        return;
    }

    // If finishing a PGFL Season game, commit the score & stats once and auto-save!
    let mut is_season_match = false;
    if desired == ScreenKind::PostGame {
        if let Some(sess) = season_session.as_deref_mut() {
            if let Some(ctx) = sess.in_season_match.as_mut() {
                is_season_match = true;
                if !ctx.committed {
                    ctx.committed = true;
                    let game_idx = ctx.game_idx;
                    let hs = match_state.rules.home_score;
                    let as_ = match_state.rules.away_score;
                    let went_ot = match_state.rules.is_overtime();
                    if let Some(ref mut season) = sess.season {
                        season.record_current_stage_game_and_advance(
                            &match_state.league,
                            game_idx,
                            hs,
                            as_,
                            went_ot,
                            Some(&match_state.stats),
                        );
                    }
                    if !cfg!(test) {
                        sess.save_if_active();
                    }
                }
            }
        }
    }

    let overlay = spawn_broadcast_report(&mut commands, &match_state, desired, is_season_match);
    active.entity = Some(overlay);
}

fn spawn_report_button(
    commands: &mut Commands,
    label: &str,
    action: GameScreenAction,
    base: Color,
    hover: Color,
) -> Entity {
    commands
        .spawn((
            action,
            Node {
                padding: UiRect::axes(px(22.0), px(10.0)),
                border: UiRect::all(px(1.5)),
                border_radius: BorderRadius::all(px(6.0)),
                ..default()
            },
            BackgroundColor(base),
            BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.25)),
            children![(
                Text::new(label),
                TextFont {
                    font_size: FontSize::Px(15.0),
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
            move |_click: On<PointerClick>,
                  mut writer: MessageWriter<GameScreenActionMessage>| {
                writer.write(GameScreenActionMessage(action));
            },
        )
        .id()
}

fn spawn_broadcast_report(
    commands: &mut Commands,
    match_state: &MatchState,
    kind: ScreenKind,
    is_season_match: bool,
) -> Entity {
    let rules = &match_state.rules;
    let away = match_state.away_team();
    let home = match_state.home_team();
    let stats = &match_state.stats;

    let winning_team = if rules.home_score > rules.away_score {
        Some(TeamSide::Home)
    } else if rules.away_score > rules.home_score {
        Some(TeamSide::Away)
    } else {
        None
    };

    let ot_tag = if rules.is_overtime() { " (OT)" } else { "" };
    let banner_title = match kind {
        ScreenKind::Halftime => "PGFL HALFTIME REPORT".to_string(),
        ScreenKind::PostGame => match winning_team {
            Some(TeamSide::Home) => {
                format!("FINAL{ot_tag}  //  {} WIN!", home.full_name().to_uppercase())
            }
            Some(TeamSide::Away) => {
                format!("FINAL{ot_tag}  //  {} WIN!", away.full_name().to_uppercase())
            }
            None => "FINAL  //  TIE GAME!".to_string(),
        },
        ScreenKind::None => String::new(),
    };

    let root = commands
        .spawn((
            GameScreenOverlayRoot,
            Node {
                position_type: PositionType::Absolute,
                width: percent(100.0),
                height: percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                padding: UiRect::all(px(18.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.04, 0.08, 0.78)),
        ))
        .id();

    let card = commands
        .spawn((
            Node {
                width: px(860.0),
                max_width: percent(95.0),
                padding: UiRect::all(px(20.0)),
                flex_direction: FlexDirection::Column,
                row_gap: px(12.0),
                border: UiRect::all(px(2.0)),
                border_radius: BorderRadius::all(px(10.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.05, 0.08, 0.14, 0.97)),
            BorderColor::all(Color::srgb(0.97, 0.79, 0.19)),
            BoxShadow::new(
                Color::srgba(0.0, 0.0, 0.0, 0.78),
                px(0.0),
                px(10.0),
                px(0.0),
                px(24.0),
            ),
        ))
        .id();
    commands.entity(root).add_child(card);

    // 1. Gold Broadcast Header Banner
    let header = commands
        .spawn((
            Node {
                width: percent(100.0),
                padding: UiRect::axes(px(14.0), px(10.0)),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                border_radius: BorderRadius::all(px(6.0)),
                border: UiRect::bottom(px(2.0)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.09, 0.14, 0.24)),
            BorderColor::all(Color::srgb(0.97, 0.79, 0.19)),
            children![
                (
                    Text::new(banner_title),
                    TextFont {
                        font_size: FontSize::Px(22.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.99, 0.84, 0.24)),
                ),
                (
                    Text::new(format!(
                        "{} {}  -  {} {}",
                        away.abbr, rules.away_score, rules.home_score, home.abbr
                    )),
                    TextFont {
                        font_size: FontSize::Px(20.0),
                        ..default()
                    },
                    TextColor(Color::WHITE),
                ),
            ],
        ))
        .id();
    commands.entity(card).add_child(header);

    // 2. Quarter-by-Quarter Linescore Table (Tecmo / Retro Bowl classic, with conditional OT column!)
    let aq = stats.away.points_by_quarter;
    let hq = stats.home.points_by_quarter;
    let show_ot = rules.is_overtime() || aq[4] > 0 || hq[4] > 0;
    let linescore_str = if show_ot {
        format!(
            "TEAM                 Q1    Q2    Q3    Q4    OT   |  TOTAL\n{:<18}  {:>3}   {:>3}   {:>3}   {:>3}   {:>3}   |   {:>3}\n{:<18}  {:>3}   {:>3}   {:>3}   {:>3}   {:>3}   |   {:>3}",
            format!("{} ({})", away.name, away.abbr),
            aq[0],
            aq[1],
            aq[2],
            aq[3],
            aq[4],
            rules.away_score,
            format!("{} ({})", home.name, home.abbr),
            hq[0],
            hq[1],
            hq[2],
            hq[3],
            hq[4],
            rules.home_score,
        )
    } else {
        format!(
            "TEAM                 Q1    Q2    Q3    Q4   |  TOTAL\n{:<18}  {:>3}   {:>3}   {:>3}   {:>3}   |   {:>3}\n{:<18}  {:>3}   {:>3}   {:>3}   {:>3}   |   {:>3}",
            format!("{} ({})", away.name, away.abbr),
            aq[0],
            aq[1],
            aq[2],
            aq[3],
            rules.away_score,
            format!("{} ({})", home.name, home.abbr),
            hq[0],
            hq[1],
            hq[2],
            hq[3],
            rules.home_score,
        )
    };
    let linescore = commands
        .spawn((
            Node {
                width: percent(100.0),
                padding: UiRect::all(px(12.0)),
                border_radius: BorderRadius::all(px(6.0)),
                border: UiRect::all(px(1.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.05, 0.09, 0.94)),
            BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.14)),
            children![(
                Text::new(linescore_str),
                TextFont {
                    font_size: FontSize::Px(14.0),
                    ..default()
                },
                TextColor(Color::srgb(0.92, 0.96, 1.0)),
            )],
        ))
        .id();
    commands.entity(card).add_child(linescore);

    // 3. Player of the Game / Halftime Star MVP Spotlight (Retro Bowl grade!)
    let mvp_heading = if kind == ScreenKind::Halftime {
        "FIRST-HALF STANDOUT"
    } else {
        "PLAYER OF THE GAME  //  MVP"
    };
    let mvp_text = if let Some(mvp) = stats.top_mvp(winning_team) {
        let team_abbr = match_state.team_abbr(mvp.team);
        format!(
            "* #{} {}  ({}, {})   |   GRADE: {}/10\n{}",
            mvp.jersey,
            mvp.name.to_uppercase(),
            team_abbr,
            mvp.position.short_name(),
            mvp.performance_grade(),
            mvp.headline_line(),
        )
    } else {
        "Defensive battle — no individual box-score leaders yet!".to_string()
    };
    let mvp_box = commands
        .spawn((
            Node {
                width: percent(100.0),
                padding: UiRect::all(px(12.0)),
                flex_direction: FlexDirection::Column,
                row_gap: px(4.0),
                border: UiRect::all(px(1.5)),
                border_radius: BorderRadius::all(px(6.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.14, 0.11, 0.04, 0.92)),
            BorderColor::all(Color::srgb(0.97, 0.79, 0.19)),
            children![
                (
                    Text::new(mvp_heading),
                    TextFont {
                        font_size: FontSize::Px(12.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.99, 0.84, 0.26)),
                ),
                (
                    Text::new(mvp_text),
                    TextFont {
                        font_size: FontSize::Px(15.0),
                        ..default()
                    },
                    TextColor(Color::WHITE),
                ),
            ],
        ))
        .id();
    commands.entity(card).add_child(mvp_box);

    // 4. Two-Column Body: Team Comparison (Left) + Individual Box-Score Leaders (Right)
    let team_cmp_str = format!(
        "TEAM STATS         {:>6}    {:>6}\nTOTAL YARDS        {:>6}    {:>6}\nPASSING YARDS      {:>6}    {:>6}\nRUSHING YARDS      {:>6}    {:>6}\nFIRST DOWNS        {:>6}    {:>6}\n3RD DOWN CONV     {:>2}/{:<2}     {:>2}/{:<2}\nSACKS RECORDED     {:>6}    {:>6}\nTURNOVERS          {:>6}    {:>6}\nPENALTIES (YDS)  {:>2} ({:>3})  {:>2} ({:>3})",
        away.abbr,
        home.abbr,
        stats.away.total_yards,
        stats.home.total_yards,
        stats.away.passing_yards,
        stats.home.passing_yards,
        stats.away.rushing_yards,
        stats.home.rushing_yards,
        stats.away.first_downs,
        stats.home.first_downs,
        stats.away.third_down_conversions,
        stats.away.third_down_attempts,
        stats.home.third_down_conversions,
        stats.home.third_down_attempts,
        stats.away.sacks_recorded,
        stats.home.sacks_recorded,
        stats.away.turnovers,
        stats.home.turnovers,
        stats.away.penalties,
        stats.away.penalty_yards,
        stats.home.penalties,
        stats.home.penalty_yards,
    );

    let mut leaders_lines: Vec<String> = Vec::new();
    leaders_lines.push("PASSING LEADERS".to_string());
    let pass_l = stats.passing_leaders(2);
    if pass_l.is_empty() {
        leaders_lines.push("  —".to_string());
    } else {
        for p in pass_l {
            leaders_lines.push(format!(
                "  {} ({})  {}/{} {} YDS {} TD {} INT",
                p.name,
                match_state.team_abbr(p.team),
                p.pass_comp,
                p.pass_att,
                p.pass_yards,
                p.pass_tds,
                p.pass_ints
            ));
        }
    }
    leaders_lines.push("RUSHING LEADERS".to_string());
    let rush_l = stats.rushing_leaders(2);
    if rush_l.is_empty() {
        leaders_lines.push("  —".to_string());
    } else {
        for p in rush_l {
            leaders_lines.push(format!(
                "  {} ({})  {} ATT  {} YDS  {} TD",
                p.name,
                match_state.team_abbr(p.team),
                p.rush_att,
                p.rush_yards,
                p.rush_tds
            ));
        }
    }
    leaders_lines.push("RECEIVING LEADERS".to_string());
    let rec_l = stats.receiving_leaders(2);
    if rec_l.is_empty() {
        leaders_lines.push("  —".to_string());
    } else {
        for p in rec_l {
            leaders_lines.push(format!(
                "  {} ({})  {} REC  {} YDS  {} TD",
                p.name,
                match_state.team_abbr(p.team),
                p.receptions,
                p.rec_yards,
                p.rec_tds
            ));
        }
    }
    leaders_lines.push("DEFENSIVE LEADERS".to_string());
    let def_l = stats.defense_leaders(2);
    if def_l.is_empty() {
        leaders_lines.push("  —".to_string());
    } else {
        for p in def_l {
            leaders_lines.push(format!(
                "  {} ({})  {} TKL  {} SCK  {} INT  {} FR",
                p.name,
                match_state.team_abbr(p.team),
                p.tackles,
                p.sacks,
                p.def_ints,
                p.fumble_recoveries
            ));
        }
    }

    let body_row = commands
        .spawn((
            Node {
                width: percent(100.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                column_gap: px(12.0),
                ..default()
            },
            children![
                (
                    Node {
                        width: percent(44.0),
                        padding: UiRect::all(px(12.0)),
                        border_radius: BorderRadius::all(px(6.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.08, 0.11, 0.18, 0.94)),
                    children![(
                        Text::new(team_cmp_str),
                        TextFont {
                            font_size: FontSize::Px(13.0),
                            ..default()
                        },
                        TextColor(Color::srgb(0.88, 0.93, 0.99)),
                    )],
                ),
                (
                    Node {
                        width: percent(54.0),
                        padding: UiRect::all(px(12.0)),
                        border_radius: BorderRadius::all(px(6.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.08, 0.11, 0.18, 0.94)),
                    children![(
                        Text::new(leaders_lines.join("\n")),
                        TextFont {
                            font_size: FontSize::Px(12.5),
                            ..default()
                        },
                        TextColor(Color::srgb(0.90, 0.94, 0.99)),
                    )],
                ),
            ],
        ))
        .id();
    commands.entity(card).add_child(body_row);

    // 5. Action Buttons Footer
    let footer = commands
        .spawn(Node {
            width: percent(100.0),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::Center,
            column_gap: px(14.0),
            ..default()
        })
        .id();
    commands.entity(card).add_child(footer);

    match kind {
        ScreenKind::Halftime => {
            let btn = spawn_report_button(
                commands,
                "[ENTER / SPACE]  START 2ND HALF KICKOFF",
                GameScreenAction::StartSecondHalf,
                Color::srgb(0.14, 0.52, 0.25),
                Color::srgb(0.20, 0.68, 0.34),
            );
            commands.entity(footer).add_child(btn);
        }
        ScreenKind::PostGame => {
            if is_season_match {
                let hub_btn = spawn_report_button(
                    commands,
                    "[ENTER]  RETURN TO PGFL SEASON HUB",
                    GameScreenAction::ReturnToSeasonHub,
                    Color::srgb(0.76, 0.58, 0.10),
                    Color::srgb(0.92, 0.72, 0.18),
                );
                commands.entity(footer).add_child(hub_btn);
            } else {
                let rematch_btn = spawn_report_button(
                    commands,
                    "[R]  INSTANT REMATCH",
                    GameScreenAction::Rematch,
                    Color::srgb(0.14, 0.52, 0.25),
                    Color::srgb(0.20, 0.68, 0.34),
                );
                let new_btn = spawn_report_button(
                    commands,
                    "[ENTER]  NEW MATCHUP",
                    GameScreenAction::NewMatchup,
                    Color::srgb(0.16, 0.26, 0.44),
                    Color::srgb(0.24, 0.38, 0.62),
                );
                commands.entity(footer).add_child(rematch_btn);
                commands.entity(footer).add_child(new_btn);
            }
        }
        ScreenKind::None => {}
    }

    root
}

fn handle_game_screen_actions(
    mut reader: MessageReader<GameScreenActionMessage>,
    keys: Res<ButtonInput<KeyCode>>,
    gp: Res<GamepadFrameState>,
    active: Res<ActiveGameScreen>,
    season_session: Option<Res<ActiveSeasonSession>>,
    mut match_state: ResMut<MatchState>,
    mut cpu_coord: ResMut<CpuCoordinatorState>,
    mut reset_writer: MessageWriter<ResetFormationMessage>,
    mut start_writer: MessageWriter<StartMatchMessage>,
    mut next_phase: ResMut<NextState<PlayPhase>>,
) {
    let in_season = season_session
        .as_deref()
        .is_some_and(ActiveSeasonSession::is_in_season_match);
    let mut action = reader.read().next().map(|m| m.0);
    if action.is_none() {
        match active.kind {
            ScreenKind::PostGame if keys.just_pressed(KeyCode::Enter) || gp.south_just_pressed => {
                action = Some(if in_season {
                    GameScreenAction::ReturnToSeasonHub
                } else {
                    GameScreenAction::NewMatchup
                });
            }
            ScreenKind::PostGame
                if !in_season && (keys.just_pressed(KeyCode::KeyR) || gp.west_just_pressed) =>
            {
                action = Some(GameScreenAction::Rematch);
            }
            _ => {}
        }
    }

    let Some(act) = action else {
        return;
    };

    match act {
        GameScreenAction::StartSecondHalf => {
            match_state.rules.start_second_half();
            cpu_coord.play_called_for_snap = false;
            reset_writer.write(ResetFormationMessage);
        }
        GameScreenAction::Rematch => {
            let cfg = match_state.rules.config.clone();
            match_state.start_new_match(cfg);
            cpu_coord.play_called_for_snap = false;
            reset_writer.write(ResetFormationMessage);
            let _ = &mut start_writer;
        }
        GameScreenAction::NewMatchup => {
            next_phase.set(PlayPhase::MatchSetup);
        }
        GameScreenAction::ReturnToSeasonHub => {
            next_phase.set(PlayPhase::SeasonHub);
        }
    }
    for _ in reader.read() {}
}
