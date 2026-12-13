use bevy::prelude::*;
use gridiron_core::*;

use crate::camera::{CameraMode, CameraRig};
use crate::field::MatchState;
use crate::gamepad::GamepadFrameState;
use crate::kicking::WindState;
use crate::play::{CpuCoordinatorState, PreferredControlSlot};
use crate::player::{ControlState, PlayPhase};
use crate::settings::{GameSettings, SettingsMenuState};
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
                    update_setup_ui_cards,
                )
                    .chain()
                    .run_if(in_state(PlayPhase::MatchSetup)),
            );
    }
}

#[derive(Message)]
pub struct StartMatchMessage;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UserTeamMode {
    #[default]
    Home,
    Away,
    CoachWatch,
}

impl UserTeamMode {
    pub fn next(self) -> Self {
        match self {
            UserTeamMode::Home => UserTeamMode::Away,
            UserTeamMode::Away => UserTeamMode::CoachWatch,
            UserTeamMode::CoachWatch => UserTeamMode::Home,
        }
    }

    pub fn team_side(self) -> Option<TeamSide> {
        match self {
            UserTeamMode::Home => Some(TeamSide::Home),
            UserTeamMode::Away => Some(TeamSide::Away),
            UserTeamMode::CoachWatch => None,
        }
    }
}

#[derive(Resource)]
pub struct SetupDraft {
    pub home_team_idx: usize,
    pub away_team_idx: usize,
    pub stadium_idx: usize,
    pub length: GameLengthPreset,
    pub wind: WindPreset,
    pub weather: WeatherKind,
    pub time_of_day: TimeOfDayPreset,
    pub dynamic_weather: bool,
    pub officiating_mode: OfficiatingMode,
    pub opening_kicker: TeamSide,
    pub user_team_mode: UserTeamMode,
    pub auto_switch_to_receiver: bool,
    pub overtime_mode: OvertimeRuleMode,
}

impl Default for SetupDraft {
    fn default() -> Self {
        Self {
            home_team_idx: 0,
            away_team_idx: 1,
            stadium_idx: 0,
            length: GameLengthPreset::Quick,
            wind: WindPreset::Breezy,
            weather: WeatherKind::PartlyCloudy,
            time_of_day: TimeOfDayPreset::Afternoon,
            dynamic_weather: true,
            officiating_mode: OfficiatingMode::AuthenticFlags,
            opening_kicker: TeamSide::Home,
            user_team_mode: UserTeamMode::Home,
            auto_switch_to_receiver: false,
            overtime_mode: OvertimeRuleMode::TiesAllowed,
        }
    }
}

#[derive(Component, Clone, Copy)]
enum SetupAction {
    PrevAwayTeam,
    NextAwayTeam,
    PrevHomeTeam,
    NextHomeTeam,
    CycleStadium,
    SelectMode(UserTeamMode),
    CycleLength,
    CycleWeather,
    CycleTimeOfDay,
    CycleWind,
    CycleRulebook,
    ToggleKickoff,
    ToggleAutoSwitch,
    ToggleOvertime,
    OpenSeasonHub,
    OpenSettings,
    StartMatch,
}

#[derive(Component, Clone, Copy)]
struct TeamCardHeader(TeamSide);

#[derive(Component, Clone, Copy)]
struct TeamCardTitle(TeamSide);

#[derive(Component, Clone, Copy)]
struct TeamCardTagline(TeamSide);

#[derive(Component, Clone, Copy)]
struct TeamCardRatings(TeamSide);

#[derive(Component, Clone, Copy)]
struct TeamCardStars(TeamSide);

#[derive(Component, Clone, Copy)]
struct TeamCardSwatch {
    side: TeamSide,
    kind: u8, // 0=primary, 1=secondary, 2=helmet, 3=pants
}

#[derive(Component, Clone, Copy)]
struct ModePillNode(UserTeamMode);

#[derive(Component, Clone, Copy)]
struct ModePillText(UserTeamMode);

#[derive(Component)]
struct SettingsStripText;

fn cycle_idx_skip(cur: usize, delta: isize, len: usize, skip: usize) -> usize {
    let n = len.max(2) as isize;
    let mut next = (cur as isize + delta).rem_euclid(n) as usize;
    if next == skip {
        next = (next as isize + if delta >= 0 { 1 } else { -1 }).rem_euclid(n) as usize;
    }
    next
}

/// Applies a fitting regional atmosphere preset whenever the user switches Home Team or Stadium.
/// Players can still override weather (`[E]`), time (`[T]`), or wind (`[W]`) afterward.
fn apply_stadium_atmosphere(
    stadium_id: &str,
    draft: &mut SetupDraft,
    weather: &mut WorldWeatherState,
) {
    let (w, tod, wind) = match stadium_id {
        "foundry_field" => (
            WeatherKind::Overcast,
            TimeOfDayPreset::NightLights,
            WindPreset::Breezy,
        ),
        "venom_dome" | "crown_palace_dome" | "emerald_citadel" => (
            WeatherKind::Clear,
            TimeOfDayPreset::NightLights,
            WindPreset::Calm,
        ),
        "timberline_park" => (
            WeatherKind::Rain,
            TimeOfDayPreset::Afternoon,
            WindPreset::Breezy,
        ),
        "red_canyon_arena" => (
            WeatherKind::Clear,
            TimeOfDayPreset::GoldenHour,
            WindPreset::Calm,
        ),
        "pier_77_stadium" => (
            WeatherKind::PartlyCloudy,
            TimeOfDayPreset::Afternoon,
            WindPreset::Windy,
        ),
        "frostbite_field" => (
            WeatherKind::Snow,
            TimeOfDayPreset::Afternoon,
            WindPreset::Breezy,
        ),
        "stampede_bowl" => (
            WeatherKind::Clear,
            TimeOfDayPreset::Afternoon,
            WindPreset::Breezy,
        ),
        "tidebreak_stadium" => (
            WeatherKind::Clear,
            TimeOfDayPreset::GoldenHour,
            WindPreset::Breezy,
        ),
        "old_iron_stockyard" => (
            WeatherKind::PartlyCloudy,
            TimeOfDayPreset::GoldenHour,
            WindPreset::Breezy,
        ),
        "aerie_stadium" => (
            WeatherKind::PartlyCloudy,
            TimeOfDayPreset::Afternoon,
            WindPreset::Windy,
        ),
        _ => (
            WeatherKind::PartlyCloudy,
            TimeOfDayPreset::Afternoon,
            WindPreset::Breezy,
        ),
    };
    draft.weather = w;
    draft.time_of_day = tod;
    draft.wind = wind;
    weather.transition_to(w, 1.8);
    weather.time_of_day = tod;
    weather.base_wind_preset = wind;
}

fn spawn_action_btn(
    commands: &mut Commands,
    label: &str,
    action: SetupAction,
    base_color: Color,
    hover_color: Color,
    font_size: f32,
    pad_x: f32,
    pad_y: f32,
) -> Entity {
    commands
        .spawn((
            action,
            Node {
                padding: UiRect::axes(px(pad_x), px(pad_y)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(px(1.0)),
                border_radius: BorderRadius::all(px(5.0)),
                ..default()
            },
            BackgroundColor(base_color),
            BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.18)),
            children![(
                Text::new(label),
                TextFont {
                    font_size: FontSize::Px(font_size),
                    ..default()
                },
                TextColor(Color::WHITE),
                Pickable::IGNORE,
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
                  mut match_state: ResMut<MatchState>,
                  mut weather: ResMut<WorldWeatherState>,
                  mut start_writer: MessageWriter<StartMatchMessage>,
                  mut next_phase: ResMut<NextState<PlayPhase>>,
                  mut settings_menu: Option<ResMut<SettingsMenuState>>| {
                let n = match_state.league.teams.len().max(2);
                match action {
                    SetupAction::PrevAwayTeam => {
                        draft.away_team_idx =
                            cycle_idx_skip(draft.away_team_idx, -1, n, draft.home_team_idx);
                        match_state.set_teams(draft.home_team_idx, draft.away_team_idx);
                    }
                    SetupAction::NextAwayTeam => {
                        draft.away_team_idx =
                            cycle_idx_skip(draft.away_team_idx, 1, n, draft.home_team_idx);
                        match_state.set_teams(draft.home_team_idx, draft.away_team_idx);
                    }
                    SetupAction::PrevHomeTeam => {
                        draft.home_team_idx =
                            cycle_idx_skip(draft.home_team_idx, -1, n, draft.away_team_idx);
                        match_state.set_teams(draft.home_team_idx, draft.away_team_idx);
                        draft.stadium_idx =
                            stadium_index_by_id(&match_state.home_team().home_stadium_id);
                        match_state.set_stadium_idx(draft.stadium_idx);
                        apply_stadium_atmosphere(
                            match_state.active_stadium().id,
                            &mut draft,
                            &mut weather,
                        );
                    }
                    SetupAction::NextHomeTeam => {
                        draft.home_team_idx =
                            cycle_idx_skip(draft.home_team_idx, 1, n, draft.away_team_idx);
                        match_state.set_teams(draft.home_team_idx, draft.away_team_idx);
                        draft.stadium_idx =
                            stadium_index_by_id(&match_state.home_team().home_stadium_id);
                        match_state.set_stadium_idx(draft.stadium_idx);
                        apply_stadium_atmosphere(
                            match_state.active_stadium().id,
                            &mut draft,
                            &mut weather,
                        );
                    }
                    SetupAction::CycleStadium => {
                        draft.stadium_idx = (draft.stadium_idx + 1) % PGFL_STADIUMS.len();
                        match_state.set_stadium_idx(draft.stadium_idx);
                        apply_stadium_atmosphere(
                            match_state.active_stadium().id,
                            &mut draft,
                            &mut weather,
                        );
                    }
                    SetupAction::SelectMode(m) => {
                        draft.user_team_mode = m;
                    }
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
                    SetupAction::ToggleAutoSwitch => {
                        draft.auto_switch_to_receiver = !draft.auto_switch_to_receiver;
                    }
                    SetupAction::ToggleOvertime => {
                        draft.overtime_mode = draft.overtime_mode.next();
                    }
                    SetupAction::OpenSeasonHub => {
                        next_phase.set(PlayPhase::SeasonHub);
                    }
                    SetupAction::OpenSettings => {
                        if let Some(ref mut sm) = settings_menu {
                            sm.open = true;
                        }
                    }
                    SetupAction::StartMatch => {
                        start_writer.write(StartMatchMessage);
                    }
                }
            },
        )
        .id()
}

fn spawn_team_card(commands: &mut Commands, side: TeamSide) -> Entity {
    let (prev_act, next_act, key_hint, role_tag) = match side {
        TeamSide::Away => (
            SetupAction::PrevAwayTeam,
            SetupAction::NextAwayTeam,
            "[A]",
            "AWAY • ROAD WHITE",
        ),
        TeamSide::Home => (
            SetupAction::PrevHomeTeam,
            SetupAction::NextHomeTeam,
            "[H]",
            "HOME • COLOR",
        ),
    };

    let card = commands
        .spawn((
            Node {
                width: px(395.0),
                flex_direction: FlexDirection::Column,
                row_gap: px(10.0),
                padding: UiRect::all(px(14.0)),
                border: UiRect::all(px(2.0)),
                border_radius: BorderRadius::all(px(8.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.06, 0.09, 0.16, 0.96)),
            BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.18)),
        ))
        .id();

    let header = commands
        .spawn((
            TeamCardHeader(side),
            Node {
                width: percent(100.0),
                padding: UiRect::axes(px(12.0), px(10.0)),
                flex_direction: FlexDirection::Column,
                row_gap: px(3.0),
                border_radius: BorderRadius::all(px(6.0)),
                border: UiRect::left(px(5.0)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.09, 0.21, 0.44)),
            BorderColor::all(Color::srgb(0.97, 0.79, 0.19)),
            children![
                (
                    Text::new(role_tag),
                    TextFont {
                        font_size: FontSize::Px(11.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.97, 0.85, 0.35)),
                ),
                (
                    TeamCardTitle(side),
                    Text::new("TEAM"),
                    TextFont {
                        font_size: FontSize::Px(21.0),
                        ..default()
                    },
                    TextColor(Color::WHITE),
                ),
            ],
        ))
        .id();
    commands.entity(card).add_child(header);

    // Uniform / Helmet color swatch bar
    let swatch_row = commands
        .spawn((
            Node {
                width: percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: px(6.0),
                ..default()
            },
            children![
                (
                    Text::new("KIT:"),
                    TextFont {
                        font_size: FontSize::Px(11.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.68, 0.76, 0.86)),
                ),
                (
                    TeamCardSwatch { side, kind: 0 },
                    Node {
                        width: px(28.0),
                        height: px(12.0),
                        border_radius: BorderRadius::all(px(3.0)),
                        border: UiRect::all(px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::WHITE),
                    BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.35)),
                ),
                (
                    TeamCardSwatch { side, kind: 1 },
                    Node {
                        width: px(28.0),
                        height: px(12.0),
                        border_radius: BorderRadius::all(px(3.0)),
                        border: UiRect::all(px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::WHITE),
                    BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.35)),
                ),
                (
                    TeamCardSwatch { side, kind: 2 },
                    Node {
                        width: px(28.0),
                        height: px(12.0),
                        border_radius: BorderRadius::all(px(3.0)),
                        border: UiRect::all(px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::WHITE),
                    BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.35)),
                ),
                (
                    TeamCardSwatch { side, kind: 3 },
                    Node {
                        width: px(28.0),
                        height: px(12.0),
                        border_radius: BorderRadius::all(px(3.0)),
                        border: UiRect::all(px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::WHITE),
                    BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.35)),
                ),
            ],
        ))
        .id();
    commands.entity(card).add_child(swatch_row);

    let tagline = commands
        .spawn((
            TeamCardTagline(side),
            Text::new("Franchise identity"),
            TextFont {
                font_size: FontSize::Px(12.0),
                ..default()
            },
            TextColor(Color::srgb(0.76, 0.84, 0.94)),
        ))
        .id();
    commands.entity(card).add_child(tagline);

    // Retro Bowl-style OFF / DEF / ST ratings box
    let ratings_box = commands
        .spawn((
            Node {
                width: percent(100.0),
                padding: UiRect::all(px(10.0)),
                border_radius: BorderRadius::all(px(6.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.05, 0.09, 0.92)),
            children![(
                TeamCardRatings(side),
                Text::new("OFF / DEF / ST"),
                TextFont {
                    font_size: FontSize::Px(13.0),
                    ..default()
                },
                TextColor(Color::srgb(0.98, 0.84, 0.26)),
            )],
        ))
        .id();
    commands.entity(card).add_child(ratings_box);

    // Tecmo Super Bowl "PLAYERS TO WATCH" star spotlight
    let stars_box = commands
        .spawn((
            Node {
                width: percent(100.0),
                padding: UiRect::all(px(10.0)),
                flex_direction: FlexDirection::Column,
                row_gap: px(4.0),
                border_radius: BorderRadius::all(px(6.0)),
                border: UiRect::all(px(1.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.09, 0.13, 0.21, 0.85)),
            BorderColor::all(Color::srgba(0.97, 0.79, 0.19, 0.28)),
            children![
                (
                    Text::new("PLAYERS TO WATCH"),
                    TextFont {
                        font_size: FontSize::Px(11.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.98, 0.82, 0.22)),
                ),
                (
                    TeamCardStars(side),
                    Text::new("Star players"),
                    TextFont {
                        font_size: FontSize::Px(13.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.93, 0.96, 1.0)),
                ),
            ],
        ))
        .id();
    commands.entity(card).add_child(stars_box);

    // Prev / Next team cycle buttons
    let prev_btn = spawn_action_btn(
        commands,
        "< PREV",
        prev_act,
        Color::srgb(0.14, 0.22, 0.36),
        Color::srgb(0.22, 0.34, 0.54),
        13.0,
        14.0,
        7.0,
    );
    let next_btn = spawn_action_btn(
        commands,
        &format!("NEXT {key_hint} >"),
        next_act,
        Color::srgb(0.14, 0.22, 0.36),
        Color::srgb(0.22, 0.34, 0.54),
        13.0,
        14.0,
        7.0,
    );
    let nav_row = commands
        .spawn(Node {
            width: percent(100.0),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            ..default()
        })
        .add_children(&[prev_btn, next_btn])
        .id();
    commands.entity(card).add_child(nav_row);

    card
}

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
                padding: UiRect::all(px(16.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.04, 0.08, 0.62)),
        ))
        .id();

    let frame = commands
        .spawn((
            Node {
                width: px(900.0),
                max_width: percent(96.0),
                padding: UiRect::all(px(20.0)),
                flex_direction: FlexDirection::Column,
                row_gap: px(12.0),
                border: UiRect::all(px(2.0)),
                border_radius: BorderRadius::all(px(12.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.07, 0.13, 0.94)),
            BorderColor::all(Color::srgba(0.97, 0.79, 0.19, 0.65)),
            BoxShadow::new(
                Color::srgba(0.0, 0.0, 0.0, 0.72),
                px(0.0),
                px(10.0),
                px(0.0),
                px(24.0),
            ),
        ))
        .id();
    commands.entity(root).add_child(frame);

    // Retro-Broadcast Top Title Banner
    let banner = commands
        .spawn((
            Node {
                width: percent(100.0),
                padding: UiRect::axes(px(14.0), px(8.0)),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                border_radius: BorderRadius::all(px(6.0)),
                border: UiRect::bottom(px(2.0)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.08, 0.12, 0.21)),
            BorderColor::all(Color::srgb(0.97, 0.79, 0.19)),
        ))
        .id();
    let banner_title = commands
        .spawn((
            Text::new("GRID-IRON  //  PGFL GAMEDAY"),
            TextFont {
                font_size: FontSize::Px(24.0),
                ..default()
            },
            TextColor(Color::srgb(0.99, 0.83, 0.22)),
        ))
        .id();
    let banner_right = commands
        .spawn(Node {
            align_items: AlignItems::Center,
            column_gap: px(12.0),
            ..default()
        })
        .id();
    let banner_sub = commands
        .spawn((
            Text::new("11v11 EXHIBITION"),
            TextFont {
                font_size: FontSize::Px(13.0),
                ..default()
            },
            TextColor(Color::srgb(0.78, 0.86, 0.96)),
        ))
        .id();
    let settings_btn = spawn_action_btn(
        &mut commands,
        "[F10] SETTINGS",
        SetupAction::OpenSettings,
        Color::srgb(0.16, 0.24, 0.38),
        Color::srgb(0.24, 0.36, 0.56),
        12.5,
        12.0,
        6.0,
    );
    commands
        .entity(banner_right)
        .add_children(&[banner_sub, settings_btn]);
    commands
        .entity(banner)
        .add_children(&[banner_title, banner_right]);
    commands.entity(frame).add_child(banner);

    // Two-column Away VS Home Matchup Showcase
    let away_card = spawn_team_card(&mut commands, TeamSide::Away);
    let home_card = spawn_team_card(&mut commands, TeamSide::Home);
    let vs_badge = commands
        .spawn((
            Node {
                width: px(54.0),
                height: px(54.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(px(2.0)),
                border_radius: BorderRadius::all(px(27.0)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.11, 0.16, 0.26)),
            BorderColor::all(Color::srgb(0.98, 0.82, 0.22)),
            children![(
                Text::new("VS"),
                TextFont {
                    font_size: FontSize::Px(20.0),
                    ..default()
                },
                TextColor(Color::srgb(0.99, 0.85, 0.26)),
            )],
        ))
        .id();

    let vs_row = commands
        .spawn(Node {
            width: percent(100.0),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(10.0),
            ..default()
        })
        .add_children(&[away_card, vs_badge, home_card])
        .id();
    commands.entity(frame).add_child(vs_row);

    // Control Mode Selector Pills (Play Away / Play Home / Coach Watch)
    let mode_row = commands
        .spawn(Node {
            width: percent(100.0),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::Center,
            column_gap: px(10.0),
            ..default()
        })
        .id();
    commands.entity(frame).add_child(mode_row);

    for m in [
        UserTeamMode::Away,
        UserTeamMode::Home,
        UserTeamMode::CoachWatch,
    ] {
        let pill = commands
            .spawn((
                SetupAction::SelectMode(m),
                ModePillNode(m),
                Node {
                    padding: UiRect::axes(px(18.0), px(8.0)),
                    border: UiRect::all(px(1.5)),
                    border_radius: BorderRadius::all(px(6.0)),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.10, 0.15, 0.25)),
                BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.20)),
                children![(
                    ModePillText(m),
                    Text::new("MODE"),
                    TextFont {
                        font_size: FontSize::Px(13.0),
                        ..default()
                    },
                    TextColor(Color::WHITE),
                    Pickable::IGNORE,
                )],
            ))
            .observe(
                move |_click: On<PointerClick>, mut draft: ResMut<SetupDraft>| {
                    draft.user_team_mode = m;
                },
            )
            .id();
        commands.entity(mode_row).add_child(pill);
    }

    // Compact Gameday Conditions Strip + Quick Toggle Buttons
    let settings_summary = commands
        .spawn((
            Node {
                width: percent(100.0),
                padding: UiRect::axes(px(12.0), px(8.0)),
                justify_content: JustifyContent::Center,
                border_radius: BorderRadius::all(px(6.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.07, 0.11, 0.18, 0.95)),
            children![(
                SettingsStripText,
                Text::new("Settings"),
                TextFont {
                    font_size: FontSize::Px(13.0),
                    ..default()
                },
                TextColor(Color::srgb(0.86, 0.92, 0.98)),
            )],
        ))
        .id();
    commands.entity(frame).add_child(settings_summary);

    let toggles_row = commands
        .spawn(Node {
            width: percent(100.0),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            column_gap: px(6.0),
            ..default()
        })
        .id();
    commands.entity(frame).add_child(toggles_row);

    let toggle_specs = [
        ("[S] STADIUM", SetupAction::CycleStadium),
        ("[1-3] QTR", SetupAction::CycleLength),
        ("[E] WEATHER", SetupAction::CycleWeather),
        ("[T] TIME", SetupAction::CycleTimeOfDay),
        ("[W] WIND", SetupAction::CycleWind),
        ("[R] FLAGS", SetupAction::CycleRulebook),
        ("[K] KICKOFF", SetupAction::ToggleKickoff),
        ("[L] SWITCH", SetupAction::ToggleAutoSwitch),
        ("[O] OT RULES", SetupAction::ToggleOvertime),
    ];
    for (lbl, act) in toggle_specs {
        let btn = spawn_action_btn(
            &mut commands,
            lbl,
            act,
            Color::srgb(0.12, 0.19, 0.31),
            Color::srgb(0.20, 0.31, 0.48),
            12.0,
            10.0,
            7.0,
        );
        commands.entity(toggles_row).add_child(btn);
    }

    // Bottom CTA Row: Exhibition Kick Off + PGFL Season Mode!
    let cta_row = commands
        .spawn(Node {
            width: percent(100.0),
            column_gap: px(12.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        })
        .id();
    let kickoff_btn = spawn_action_btn(
        &mut commands,
        "[ENTER / SPACE]  KICK OFF EXHIBITION!",
        SetupAction::StartMatch,
        Color::srgb(0.13, 0.54, 0.25),
        Color::srgb(0.19, 0.70, 0.34),
        17.0,
        24.0,
        11.0,
    );
    let season_btn = spawn_action_btn(
        &mut commands,
        "[F]  PGFL SEASON & PLAYOFFS",
        SetupAction::OpenSeasonHub,
        Color::srgb(0.76, 0.58, 0.10),
        Color::srgb(0.92, 0.72, 0.16),
        16.0,
        20.0,
        11.0,
    );
    commands.entity(cta_row).add_children(&[kickoff_btn, season_btn]);
    commands.entity(frame).add_child(cta_row);
}

fn handle_setup_keyboard(
    keys: Res<ButtonInput<KeyCode>>,
    gp: Res<GamepadFrameState>,
    settings_menu: Option<Res<SettingsMenuState>>,
    mut draft: ResMut<SetupDraft>,
    mut match_state: ResMut<MatchState>,
    mut weather: ResMut<WorldWeatherState>,
    mut start_writer: MessageWriter<StartMatchMessage>,
    mut next_phase: ResMut<NextState<PlayPhase>>,
) {
    if settings_menu
        .as_deref()
        .is_some_and(|m| m.blocks_underlying_input())
    {
        return;
    }
    let n = match_state.league.teams.len().max(2);
    if keys.just_pressed(KeyCode::KeyH) || gp.rb_just_pressed {
        draft.home_team_idx = cycle_idx_skip(draft.home_team_idx, 1, n, draft.away_team_idx);
        match_state.set_teams(draft.home_team_idx, draft.away_team_idx);
        draft.stadium_idx = stadium_index_by_id(&match_state.home_team().home_stadium_id);
        match_state.set_stadium_idx(draft.stadium_idx);
        apply_stadium_atmosphere(
            match_state.active_stadium().id,
            &mut draft,
            &mut weather,
        );
    }
    if keys.just_pressed(KeyCode::KeyS) {
        draft.stadium_idx = (draft.stadium_idx + 1) % PGFL_STADIUMS.len();
        match_state.set_stadium_idx(draft.stadium_idx);
        apply_stadium_atmosphere(
            match_state.active_stadium().id,
            &mut draft,
            &mut weather,
        );
    }
    if keys.just_pressed(KeyCode::KeyA) || gp.lb_just_pressed {
        draft.away_team_idx = cycle_idx_skip(draft.away_team_idx, 1, n, draft.home_team_idx);
        match_state.set_teams(draft.home_team_idx, draft.away_team_idx);
    }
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
    if keys.just_pressed(KeyCode::KeyM) || gp.west_just_pressed {
        draft.user_team_mode = draft.user_team_mode.next();
    }
    if keys.just_pressed(KeyCode::KeyL) {
        draft.auto_switch_to_receiver = !draft.auto_switch_to_receiver;
    }
    if keys.just_pressed(KeyCode::KeyO) {
        draft.overtime_mode = draft.overtime_mode.next();
    }
    if keys.just_pressed(KeyCode::KeyF) || gp.north_just_pressed {
        next_phase.set(PlayPhase::SeasonHub);
        return;
    }
    if keys.just_pressed(KeyCode::Enter)
        || keys.just_pressed(KeyCode::Space)
        || gp.south_just_pressed
        || gp.start_just_pressed
    {
        start_writer.write(StartMatchMessage);
    }
}

fn handle_start_match(
    mut reader: MessageReader<StartMatchMessage>,
    draft: Res<SetupDraft>,
    settings: Option<Res<GameSettings>>,
    mut match_state: ResMut<MatchState>,
    mut wind_state: ResMut<WindState>,
    mut weather: ResMut<WorldWeatherState>,
    mut control: ResMut<ControlState>,
    mut preferred: ResMut<PreferredControlSlot>,
    mut cpu_coord: ResMut<CpuCoordinatorState>,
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
        overtime_mode: draft.overtime_mode,
    };
    wind_state.set_from_preset(cfg.wind);
    weather.apply_match_config(&cfg);
    match_state.set_teams(draft.home_team_idx, draft.away_team_idx);
    match_state.set_stadium_idx(draft.stadium_idx);
    match_state.start_new_match(cfg);
    control.user_team = draft.user_team_mode.team_side();
    control.ai_takes_over_controlled = draft.user_team_mode == UserTeamMode::CoachWatch;
    control.auto_switch_to_receiver = draft.auto_switch_to_receiver;
    *preferred = PreferredControlSlot::default();
    *cpu_coord = CpuCoordinatorState::default();
    rig.mode = if draft.user_team_mode == UserTeamMode::CoachWatch {
        CameraMode::CoachCam
    } else {
        settings
            .as_deref()
            .map_or(CameraMode::ThirdPerson, |s| s.default_camera.to_camera_mode())
    };
    rig.initialized = false;
    next_phase.set(PlayPhase::PreSnap);
}

fn update_setup_ui_cards(
    draft: Res<SetupDraft>,
    match_state: Res<MatchState>,
    mut headers: Query<
        (&TeamCardHeader, &mut BackgroundColor, &mut BorderColor),
        (Without<TeamCardSwatch>, Without<ModePillNode>),
    >,
    mut titles: Query<
        (&TeamCardTitle, &mut Text),
        (
            Without<TeamCardTagline>,
            Without<TeamCardRatings>,
            Without<TeamCardStars>,
            Without<ModePillText>,
            Without<SettingsStripText>,
        ),
    >,
    mut taglines: Query<
        (&TeamCardTagline, &mut Text),
        (
            Without<TeamCardTitle>,
            Without<TeamCardRatings>,
            Without<TeamCardStars>,
            Without<ModePillText>,
            Without<SettingsStripText>,
        ),
    >,
    mut ratings: Query<
        (&TeamCardRatings, &mut Text),
        (
            Without<TeamCardTitle>,
            Without<TeamCardTagline>,
            Without<TeamCardStars>,
            Without<ModePillText>,
            Without<SettingsStripText>,
        ),
    >,
    mut stars_q: Query<
        (&TeamCardStars, &mut Text),
        (
            Without<TeamCardTitle>,
            Without<TeamCardTagline>,
            Without<TeamCardRatings>,
            Without<ModePillText>,
            Without<SettingsStripText>,
        ),
    >,
    mut swatches: Query<
        (&TeamCardSwatch, &mut BackgroundColor),
        (Without<TeamCardHeader>, Without<ModePillNode>),
    >,
    mut mode_pills: Query<
        (&ModePillNode, &mut BackgroundColor, &mut BorderColor),
        (Without<TeamCardHeader>, Without<TeamCardSwatch>),
    >,
    mut mode_texts: Query<
        (&ModePillText, &mut Text),
        (
            Without<TeamCardTitle>,
            Without<TeamCardTagline>,
            Without<TeamCardRatings>,
            Without<TeamCardStars>,
            Without<SettingsStripText>,
        ),
    >,
    mut settings_txt: Query<
        &mut Text,
        (
            With<SettingsStripText>,
            Without<TeamCardTitle>,
            Without<TeamCardTagline>,
            Without<TeamCardRatings>,
            Without<TeamCardStars>,
            Without<ModePillText>,
        ),
    >,
) {
    let home = match_state.league.team_by_index(draft.home_team_idx);
    let away = match_state.league.team_by_index(draft.away_team_idx);
    let team_for = |side: TeamSide| match side {
        TeamSide::Home => home,
        TeamSide::Away => away,
    };

    for (hdr, mut bg, mut border) in &mut headers {
        let tc = team_for(hdr.0).colors;
        bg.0 = Color::srgb(tc.primary.0, tc.primary.1, tc.primary.2);
        border.left = Color::srgb(tc.secondary.0, tc.secondary.1, tc.secondary.2);
    }

    for (t, mut txt) in &mut titles {
        let team = team_for(t.0);
        let s = format!("[{}]  {}", team.abbr, team.full_name().to_uppercase());
        if **txt != s {
            **txt = s;
        }
    }

    for (t, mut txt) in &mut taglines {
        let s = team_for(t.0).tagline.clone();
        if **txt != s {
            **txt = s;
        }
    }

    for (r, mut txt) in &mut ratings {
        let team = team_for(r.0);
        let s = format!(
            "OFF: {}  ({})\nDEF: {}  ({})\nST:  {}  ({})",
            TeamDefinition::stars_label(team.offense_rating),
            team.offense_rating,
            TeamDefinition::stars_label(team.defense_rating),
            team.defense_rating,
            TeamDefinition::stars_label(team.special_teams_rating),
            team.special_teams_rating,
        );
        if **txt != s {
            **txt = s;
        }
    }

    for (st, mut txt) in &mut stars_q {
        let team = team_for(st.0);
        let lines: Vec<String> = team
            .stars()
            .into_iter()
            .take(3)
            .map(|p| {
                format!(
                    "* #{:<2} {:<18} {:<3} {} OVR",
                    p.jersey,
                    p.name,
                    p.position.short_name(),
                    p.overall
                )
            })
            .collect();
        let s = lines.join("\n");
        if **txt != s {
            **txt = s;
        }
    }

    for (sw, mut bg) in &mut swatches {
        let tc = team_for(sw.side).colors;
        let rgb = match sw.kind {
            0 => tc.primary,
            1 => tc.secondary,
            2 => tc.helmet,
            _ => tc.pants,
        };
        bg.0 = Color::srgb(rgb.0, rgb.1, rgb.2);
    }

    for (pill, mut bg, mut border) in &mut mode_pills {
        let active = draft.user_team_mode == pill.0;
        bg.0 = if active {
            Color::srgb(0.16, 0.36, 0.62)
        } else {
            Color::srgb(0.08, 0.12, 0.20)
        };
        border.set_all(if active {
            Color::srgb(0.98, 0.82, 0.22)
        } else {
            Color::srgba(1.0, 1.0, 1.0, 0.16)
        });
    }

    for (pt, mut txt) in &mut mode_texts {
        let s = match pt.0 {
            UserTeamMode::Away => format!("PLAY AS {} (AWAY)", away.abbr),
            UserTeamMode::Home => format!("PLAY AS {} (HOME)", home.abbr),
            UserTeamMode::CoachWatch => "COACH AI WATCH [M]".to_string(),
        };
        if **txt != s {
            **txt = s;
        }
    }

    if let Ok(mut txt) = settings_txt.single_mut() {
        let stadium = &PGFL_STADIUMS[draft.stadium_idx % PGFL_STADIUMS.len()];
        let kick_abbr = match draft.opening_kicker {
            TeamSide::Home => &home.abbr,
            TeamSide::Away => &away.abbr,
        };
        let sw_lbl = if draft.auto_switch_to_receiver {
            "AUTO-SWITCH"
        } else {
            "PLAYER LOCK"
        };
        let wx_str = if stadium.is_dome {
            "INDOOR DOME (CALM)".to_string()
        } else {
            format!(
                "{} • {} • {}",
                draft.weather.label(),
                draft.time_of_day.label(),
                draft.wind.label()
            )
        };
        **txt = format!(
            "VENUE: {} ({})\n{}  |  {}  |  FLAGS: {}  |  KICKOFF: {}  |  {}  |  {}",
            stadium.name.to_uppercase(),
            stadium.subtitle,
            draft.length.label(),
            wx_str,
            draft.officiating_mode.label(),
            kick_abbr,
            sw_lbl,
            draft.overtime_mode.label(),
        );
    }
}
