use bevy::prelude::*;
use gridiron_core::*;

use crate::camera::{CameraMode, CameraRig};
use crate::field::MatchState;
use crate::gamepad::GamepadFrameState;
use crate::kicking::WindState;
use crate::play::{CpuCoordinatorState, PreferredControlSlot};
use crate::player::{ControlState, PlayPhase};
use crate::settings::{GameSettings, SettingsMenuState};
use crate::setup::UserTeamMode;
use crate::weather::WorldWeatherState;

pub struct SeasonPlugin;

impl Plugin for SeasonPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ActiveSeasonSession>()
            .add_message::<SeasonUiActionMessage>()
            .add_systems(OnEnter(PlayPhase::SeasonHub), on_enter_season_hub)
            .add_systems(
                Update,
                (
                    handle_season_hub_keyboard,
                    handle_season_ui_actions,
                    rebuild_season_hub_if_dirty,
                )
                    .chain()
                    .run_if(in_state(PlayPhase::SeasonHub)),
            );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SeasonTab {
    #[default]
    Schedule,
    Standings,
    Playoffs,
    Leaders,
}

#[derive(Debug, Clone)]
pub struct SeasonMatchContext {
    pub game_idx: usize,
    pub committed: bool,
}

/// Active PGFL Season & Playoff session shared across `SeasonHub` and postgame reporting.
#[derive(Resource)]
pub struct ActiveSeasonSession {
    pub season: Option<SeasonState>,
    pub in_season_match: Option<SeasonMatchContext>,
    pub selected_team_idx: usize,
    pub draft_length: GameLengthPreset,
    pub active_tab: SeasonTab,
    pub status_banner: String,
    pub dirty: bool,
    pub ui_root: Option<Entity>,
    pub tried_autoload: bool,
}

impl Default for ActiveSeasonSession {
    fn default() -> Self {
        Self {
            season: None,
            in_season_match: None,
            selected_team_idx: 0,
            draft_length: GameLengthPreset::Quick,
            active_tab: SeasonTab::Schedule,
            status_banner: String::new(),
            dirty: false,
            ui_root: None,
            tried_autoload: false,
        }
    }
}

impl ActiveSeasonSession {
    pub fn is_in_season_match(&self) -> bool {
        self.in_season_match.is_some()
    }

    pub fn save_if_active(&mut self) {
        if let Some(ref season) = self.season {
            let path = default_season_save_path();
            match save_season_ron(&path, season) {
                Ok(()) => {
                    self.status_banner = format!("SAVED: {}", path.display());
                }
                Err(e) => {
                    self.status_banner = format!("SAVE FAILED: {e}");
                }
            }
        }
    }
}

#[derive(Component, Clone, Copy)]
enum SeasonUiAction {
    PrevTeam,
    NextTeam,
    CycleLength,
    StartNewSeason,
    LoadSavedSeason,
    ResetToNewSeasonScreen,
    SelectTab(SeasonTab),
    PlayUserGame,
    SimUserGame,
    SimWholeStage,
    StartNextSeason,
    OpenSettings,
    BackToExhibition,
}

#[derive(Message, Clone, Copy)]
struct SeasonUiActionMessage(SeasonUiAction);

#[derive(Component)]
struct SeasonHubUiRoot;

fn on_enter_season_hub(
    mut session: ResMut<ActiveSeasonSession>,
    match_state: Res<MatchState>,
    mut commands: Commands,
) {
    // Attempt automatic load of existing PGFL season save once (skip in unit tests so tests stay deterministic!)
    if !cfg!(test) && !session.tried_autoload && session.season.is_none() {
        session.tried_autoload = true;
        let path = default_season_save_path();
        if path.is_file() {
            if let Ok(loaded) = load_season_ron(&path) {
                session.season = Some(loaded);
                session.status_banner = "LOADED SAVED PGFL SEASON".to_string();
            }
        }
    }
    session.in_season_match = None;
    session.dirty = false;
    if let Some(old) = session.ui_root.take() {
        commands.entity(old).despawn();
    }
    let root = spawn_season_hub_ui(&mut commands, &session, &match_state.league);
    session.ui_root = Some(root);
}

fn rebuild_season_hub_if_dirty(
    mut commands: Commands,
    mut session: ResMut<ActiveSeasonSession>,
    match_state: Res<MatchState>,
) {
    if !session.dirty {
        return;
    }
    session.dirty = false;
    if let Some(old) = session.ui_root.take() {
        commands.entity(old).despawn();
    }
    let root = spawn_season_hub_ui(&mut commands, &session, &match_state.league);
    session.ui_root = Some(root);
}

fn handle_season_hub_keyboard(
    keys: Res<ButtonInput<KeyCode>>,
    gp: Res<GamepadFrameState>,
    settings_menu: Option<Res<SettingsMenuState>>,
    session: Res<ActiveSeasonSession>,
    mut writer: MessageWriter<SeasonUiActionMessage>,
) {
    if settings_menu
        .as_deref()
        .is_some_and(|m| m.blocks_underlying_input())
    {
        return;
    }
    if keys.just_pressed(KeyCode::Escape) || gp.east_just_pressed {
        writer.write(SeasonUiActionMessage(SeasonUiAction::BackToExhibition));
        return;
    }
    if session.season.is_none() {
        if keys.just_pressed(KeyCode::ArrowLeft) || keys.just_pressed(KeyCode::KeyA) || gp.nav_left || gp.lb_just_pressed {
            writer.write(SeasonUiActionMessage(SeasonUiAction::PrevTeam));
        } else if keys.just_pressed(KeyCode::ArrowRight) || keys.just_pressed(KeyCode::KeyD) || gp.nav_right || gp.rb_just_pressed {
            writer.write(SeasonUiActionMessage(SeasonUiAction::NextTeam));
        } else if gp.west_just_pressed {
            writer.write(SeasonUiActionMessage(SeasonUiAction::CycleLength));
        } else if keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::Space) || gp.south_just_pressed {
            writer.write(SeasonUiActionMessage(SeasonUiAction::StartNewSeason));
        }
    } else {
        let tabs = [
            SeasonTab::Schedule,
            SeasonTab::Standings,
            SeasonTab::Playoffs,
            SeasonTab::Leaders,
        ];
        let cur_i = tabs.iter().position(|t| *t == session.active_tab).unwrap_or(0);
        if keys.just_pressed(KeyCode::Digit1) {
            writer.write(SeasonUiActionMessage(SeasonUiAction::SelectTab(SeasonTab::Schedule)));
        } else if keys.just_pressed(KeyCode::Digit2) {
            writer.write(SeasonUiActionMessage(SeasonUiAction::SelectTab(SeasonTab::Standings)));
        } else if keys.just_pressed(KeyCode::Digit3) {
            writer.write(SeasonUiActionMessage(SeasonUiAction::SelectTab(SeasonTab::Playoffs)));
        } else if keys.just_pressed(KeyCode::Digit4) {
            writer.write(SeasonUiActionMessage(SeasonUiAction::SelectTab(SeasonTab::Leaders)));
        } else if gp.lb_just_pressed {
            writer.write(SeasonUiActionMessage(SeasonUiAction::SelectTab(tabs[(cur_i + 3) % 4])));
        } else if gp.rb_just_pressed {
            writer.write(SeasonUiActionMessage(SeasonUiAction::SelectTab(tabs[(cur_i + 1) % 4])));
        } else if keys.just_pressed(KeyCode::Enter) || gp.south_just_pressed {
            writer.write(SeasonUiActionMessage(SeasonUiAction::PlayUserGame));
        } else if keys.just_pressed(KeyCode::KeyS) || gp.west_just_pressed {
            writer.write(SeasonUiActionMessage(SeasonUiAction::SimWholeStage));
        }
    }
}

fn handle_season_ui_actions(
    mut reader: MessageReader<SeasonUiActionMessage>,
    mut session: ResMut<ActiveSeasonSession>,
    mut match_state: ResMut<MatchState>,
    mut wind_state: ResMut<WindState>,
    mut weather: ResMut<WorldWeatherState>,
    mut control: ResMut<ControlState>,
    mut preferred: ResMut<PreferredControlSlot>,
    mut cpu_coord: ResMut<CpuCoordinatorState>,
    mut rig: ResMut<CameraRig>,
    settings: Option<Res<GameSettings>>,
    mut settings_menu: Option<ResMut<SettingsMenuState>>,
    mut next_phase: ResMut<NextState<PlayPhase>>,
) {
    let n = match_state.league.teams.len().max(1);
    for SeasonUiActionMessage(act) in reader.read().copied() {
        match act {
            SeasonUiAction::PrevTeam => {
                session.selected_team_idx = (session.selected_team_idx + n - 1) % n;
                session.dirty = true;
            }
            SeasonUiAction::NextTeam => {
                session.selected_team_idx = (session.selected_team_idx + 1) % n;
                session.dirty = true;
            }
            SeasonUiAction::CycleLength => {
                session.draft_length = match session.draft_length {
                    GameLengthPreset::Quick => GameLengthPreset::Standard,
                    GameLengthPreset::Standard => GameLengthPreset::Realistic,
                    GameLengthPreset::Realistic => GameLengthPreset::Quick,
                };
                session.dirty = true;
            }
            SeasonUiAction::StartNewSeason => {
                let team_id = match_state.league.team_by_index(session.selected_team_idx).id.clone();
                let cfg = MatchConfig {
                    length: session.draft_length,
                    overtime_mode: OvertimeRuleMode::TiesAllowed,
                    ..Default::default()
                };
                let seed = (session.selected_team_idx as u64 + 1) * 0x9E37_79B9 + 2026;
                session.season = Some(SeasonState::new(&match_state.league, team_id, cfg, seed));
                session.active_tab = SeasonTab::Schedule;
                if !cfg!(test) {
                    session.save_if_active();
                }
                session.dirty = true;
            }
            SeasonUiAction::LoadSavedSeason => {
                let path = default_season_save_path();
                match load_season_ron(&path) {
                    Ok(loaded) => {
                        session.season = Some(loaded);
                        session.active_tab = SeasonTab::Schedule;
                        session.status_banner = "SAVED SEASON LOADED".to_string();
                    }
                    Err(e) => {
                        session.status_banner = format!("NO SAVE FOUND ({e})");
                    }
                }
                session.dirty = true;
            }
            SeasonUiAction::ResetToNewSeasonScreen => {
                session.season = None;
                session.in_season_match = None;
                session.dirty = true;
            }
            SeasonUiAction::SelectTab(tab) => {
                session.active_tab = tab;
                session.dirty = true;
            }
            SeasonUiAction::PlayUserGame => {
                let Some(ref season) = session.season else {
                    continue;
                };
                let Some((game_idx, game)) = season.user_next_game() else {
                    continue;
                };
                let home_id = game.home_team_id.clone();
                let away_id = game.away_team_id.clone();
                let home_idx = match_state.league.team_index_by_id(&home_id).unwrap_or(0);
                let away_idx = match_state.league.team_index_by_id(&away_id).unwrap_or(1);
                let stadium_idx =
                    stadium_index_by_id(&match_state.league.team_by_index(home_idx).home_stadium_id);
                let user_mode = if season.user_team_id == home_id {
                    UserTeamMode::Home
                } else {
                    UserTeamMode::Away
                };
                let cfg = season.match_config_for_current_stage();

                session.in_season_match = Some(SeasonMatchContext {
                    game_idx,
                    committed: false,
                });

                wind_state.set_from_preset(cfg.wind);
                weather.apply_match_config(&cfg);
                match_state.set_teams(home_idx, away_idx);
                match_state.set_stadium_idx(stadium_idx);
                match_state.start_new_match(cfg);
                control.user_team = user_mode.team_side();
                control.ai_takes_over_controlled = false;
                *preferred = PreferredControlSlot::default();
                *cpu_coord = CpuCoordinatorState::default();
                rig.mode = settings
                    .as_deref()
                    .map_or(CameraMode::ThirdPerson, |s| s.default_camera.to_camera_mode());
                rig.initialized = false;
                next_phase.set(PlayPhase::PreSnap);
            }
            SeasonUiAction::SimUserGame | SeasonUiAction::SimWholeStage => {
                if let Some(ref mut season) = session.season {
                    season.simulate_remaining_current_stage(&match_state.league);
                    if !cfg!(test) {
                        session.save_if_active();
                    }
                    session.dirty = true;
                }
            }
            SeasonUiAction::StartNextSeason => {
                if let Some(ref season) = session.season {
                    let next = season.next_season(&match_state.league);
                    session.season = Some(next);
                    session.active_tab = SeasonTab::Schedule;
                    if !cfg!(test) {
                        session.save_if_active();
                    }
                    session.dirty = true;
                }
            }
            SeasonUiAction::OpenSettings => {
                if let Some(ref mut sm) = settings_menu {
                    sm.open = true;
                }
            }
            SeasonUiAction::BackToExhibition => {
                next_phase.set(PlayPhase::MatchSetup);
            }
        }
    }
}

fn spawn_season_btn(
    commands: &mut Commands,
    label: &str,
    action: SeasonUiAction,
    base: Color,
    hover: Color,
    font_px: f32,
) -> Entity {
    commands
        .spawn((
            action,
            Node {
                padding: UiRect::axes(px(14.0), px(8.0)),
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
                    font_size: FontSize::Px(font_px),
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
            move |_click: On<PointerClick>, mut writer: MessageWriter<SeasonUiActionMessage>| {
                writer.write(SeasonUiActionMessage(action));
            },
        )
        .id()
}

fn spawn_season_hub_ui(
    commands: &mut Commands,
    session: &ActiveSeasonSession,
    league: &LeagueLibrary,
) -> Entity {
    let root = commands
        .spawn((
            SeasonHubUiRoot,
            DespawnOnExit(PlayPhase::SeasonHub),
            GlobalZIndex(20),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100.0),
                height: percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                padding: UiRect::all(px(16.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.04, 0.08, 0.80)),
        ))
        .id();

    let frame = commands
        .spawn((
            Node {
                width: px(960.0),
                max_width: percent(96.0),
                max_height: percent(94.0),
                padding: UiRect::all(px(18.0)),
                flex_direction: FlexDirection::Column,
                row_gap: px(12.0),
                border: UiRect::all(px(2.0)),
                border_radius: BorderRadius::all(px(10.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.05, 0.08, 0.14, 0.96)),
            BorderColor::all(Color::srgb(0.97, 0.79, 0.19)),
        ))
        .id();
    commands.entity(root).add_child(frame);

    let Some(ref season) = session.season else {
        // --- NEW SEASON FRANCHISE PICKER ---
        let team = league.team_by_index(session.selected_team_idx);
        let stad = &PGFL_STADIUMS[stadium_index_by_id(&team.home_stadium_id)];
        let header = commands
            .spawn((
                Node {
                    width: percent(100.0),
                    padding: UiRect::axes(px(14.0), px(10.0)),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    border_radius: BorderRadius::all(px(6.0)),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.08, 0.13, 0.23)),
                children![
                    (
                        Text::new("PGFL SEASON MODE  //  REGULAR SEASON + PLAYOFFS"),
                        TextFont {
                            font_size: FontSize::Px(20.0),
                            ..default()
                        },
                        TextColor(Color::srgb(0.99, 0.84, 0.24)),
                    ),
                    (
                        Text::new("3 PTS WIN  •  1 PT TIE  •  TOP-6 PLAYOFFS + PGFL BOWL"),
                        TextFont {
                            font_size: FontSize::Px(12.5),
                            ..default()
                        },
                        TextColor(Color::srgb(0.76, 0.85, 0.95)),
                    ),
                ],
            ))
            .id();
        commands.entity(frame).add_child(header);

        let picker_card = commands
            .spawn((
                Node {
                    width: percent(100.0),
                    padding: UiRect::all(px(18.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: px(10.0),
                    border: UiRect::all(px(2.0)),
                    border_radius: BorderRadius::all(px(8.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(
                    team.colors.primary.0 * 0.26 + 0.04,
                    team.colors.primary.1 * 0.26 + 0.05,
                    team.colors.primary.2 * 0.26 + 0.09,
                    0.95,
                )),
                BorderColor::all(Color::srgb(
                    team.colors.secondary.0,
                    team.colors.secondary.1,
                    team.colors.secondary.2,
                )),
                children![
                    (
                        Text::new(format!(
                            "SELECT YOUR FRANCHISE ({}/{})  —  {} ({})",
                            session.selected_team_idx + 1,
                            league.teams.len(),
                            team.full_name().to_uppercase(),
                            team.abbr
                        )),
                        TextFont {
                            font_size: FontSize::Px(22.0),
                            ..default()
                        },
                        TextColor(Color::WHITE),
                    ),
                    (
                        Text::new(format!(
                            "\"{}\"  •  HOME: {} ({})\nOFF {}  |  DEF {}  |  ST {}  •  QUARTER LENGTH: {}",
                            team.tagline,
                            stad.name,
                            if stad.is_dome { "DOME" } else { "OUTDOOR" },
                            team.offense_rating,
                            team.defense_rating,
                            team.special_teams_rating,
                            session.draft_length.label(),
                        )),
                        TextFont {
                            font_size: FontSize::Px(14.0),
                            ..default()
                        },
                        TextColor(Color::srgb(0.86, 0.91, 0.97)),
                    ),
                ],
            ))
            .id();
        commands.entity(frame).add_child(picker_card);

        let nav_row = commands
            .spawn(Node {
                width: percent(100.0),
                column_gap: px(10.0),
                justify_content: JustifyContent::Center,
                ..default()
            })
            .id();
        let prev_b = spawn_season_btn(
            commands,
            "< PREV TEAM [A]",
            SeasonUiAction::PrevTeam,
            Color::srgb(0.16, 0.24, 0.38),
            Color::srgb(0.24, 0.35, 0.54),
            14.0,
        );
        let next_b = spawn_season_btn(
            commands,
            "NEXT TEAM [D] >",
            SeasonUiAction::NextTeam,
            Color::srgb(0.16, 0.24, 0.38),
            Color::srgb(0.24, 0.35, 0.54),
            14.0,
        );
        let len_b = spawn_season_btn(
            commands,
            &format!("LENGTH: {}", session.draft_length.label()),
            SeasonUiAction::CycleLength,
            Color::srgb(0.18, 0.24, 0.34),
            Color::srgb(0.26, 0.34, 0.48),
            14.0,
        );
        commands.entity(nav_row).add_children(&[prev_b, next_b, len_b]);
        commands.entity(frame).add_child(nav_row);

        let cta_row = commands
            .spawn(Node {
                width: percent(100.0),
                column_gap: px(12.0),
                justify_content: JustifyContent::Center,
                ..default()
            })
            .id();
        let start_b = spawn_season_btn(
            commands,
            "[ENTER] START 11-WEEK PGFL SEASON",
            SeasonUiAction::StartNewSeason,
            Color::srgb(0.13, 0.52, 0.25),
            Color::srgb(0.20, 0.68, 0.34),
            16.0,
        );
        let load_b = spawn_season_btn(
            commands,
            "LOAD SAVED SEASON",
            SeasonUiAction::LoadSavedSeason,
            Color::srgb(0.18, 0.34, 0.56),
            Color::srgb(0.26, 0.46, 0.72),
            14.0,
        );
        let settings_b = spawn_season_btn(
            commands,
            "[F10] SETTINGS",
            SeasonUiAction::OpenSettings,
            Color::srgb(0.16, 0.24, 0.38),
            Color::srgb(0.24, 0.36, 0.56),
            14.0,
        );
        let back_b = spawn_season_btn(
            commands,
            "[ESC] EXHIBITION",
            SeasonUiAction::BackToExhibition,
            Color::srgb(0.32, 0.20, 0.22),
            Color::srgb(0.46, 0.28, 0.30),
            14.0,
        );
        commands
            .entity(cta_row)
            .add_children(&[start_b, load_b, settings_b, back_b]);
        commands.entity(frame).add_child(cta_row);

        return root;
    };

    // --- ACTIVE SEASON DASHBOARD ---
    let user_team = league
        .team_by_id(&season.user_team_id)
        .unwrap_or(&league.teams[0]);
    let standings = season.standings(league);
    let user_rank_row = standings
        .iter()
        .enumerate()
        .find(|(_, r)| r.team_id == season.user_team_id);
    let record_str = if let Some((rank, r)) = user_rank_row {
        format!(
            "#{}  •  {}-{}-{} ({} PTS)",
            rank + 1,
            r.wins,
            r.ties,
            r.losses,
            r.table_points
        )
    } else {
        "0-0-0 (0 PTS)".to_string()
    };
    let stage_title = if season.phase == SeasonPhase::RegularSeason {
        format!(
            "{} PGFL  //  WEEK {} OF {}",
            season.season_year,
            season.current_week + 1,
            season.weeks.len()
        )
    } else {
        format!("{} PGFL  //  {}", season.season_year, season.phase.label())
    };

    let header = commands
        .spawn((
            Node {
                width: percent(100.0),
                padding: UiRect::axes(px(14.0), px(9.0)),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                border_radius: BorderRadius::all(px(6.0)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.08, 0.13, 0.24)),
        ))
        .id();
    let header_title = commands
        .spawn((
            Text::new(stage_title),
            TextFont {
                font_size: FontSize::Px(20.0),
                ..default()
            },
            TextColor(Color::srgb(0.99, 0.84, 0.24)),
        ))
        .id();
    let header_right = commands
        .spawn(Node {
            align_items: AlignItems::Center,
            column_gap: px(12.0),
            ..default()
        })
        .id();
    let header_rec = commands
        .spawn((
            Text::new(format!(
                "{}  |  {}",
                user_team.full_name().to_uppercase(),
                record_str
            )),
            TextFont {
                font_size: FontSize::Px(13.5),
                ..default()
            },
            TextColor(Color::WHITE),
        ))
        .id();
    let header_settings = spawn_season_btn(
        commands,
        "[F10] SETTINGS",
        SeasonUiAction::OpenSettings,
        Color::srgb(0.16, 0.24, 0.38),
        Color::srgb(0.24, 0.36, 0.56),
        12.5,
    );
    commands
        .entity(header_right)
        .add_children(&[header_rec, header_settings]);
    commands
        .entity(header)
        .add_children(&[header_title, header_right]);
    commands.entity(frame).add_child(header);

    // Tab bar
    let tab_bar = commands
        .spawn(Node {
            width: percent(100.0),
            column_gap: px(8.0),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            ..default()
        })
        .id();
    let tabs_left = commands
        .spawn(Node {
            column_gap: px(6.0),
            ..default()
        })
        .id();
    for (lbl, tab) in [
        ("[1] SCHEDULE", SeasonTab::Schedule),
        ("[2] STANDINGS", SeasonTab::Standings),
        ("[3] PLAYOFFS", SeasonTab::Playoffs),
        ("[4] LEADERS", SeasonTab::Leaders),
    ] {
        let active = session.active_tab == tab;
        let b = spawn_season_btn(
            commands,
            lbl,
            SeasonUiAction::SelectTab(tab),
            if active {
                Color::srgb(0.84, 0.66, 0.12)
            } else {
                Color::srgb(0.14, 0.20, 0.32)
            },
            Color::srgb(0.95, 0.78, 0.22),
            13.0,
        );
        commands.entity(tabs_left).add_child(b);
    }
    let tabs_right = commands
        .spawn(Node {
            column_gap: px(6.0),
            ..default()
        })
        .id();
    let new_b = spawn_season_btn(
        commands,
        "NEW SEASON",
        SeasonUiAction::ResetToNewSeasonScreen,
        Color::srgb(0.24, 0.24, 0.34),
        Color::srgb(0.36, 0.36, 0.48),
        12.5,
    );
    let exit_b = spawn_season_btn(
        commands,
        "[ESC] EXHIBITION",
        SeasonUiAction::BackToExhibition,
        Color::srgb(0.42, 0.18, 0.20),
        Color::srgb(0.58, 0.24, 0.26),
        12.5,
    );
    commands.entity(tabs_right).add_children(&[new_b, exit_b]);
    commands.entity(tab_bar).add_children(&[tabs_left, tabs_right]);
    commands.entity(frame).add_child(tab_bar);

    // Tab Body
    let body_text = match session.active_tab {
        SeasonTab::Schedule => format_schedule_tab(season, league),
        SeasonTab::Standings => format_standings_tab(season, league, &standings),
        SeasonTab::Playoffs => format_playoffs_tab(season, league),
        SeasonTab::Leaders => format_leaders_tab(season, league),
    };

    let body = commands
        .spawn((
            Node {
                width: percent(100.0),
                padding: UiRect::all(px(14.0)),
                border_radius: BorderRadius::all(px(6.0)),
                border: UiRect::all(px(1.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.05, 0.09, 0.94)),
            BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.14)),
            children![(
                Text::new(body_text),
                TextFont {
                    font_size: FontSize::Px(13.5),
                    ..default()
                },
                TextColor(Color::srgb(0.90, 0.94, 0.99)),
            )],
        ))
        .id();
    commands.entity(frame).add_child(body);

    // Action Footer
    let footer = commands
        .spawn(Node {
            width: percent(100.0),
            column_gap: px(10.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        })
        .id();

    if season.phase == SeasonPhase::Complete {
        let next_b = spawn_season_btn(
            commands,
            &format!("START {} SEASON", season.season_year + 1),
            SeasonUiAction::StartNextSeason,
            Color::srgb(0.13, 0.52, 0.25),
            Color::srgb(0.20, 0.68, 0.34),
            15.0,
        );
        commands.entity(footer).add_child(next_b);
    } else {
        if season.user_next_game().is_some() {
            let play_b = spawn_season_btn(
                commands,
                "[ENTER] PLAY LIVE GAME",
                SeasonUiAction::PlayUserGame,
                Color::srgb(0.13, 0.54, 0.25),
                Color::srgb(0.20, 0.70, 0.34),
                15.0,
            );
            let sim_user_b = spawn_season_btn(
                commands,
                "SIM MY GAME",
                SeasonUiAction::SimUserGame,
                Color::srgb(0.18, 0.32, 0.52),
                Color::srgb(0.26, 0.44, 0.70),
                14.0,
            );
            commands.entity(footer).add_children(&[play_b, sim_user_b]);
        }
        let sim_wk_b = spawn_season_btn(
            commands,
            if season.phase.is_playoff() {
                "[S] SIM PLAYOFF ROUND"
            } else {
                "[S] SIM ENTIRE WEEK"
            },
            SeasonUiAction::SimWholeStage,
            Color::srgb(0.22, 0.28, 0.40),
            Color::srgb(0.32, 0.40, 0.56),
            14.0,
        );
        commands.entity(footer).add_child(sim_wk_b);
    }
    commands.entity(frame).add_child(footer);

    root
}

fn team_name_short(league: &LeagueLibrary, id: &str) -> String {
    league
        .team_by_id(id)
        .map(|t| format!("{} ({})", t.name, t.abbr))
        .unwrap_or_else(|| id.to_string())
}

fn format_schedule_tab(season: &SeasonState, league: &LeagueLibrary) -> String {
    let mut s = String::new();
    if let Some(ref top_seed) = season.regular_season_champ_id {
        s.push_str(&format!(
            "REGULAR-SEASON #1 SEED: {}\n",
            team_name_short(league, top_seed).to_uppercase()
        ));
    }
    if let Some(ref champ) = season.champion_team_id {
        s.push_str(&format!(
            "PGFL BOWL CHAMPION: {}\n",
            team_name_short(league, champ).to_uppercase()
        ));
    }
    if season.phase == SeasonPhase::Complete {
        s.push_str("\nSeason complete! Review the Standings, Playoff Bracket, or League Leaders above.");
        return s;
    }

    if let Some((_, g)) = season.user_next_game() {
        let ot_tag = if season.phase.is_playoff() {
            "PLAYOFF OVERTIME RULES"
        } else {
            "REGULATION (TIES = 1 PT)"
        };
        s.push_str(&format!(
            "YOUR MATCHUP ({}):\n  {}  @  {}   [{}]\n\n",
            g.label,
            team_name_short(league, &g.away_team_id),
            team_name_short(league, &g.home_team_id),
            ot_tag,
        ));
    } else if season.phase.is_playoff() {
        s.push_str("YOUR TEAM HAS A BYE OR IS ELIMINATED THIS ROUND — PRESS [S] TO SIM ROUND.\n\n");
    }

    s.push_str(&format!("{} SLATE:\n", season.phase.label()));
    for (_, g) in season.current_stage_games() {
        let mark = if g.involves(&season.user_team_id) { "* " } else { "  " };
        let score = match (g.away_score, g.home_score) {
            (Some(a), Some(h)) => {
                let ot = if g.went_to_overtime { " (OT)" } else { "" };
                format!("{a:>2} - {h:<2}{ot}")
            }
            _ => "  vs  ".to_string(),
        };
        s.push_str(&format!(
            "{mark}{:<22} {} {:<22}\n",
            team_name_short(league, &g.away_team_id),
            score,
            team_name_short(league, &g.home_team_id),
        ));
    }
    s
}

fn format_standings_tab(
    season: &SeasonState,
    league: &LeagueLibrary,
    standings: &[TeamStanding],
) -> String {
    let mut s = String::from(
        "PGFL STANDINGS  (3 PTS WIN  |  1 PT TIE  |  0 PTS LOSS)\n\
         POS  TEAM                     GP   W   T   L   PTS    PF   PA  DIFF  STATUS\n\
         ---------------------------------------------------------------------------\n",
    );
    for (idx, row) in standings.iter().enumerate() {
        let rank = idx + 1;
        let is_user = row.team_id == season.user_team_id;
        let status = if season.regular_season_champ_id.as_deref() == Some(row.team_id.as_str()) {
            "#1 SEED"
        } else if rank == 1 {
            "1ST PLACE"
        } else if rank <= 2 {
            "BYE SEED"
        } else if rank <= season.playoff_spots {
            "PLAYOFFS"
        } else {
            ""
        };
        let tag = if is_user { ">" } else { " " };
        s.push_str(&format!(
            "{tag}{:>2}. {:<24} {:>2}  {:>2}  {:>2}  {:>2}   {:>3}   {:>3}  {:>3}  {:>+4}  {}\n",
            rank,
            team_name_short(league, &row.team_id),
            row.games_played,
            row.wins,
            row.ties,
            row.losses,
            row.table_points,
            row.points_for,
            row.points_against,
            row.point_diff(),
            status,
        ));
        if rank == season.playoff_spots {
            s.push_str("------------------------ TOP 6 PLAYOFF CUTOFF -----------------------------\n");
        }
    }
    s
}

fn format_playoffs_tab(season: &SeasonState, league: &LeagueLibrary) -> String {
    let Some(ref bracket) = season.playoffs else {
        return format!(
            "PGFL PLAYOFF BRACKET (TOP {} QUALIFY AFTER WEEK {})\n\n\
             • #1 Seed clinches the Regular-Season Title + Wild Card Bye\n\
             • #2 Seed earns Wild Card Bye\n\
             • Wild Card: #3 vs #6  &  #4 vs #5\n\
             • Semifinals -> PGFL CHAMPIONSHIP BOWL (All Playoff Games use Overtime!)\n\n\
             Currently in Week {} of {}.",
            season.playoff_spots,
            season.weeks.len(),
            season.current_week + 1,
            season.weeks.len(),
        );
    };

    let fmt_game = |g: &ScheduledGame| -> String {
        let sc = match (g.away_score, g.home_score) {
            (Some(a), Some(h)) => {
                let ot = if g.went_to_overtime { " (OT)" } else { "" };
                format!("{a} - {h}{ot}")
            }
            _ => "TBD".to_string(),
        };
        format!(
            "  {}: {} @ {}   [{}]\n",
            g.label,
            team_name_short(league, &g.away_team_id),
            team_name_short(league, &g.home_team_id),
            sc
        )
    };

    let mut s = String::new();
    if let Some(ref top_seed) = season.regular_season_champ_id {
        s.push_str(&format!(
            "REGULAR-SEASON #1 SEED: {}\n",
            team_name_short(league, top_seed).to_uppercase()
        ));
    }
    if let Some(ref champ) = season.champion_team_id {
        s.push_str(&format!(
            "PGFL CHAMPIONSHIP BOWL WINNER: {}!\n",
            team_name_short(league, champ).to_uppercase()
        ));
    }
    s.push_str("\nBYE SEEDS:\n");
    if let Some(s1) = bracket.seeds.first() {
        s.push_str(&format!("  #1 {}\n", team_name_short(league, s1)));
    }
    if let Some(s2) = bracket.seeds.get(1) {
        s.push_str(&format!("  #2 {}\n", team_name_short(league, s2)));
    }
    s.push_str("\nWILD CARD ROUND:\n");
    for g in &bracket.wild_card {
        s.push_str(&fmt_game(g));
    }
    if !bracket.semifinals.is_empty() {
        s.push_str("\nSEMIFINALS:\n");
        for g in &bracket.semifinals {
            s.push_str(&fmt_game(g));
        }
    }
    if let Some(ref bowl) = bracket.championship {
        s.push_str("\nPGFL CHAMPIONSHIP BOWL:\n");
        s.push_str(&fmt_game(bowl));
    }
    s
}

fn format_leaders_tab(season: &SeasonState, league: &LeagueLibrary) -> String {
    let mut s = String::from("PGFL LEAGUE STAT LEADERS\n\n");
    let abbr = |tid: &str| {
        league
            .team_by_id(tid)
            .map(|t| t.abbr.as_str())
            .unwrap_or("PGF")
    };

    s.push_str("PASSING LEADERS:\n");
    for p in season.passing_leaders(4) {
        s.push_str(&format!(
            "  {:<20} ({})  {}/{}  {} YDS  {} TD  {} INT\n",
            p.name, abbr(&p.team_id), p.pass_comp, p.pass_att, p.pass_yards, p.pass_tds, p.pass_ints
        ));
    }
    s.push_str("\nRUSHING LEADERS:\n");
    for p in season.rushing_leaders(4) {
        s.push_str(&format!(
            "  {:<20} ({})  {} ATT  {} YDS  {} TD\n",
            p.name, abbr(&p.team_id), p.rush_att, p.rush_yards, p.rush_tds
        ));
    }
    s.push_str("\nRECEIVING LEADERS:\n");
    for p in season.receiving_leaders(4) {
        s.push_str(&format!(
            "  {:<20} ({})  {} REC  {} YDS  {} TD\n",
            p.name, abbr(&p.team_id), p.receptions, p.rec_yards, p.rec_tds
        ));
    }
    s.push_str("\nDEFENSE LEADERS:\n");
    for p in season.defense_leaders(4) {
        s.push_str(&format!(
            "  {:<20} ({})  {} TKL  {} SCK  {} INT\n",
            p.name, abbr(&p.team_id), p.tackles, p.sacks, p.def_ints
        ));
    }
    s
}
