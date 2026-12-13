use bevy::prelude::*;
use gridiron_core::{GameRulesState, SnapKind, TeamSide};

use crate::ball::BallState;
use crate::field::MatchState;
use crate::officiating::OfficiatingState;
use crate::player::PlayPhase;

// Broadcast palette constants matching the on-field PGFL uniforms and end zones.
const CHASSIS_TOP: Color = Color::srgba(0.08, 0.11, 0.17, 0.96);
const CHASSIS_BOTTOM: Color = Color::srgba(0.04, 0.06, 0.10, 0.97);
const CHASSIS_BORDER: Color = Color::srgba(1.0, 1.0, 1.0, 0.17);
const DIVIDER_COLOR: Color = Color::srgba(1.0, 1.0, 1.0, 0.14);

const PGFL_GOLD: Color = Color::srgb(0.97, 0.79, 0.19);
const PGFL_GOLD_TEXT: Color = Color::srgb(1.0, 0.85, 0.30);

const AWAY_STRIPE: Color = Color::srgb(0.76, 0.13, 0.18);
const AWAY_IDLE_TOP: Color = Color::srgb(0.22, 0.07, 0.10);
const AWAY_IDLE_BOT: Color = Color::srgb(0.11, 0.04, 0.06);

const HOME_STRIPE: Color = Color::srgb(0.13, 0.33, 0.68);
const HOME_IDLE_TOP: Color = Color::srgb(0.07, 0.14, 0.27);
const HOME_IDLE_BOT: Color = Color::srgb(0.04, 0.08, 0.16);

const SCORE_WELL_BG: Color = Color::srgb(0.03, 0.04, 0.07);
const SCORE_FLASH_DURATION: f32 = 1.65;

const TIMEOUT_ACTIVE: Color = Color::srgb(0.98, 0.80, 0.19);
const TIMEOUT_USED: Color = Color::srgba(1.0, 1.0, 1.0, 0.14);

const PLAY_CLK_NORMAL_BG: Color = Color::srgb(0.09, 0.13, 0.20);
const PLAY_CLK_NORMAL_BORDER: Color = Color::srgba(1.0, 1.0, 1.0, 0.14);
const PLAY_CLK_NORMAL_TEXT: Color = Color::srgb(0.86, 0.90, 0.96);

const PLAY_CLK_WARN_BG: Color = Color::srgb(0.30, 0.21, 0.03);
const PLAY_CLK_WARN_BORDER: Color = Color::srgb(0.96, 0.72, 0.16);
const PLAY_CLK_WARN_TEXT: Color = Color::srgb(1.0, 0.88, 0.38);

const PLAY_CLK_URGENT_BG: Color = Color::srgb(0.72, 0.09, 0.13);
const PLAY_CLK_URGENT_BORDER: Color = Color::srgb(1.0, 0.42, 0.46);

const FLAG_YELLOW: Color = Color::srgb(0.99, 0.82, 0.06);
const FLAG_YELLOW_BRIGHT: Color = Color::srgb(1.0, 0.90, 0.28);
const FLAG_DARK_TEXT: Color = Color::srgb(0.06, 0.06, 0.08);

#[derive(Resource, Default)]
pub struct ScoreBugAnimState {
    initialized: bool,
    last_home_score: u32,
    last_away_score: u32,
    home_flash_timer: f32,
    away_flash_timer: f32,
}

#[derive(Component, Clone, Copy)]
pub struct TeamStripeCap(pub TeamSide);

#[derive(Component, Clone, Copy)]
pub struct TeamPlateNode(pub TeamSide);

#[derive(Component, Clone, Copy)]
pub struct PossessionPip(pub TeamSide);

#[derive(Component, Clone, Copy)]
pub struct TeamNameText(pub TeamSide);

#[derive(Component, Clone, Copy)]
pub struct TeamScoreWell(pub TeamSide);

#[derive(Component, Clone, Copy)]
pub struct TeamScoreText(pub TeamSide);

#[derive(Component, Clone, Copy)]
pub struct TimeoutPip {
    pub team: TeamSide,
    pub index: u8,
}

#[derive(Component)]
pub struct ClockPanel;

#[derive(Component)]
pub struct QuarterText;

#[derive(Component)]
pub struct ClockLiveDot;

#[derive(Component)]
pub struct GameClockSlot;

#[derive(Component)]
pub struct GameClockText;

#[derive(Component)]
pub struct PlayClockBox;

#[derive(Component)]
pub struct PlayClockText;

#[derive(Component)]
pub struct SituationPanel;

#[derive(Component)]
pub struct DownDistanceText;

#[derive(Component)]
pub struct YardLinePill;

#[derive(Component)]
pub struct YardLineText;

#[derive(Component)]
pub struct FlagBugNode;

#[derive(Component)]
pub struct FlagBugText;

fn no_wrap() -> TextLayout {
    TextLayout::default().with_no_wrap()
}

fn broadcast_text_shadow() -> TextShadow {
    TextShadow {
        offset: Vec2::new(0.0, 1.5),
        color: Color::srgba(0.0, 0.0, 0.0, 0.72),
    }
}

fn vertical_gradient(top: Color, bottom: Color) -> BackgroundGradient {
    BackgroundGradient::from(LinearGradient::to_bottom(vec![
        ColorStop::auto(top),
        ColorStop::auto(bottom),
    ]))
}

fn lerp_srgb(a: Color, b: Color, t: f32) -> Color {
    let a = a.to_srgba();
    let b = b.to_srgba();
    let k = t.clamp(0.0, 1.0);
    Color::srgba(
        a.red + (b.red - a.red) * k,
        a.green + (b.green - a.green) * k,
        a.blue + (b.blue - a.blue) * k,
        a.alpha + (b.alpha - a.alpha) * k,
    )
}

fn spawn_divider(commands: &mut Commands) -> Entity {
    commands
        .spawn((
            Node {
                width: px(1.0),
                height: percent(100.0),
                ..default()
            },
            BackgroundColor(DIVIDER_COLOR),
        ))
        .id()
}

fn spawn_team_plate(commands: &mut Commands, team: TeamSide) -> Entity {
    let (stripe_color, idle_top, idle_bot, label) = match team {
        TeamSide::Away => (AWAY_STRIPE, AWAY_IDLE_TOP, AWAY_IDLE_BOT, "AWAY"),
        TeamSide::Home => (HOME_STRIPE, HOME_IDLE_TOP, HOME_IDLE_BOT, "HOME"),
    };

    commands
        .spawn((
            Node {
                height: percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Stretch,
                ..default()
            },
            children![
                // Team primary color cap
                (
                    TeamStripeCap(team),
                    Node {
                        width: px(5.0),
                        height: percent(100.0),
                        ..default()
                    },
                    BackgroundColor(stripe_color),
                ),
                // Team name + possession indicator + 3 timeout bars
                (
                    TeamPlateNode(team),
                    Node {
                        width: px(96.0),
                        height: percent(100.0),
                        padding: UiRect {
                            left: px(8.0),
                            right: px(8.0),
                            top: px(6.0),
                            bottom: px(5.0),
                        },
                        flex_direction: FlexDirection::Column,
                        justify_content: JustifyContent::SpaceBetween,
                        border: UiRect::bottom(px(2.0)),
                        ..default()
                    },
                    vertical_gradient(idle_top, idle_bot),
                    BorderColor::all(Color::NONE),
                    children![
                        // Top row: Possession football pip + team name
                        (
                            Node {
                                flex_direction: FlexDirection::Row,
                                align_items: AlignItems::Center,
                                column_gap: px(6.0),
                                ..default()
                            },
                            children![
                                (
                                    PossessionPip(team),
                                    Node {
                                        width: px(8.0),
                                        height: px(5.0),
                                        border_radius: BorderRadius::all(px(2.5)),
                                        ..default()
                                    },
                                    BackgroundColor(PGFL_GOLD),
                                    Visibility::Hidden,
                                ),
                                (
                                    TeamNameText(team),
                                    Text::new(label),
                                    TextFont {
                                        font_size: FontSize::Px(15.0),
                                        ..default()
                                    },
                                    TextColor(Color::srgb(0.95, 0.97, 1.0)),
                                    no_wrap(),
                                    broadcast_text_shadow(),
                                ),
                            ],
                        ),
                        // Bottom row: 3 horizontal timeout indicator bars
                        (
                            Node {
                                flex_direction: FlexDirection::Row,
                                align_items: AlignItems::Center,
                                column_gap: px(4.0),
                                padding: UiRect::left(px(14.0)),
                                ..default()
                            },
                            children![
                                (
                                    TimeoutPip { team, index: 0 },
                                    Node {
                                        width: px(18.0),
                                        height: px(3.5),
                                        border_radius: BorderRadius::all(px(1.5)),
                                        ..default()
                                    },
                                    BackgroundColor(TIMEOUT_ACTIVE),
                                ),
                                (
                                    TimeoutPip { team, index: 1 },
                                    Node {
                                        width: px(18.0),
                                        height: px(3.5),
                                        border_radius: BorderRadius::all(px(1.5)),
                                        ..default()
                                    },
                                    BackgroundColor(TIMEOUT_ACTIVE),
                                ),
                                (
                                    TimeoutPip { team, index: 2 },
                                    Node {
                                        width: px(18.0),
                                        height: px(3.5),
                                        border_radius: BorderRadius::all(px(1.5)),
                                        ..default()
                                    },
                                    BackgroundColor(TIMEOUT_ACTIVE),
                                ),
                            ],
                        ),
                    ],
                ),
                // Recessed Score Well
                (
                    TeamScoreWell(team),
                    Node {
                        width: px(48.0),
                        height: percent(100.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(SCORE_WELL_BG),
                    children![(
                        TeamScoreText(team),
                        Text::new("0"),
                        TextFont {
                            font_size: FontSize::Px(23.0),
                            ..default()
                        },
                        TextColor(Color::WHITE),
                        no_wrap(),
                        broadcast_text_shadow(),
                    )],
                ),
            ],
        ))
        .id()
}

/// Spawns the top-center broadcast score bug bar and returns its outer anchor entity.
pub fn spawn_scorebug(commands: &mut Commands) -> Entity {
    let away_plate = spawn_team_plate(commands, TeamSide::Away);
    let div_teams = spawn_divider(commands);
    let home_plate = spawn_team_plate(commands, TeamSide::Home);
    let div_clock = spawn_divider(commands);
    let div_sit = spawn_divider(commands);

    let pgfl_badge = commands
        .spawn((
            Node {
                width: px(48.0),
                height: percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                ..default()
            },
            vertical_gradient(
                Color::srgb(0.10, 0.14, 0.22),
                Color::srgb(0.05, 0.08, 0.13),
            ),
            children![
                (
                    Node {
                        width: px(3.0),
                        height: percent(100.0),
                        ..default()
                    },
                    BackgroundColor(PGFL_GOLD),
                ),
                (
                    Node {
                        flex_grow: 1.0,
                        height: percent(100.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    children![(
                        Text::new("PGFL"),
                        TextFont {
                            font_size: FontSize::Px(11.0),
                            ..default()
                        },
                        TextColor(PGFL_GOLD_TEXT),
                        broadcast_text_shadow(),
                    )],
                ),
            ],
        ))
        .id();

    let clock_module = commands
        .spawn((
            ClockPanel,
            Node {
                width: px(168.0),
                height: percent(100.0),
                padding: UiRect::axes(px(10.0), px(0.0)),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                column_gap: px(6.0),
                ..default()
            },
            vertical_gradient(
                Color::srgb(0.09, 0.13, 0.20),
                Color::srgb(0.05, 0.08, 0.13),
            ),
            children![
                // Quarter + Game Clock cluster
                (
                    Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: px(6.0),
                        ..default()
                    },
                    children![
                        (
                            QuarterText,
                            Text::new("Q1"),
                            TextFont {
                                font_size: FontSize::Px(13.0),
                                ..default()
                            },
                            TextColor(Color::srgb(0.68, 0.75, 0.85)),
                            no_wrap(),
                            broadcast_text_shadow(),
                        ),
                        (
                            ClockLiveDot,
                            Node {
                                width: px(5.0),
                                height: px(5.0),
                                border_radius: BorderRadius::all(px(2.5)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.22)),
                        ),
                        (
                            GameClockSlot,
                            Node {
                                width: px(58.0),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                ..default()
                            },
                            children![(
                                GameClockText,
                                Text::new("2:00"),
                                TextFont {
                                    font_size: FontSize::Px(17.0),
                                    ..default()
                                },
                                TextColor(Color::WHITE),
                                no_wrap(),
                                broadcast_text_shadow(),
                            )],
                        ),
                    ],
                ),
                // Play clock pill
                (
                    PlayClockBox,
                    Node {
                        width: px(36.0),
                        height: px(26.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::all(px(1.0)),
                        border_radius: BorderRadius::all(px(4.0)),
                        ..default()
                    },
                    BackgroundColor(PLAY_CLK_NORMAL_BG),
                    BorderColor::all(PLAY_CLK_NORMAL_BORDER),
                    children![(
                        PlayClockText,
                        Text::new(":25"),
                        TextFont {
                            font_size: FontSize::Px(13.0),
                            ..default()
                        },
                        TextColor(PLAY_CLK_NORMAL_TEXT),
                        no_wrap(),
                    )],
                ),
            ],
        ))
        .id();

    let situation_module = commands
        .spawn((
            SituationPanel,
            Node {
                width: px(214.0),
                height: percent(100.0),
                padding: UiRect::axes(px(11.0), px(0.0)),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                column_gap: px(8.0),
                border: UiRect::top(px(2.0)),
                ..default()
            },
            vertical_gradient(
                Color::srgb(0.09, 0.13, 0.21),
                Color::srgb(0.05, 0.08, 0.14),
            ),
            BorderColor::all(Color::NONE),
            children![
                (
                    DownDistanceText,
                    Text::new("KICKOFF"),
                    TextFont {
                        font_size: FontSize::Px(15.0),
                        ..default()
                    },
                    TextColor(Color::WHITE),
                    no_wrap(),
                    broadcast_text_shadow(),
                ),
                (
                    YardLinePill,
                    Node {
                        min_width: px(60.0),
                        padding: UiRect::axes(px(7.0), px(3.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::all(px(1.0)),
                        border_radius: BorderRadius::all(px(4.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.03, 0.05, 0.09, 0.90)),
                    BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.14)),
                    children![(
                        YardLineText,
                        Text::new("OWN 35"),
                        TextFont {
                            font_size: FontSize::Px(12.0),
                            ..default()
                        },
                        TextColor(Color::srgb(0.84, 0.89, 0.96)),
                        no_wrap(),
                    )],
                ),
            ],
        ))
        .id();

    // Main broadcast ribbon (clipped to rounded frame with elevation drop shadow)
    let ribbon = commands
        .spawn((
            Node {
                height: px(48.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Stretch,
                border: UiRect::all(px(1.0)),
                border_radius: BorderRadius::all(px(6.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            vertical_gradient(CHASSIS_TOP, CHASSIS_BOTTOM),
            BorderColor::all(CHASSIS_BORDER),
            BoxShadow::new(
                Color::srgba(0.0, 0.0, 0.0, 0.58),
                px(0.0),
                px(5.0),
                px(0.0),
                px(14.0),
            ),
        ))
        .add_children(&[
            pgfl_badge,
            away_plate,
            div_teams,
            home_plate,
            div_clock,
            clock_module,
            div_sit,
            situation_module,
        ])
        .id();

    // Docked FLAG wing positioned immediately to the right of the ribbon so showing/hiding
    // never shifts the centered score bug horizontally.
    let flag_wing = commands
        .spawn((
            FlagBugNode,
            Node {
                position_type: PositionType::Absolute,
                left: percent(100.0),
                top: px(0.0),
                height: px(48.0),
                min_width: px(78.0),
                margin: UiRect::left(px(8.0)),
                padding: UiRect::axes(px(13.0), px(0.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(px(1.5)),
                border_radius: BorderRadius::all(px(6.0)),
                ..default()
            },
            BackgroundColor(FLAG_YELLOW),
            BorderColor::all(Color::srgba(0.12, 0.10, 0.02, 0.55)),
            BoxShadow::new(
                Color::srgba(0.0, 0.0, 0.0, 0.50),
                px(0.0),
                px(4.0),
                px(0.0),
                px(12.0),
            ),
            Visibility::Hidden,
            children![(
                FlagBugText,
                Text::new("FLAG"),
                TextFont {
                    font_size: FontSize::Px(15.0),
                    ..default()
                },
                TextColor(FLAG_DARK_TEXT),
                no_wrap(),
            )],
        ))
        .id();

    // Unclipped center anchor holding the ribbon + right-docked FLAG wing
    let bug_wrapper = commands
        .spawn(Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            ..default()
        })
        .add_children(&[ribbon, flag_wing])
        .id();

    commands
        .spawn(Node {
            position_type: PositionType::Absolute,
            top: px(12.0),
            left: px(0.0),
            right: px(0.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        })
        .add_child(bug_wrapper)
        .id()
}

/// Formats game clock in authentic NFL broadcast style:
/// `M:SS` at or above 1:00 (e.g. `2:00`, `14:05`), and `:SS.t` under 1:00 (e.g. `:42.8`, `:00.0`).
pub fn format_broadcast_clock(quarter_secs: f32) -> String {
    let clamped = quarter_secs.max(0.0);
    if clamped < 60.0 {
        let tenths_total = (clamped * 10.0).ceil().min(599.0) as u32;
        let secs = tenths_total / 10;
        let tenths = tenths_total % 10;
        format!(":{secs:02}.{tenths}")
    } else {
        let total = clamped.ceil() as u32;
        let mins = total / 60;
        let secs = total % 60;
        format!("{mins}:{secs:02}")
    }
}

/// Compact broadcast quarter label (`Q1`..`Q4`, `OT`, `2OT`, `HALFTIME`, `FINAL`, or `FINAL/OT`).
pub fn format_quarter_badge(rules: &GameRulesState) -> &'static str {
    match rules.snap_kind {
        SnapKind::Halftime => "HALFTIME",
        SnapKind::GameOver => {
            if rules.clock.quarter >= 5 {
                "FINAL/OT"
            } else {
                "FINAL"
            }
        }
        _ => match rules.clock.quarter {
            1 => "Q1",
            2 => "Q2",
            3 => "Q3",
            4 => "Q4",
            5 => "OT",
            6 => "2OT",
            7 => "3OT",
            _ => "OT+",
        },
    }
}

/// Primary text in the situation module — avoids repeating `HALFTIME`/`FINAL` already shown in the clock cell.
pub fn format_situation_label(rules: &GameRulesState) -> String {
    match rules.snap_kind {
        SnapKind::Halftime => "END OF 1ST HALF".to_string(),
        SnapKind::GameOver => {
            if rules.home_score > rules.away_score {
                "HOME WINS".to_string()
            } else if rules.away_score > rules.home_score {
                "AWAY WINS".to_string()
            } else {
                "TIE GAME".to_string()
            }
        }
        _ => rules.down_and_distance_label(),
    }
}

/// Compact situation accent category for styling the down & distance panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SituationAccent {
    Standard,
    ThirdDown,
    FourthDown,
    RedZone,
    SpecialTeams,
    GameStop,
}

pub fn classify_situation(rules: &GameRulesState) -> SituationAccent {
    match rules.snap_kind {
        SnapKind::Halftime | SnapKind::GameOver => SituationAccent::GameStop,
        SnapKind::Kickoff { .. }
        | SnapKind::ExtraPointChoice
        | SnapKind::ExtraPointKick
        | SnapKind::TwoPointConversion
        | SnapKind::Punt
        | SnapKind::FieldGoal => SituationAccent::SpecialTeams,
        SnapKind::Scrimmage => {
            if rules.down >= 4 {
                SituationAccent::FourthDown
            } else if rules.down == 3 {
                SituationAccent::ThirdDown
            } else if rules.line_of_scrimmage_yd >= 80.0 {
                SituationAccent::RedZone
            } else {
                SituationAccent::Standard
            }
        }
    }
}

pub fn update_scorebug_teams(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    match_state: Res<MatchState>,
    mut anim: ResMut<ScoreBugAnimState>,
    mut stripe_caps: Query<
        (&TeamStripeCap, &mut BackgroundColor),
        (Without<TeamScoreWell>, Without<TimeoutPip>),
    >,
    mut team_plates: Query<(&TeamPlateNode, &mut BackgroundGradient, &mut BorderColor)>,
    mut possession_pips: Query<(&PossessionPip, &mut Visibility)>,
    mut team_names: Query<(&TeamNameText, &mut Text, &mut TextColor), Without<TeamScoreText>>,
    mut score_wells: Query<
        (&TeamScoreWell, &mut BackgroundColor),
        (Without<TimeoutPip>, Without<TeamStripeCap>),
    >,
    mut score_texts: Query<(&TeamScoreText, &mut Text, &mut TextColor), Without<TeamNameText>>,
    mut timeout_pips: Query<
        (&TimeoutPip, &mut BackgroundColor),
        (Without<TeamScoreWell>, Without<TeamStripeCap>),
    >,
) {
    if matches!(*phase.get(), PlayPhase::MatchSetup | PlayPhase::SeasonHub) {
        anim.initialized = false;
        anim.home_flash_timer = 0.0;
        anim.away_flash_timer = 0.0;
        return;
    }

    let rules = &match_state.rules;
    let dt = time.delta_secs();

    // Detect score increases to drive the gold score-pop flash
    if !anim.initialized {
        anim.initialized = true;
        anim.last_home_score = rules.home_score;
        anim.last_away_score = rules.away_score;
    } else {
        if rules.home_score > anim.last_home_score {
            anim.home_flash_timer = SCORE_FLASH_DURATION;
        }
        if rules.away_score > anim.last_away_score {
            anim.away_flash_timer = SCORE_FLASH_DURATION;
        }
        anim.last_home_score = rules.home_score;
        anim.last_away_score = rules.away_score;
    }
    anim.home_flash_timer = (anim.home_flash_timer - dt).max(0.0);
    anim.away_flash_timer = (anim.away_flash_timer - dt).max(0.0);

    let show_possession = !matches!(rules.snap_kind, SnapKind::Halftime | SnapKind::GameOver);

    // Sync team primary stripe caps from active PGFL franchise palettes
    for (cap, mut bg) in &mut stripe_caps {
        let p = match_state.team(cap.0).colors.primary;
        // Boost slightly so dark navies/emeralds read crisply on the dark broadcast bar
        bg.0 = Color::srgb(
            (p.0 * 1.25 + 0.04).clamp(0.0, 1.0),
            (p.1 * 1.25 + 0.04).clamp(0.0, 1.0),
            (p.2 * 1.25 + 0.04).clamp(0.0, 1.0),
        );
    }

    // Team plates (dynamic team-colored gradient + possession highlight + accent bottom border)
    for (plate, mut grad, mut border) in &mut team_plates {
        let has_ball = show_possession && rules.possession == plate.0;
        let tc = match_state.team(plate.0).colors;
        let prim = Color::srgb(tc.primary.0, tc.primary.1, tc.primary.2);
        let dark_base = Color::srgb(0.04, 0.06, 0.10);
        let (top, bot) = if has_ball {
            (
                lerp_srgb(dark_base, prim, 0.62),
                lerp_srgb(dark_base, prim, 0.36),
            )
        } else {
            (
                lerp_srgb(dark_base, prim, 0.32),
                lerp_srgb(dark_base, prim, 0.16),
            )
        };
        *grad = vertical_gradient(top, bot);
        border.bottom = if has_ball {
            Color::srgb(tc.secondary.0, tc.secondary.1, tc.secondary.2)
        } else {
            Color::NONE
        };
    }

    for (pip, mut vis) in &mut possession_pips {
        let has_ball = show_possession && rules.possession == pip.0;
        *vis = if has_ball {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
    }

    for (name, mut text, mut color) in &mut team_names {
        let abbr = match_state.team_abbr(name.0);
        if **text != abbr {
            **text = abbr.to_string();
        }
        let has_ball = show_possession && rules.possession == name.0;
        color.0 = if has_ball {
            Color::WHITE
        } else {
            Color::srgb(0.80, 0.85, 0.92)
        };
    }

    // Score wells & animated score flash
    for (well, mut bg) in &mut score_wells {
        let flash = match well.0 {
            TeamSide::Home => anim.home_flash_timer,
            TeamSide::Away => anim.away_flash_timer,
        };
        let t = (flash / SCORE_FLASH_DURATION).clamp(0.0, 1.0);
        let glow = (t * 1.4).clamp(0.0, 1.0);
        bg.0 = lerp_srgb(SCORE_WELL_BG, PGFL_GOLD, glow * glow);
    }

    for (score_tag, mut text, mut color) in &mut score_texts {
        let (val, flash) = match score_tag.0 {
            TeamSide::Home => (rules.home_score, anim.home_flash_timer),
            TeamSide::Away => (rules.away_score, anim.away_flash_timer),
        };
        let s = val.to_string();
        if **text != s {
            **text = s;
        }
        let t = (flash / SCORE_FLASH_DURATION).clamp(0.0, 1.0);
        color.0 = if t > 0.45 {
            Color::srgb(0.05, 0.07, 0.11)
        } else {
            Color::WHITE
        };
    }

    // Visual timeout pips
    for (pip, mut bg) in &mut timeout_pips {
        let remaining = rules.timeouts_for(pip.team);
        bg.0 = if pip.index < remaining {
            TIMEOUT_ACTIVE
        } else {
            TIMEOUT_USED
        };
    }
}

pub fn update_scorebug_clock(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    match_state: Res<MatchState>,
    ball_state: Res<BallState>,
    officiating: Res<OfficiatingState>,
    mut clock_panel_q: Query<
        &mut Node,
        (
            With<ClockPanel>,
            Without<ClockLiveDot>,
            Without<GameClockSlot>,
            Without<PlayClockBox>,
        ),
    >,
    mut quarter_q: Query<
        (&mut Text, &mut TextColor),
        (
            With<QuarterText>,
            Without<GameClockText>,
            Without<PlayClockText>,
        ),
    >,
    mut clock_dot_q: Query<
        (&mut Node, &mut BackgroundColor),
        (
            With<ClockLiveDot>,
            Without<ClockPanel>,
            Without<GameClockSlot>,
            Without<PlayClockBox>,
        ),
    >,
    mut game_clock_slot_q: Query<
        &mut Node,
        (
            With<GameClockSlot>,
            Without<ClockPanel>,
            Without<ClockLiveDot>,
            Without<PlayClockBox>,
        ),
    >,
    mut game_clock_q: Query<
        (&mut Text, &mut TextColor),
        (
            With<GameClockText>,
            Without<QuarterText>,
            Without<PlayClockText>,
        ),
    >,
    mut play_clock_box_q: Query<
        (&mut Node, &mut BackgroundColor, &mut BorderColor, &mut Visibility),
        (
            With<PlayClockBox>,
            Without<ClockPanel>,
            Without<ClockLiveDot>,
            Without<GameClockSlot>,
        ),
    >,
    mut play_clock_text_q: Query<
        (&mut Text, &mut TextColor),
        (
            With<PlayClockText>,
            Without<QuarterText>,
            Without<GameClockText>,
        ),
    >,
) {
    let cur_phase = *phase.get();
    if matches!(cur_phase, PlayPhase::MatchSetup | PlayPhase::SeasonHub) {
        return;
    }

    let rules = &match_state.rules;
    let elapsed = time.elapsed_secs();

    let is_halftime_or_final = matches!(rules.snap_kind, SnapKind::Halftime | SnapKind::GameOver);
    let kickoff_airborne = matches!(rules.snap_kind, SnapKind::Kickoff { .. })
        && matches!(*ball_state, BallState::KickInFlight { .. } | BallState::OnTeePreSnap);
    let clock_actively_running = !is_halftime_or_final
        && !rules.snap_kind.is_untimed()
        && officiating.pending_decision.is_none()
        && ((cur_phase == PlayPhase::LivePlay && !kickoff_airborne) || rules.clock.clock_running);

    if let Ok(mut panel) = clock_panel_q.single_mut() {
        panel.justify_content = if is_halftime_or_final {
            JustifyContent::Center
        } else {
            JustifyContent::SpaceBetween
        };
    }

    if let Ok((mut q_text, mut q_color)) = quarter_q.single_mut() {
        let badge = format_quarter_badge(rules);
        if **q_text != badge {
            **q_text = badge.to_string();
        }
        q_color.0 = if is_halftime_or_final
            || rules.clock.quarter >= 4
            || rules
                .clock
                .is_late_half_stop_window(rules.config.length.quarter_secs())
        {
            PGFL_GOLD_TEXT
        } else {
            Color::srgb(0.68, 0.76, 0.87)
        };
    }

    if let Ok((mut dot_node, mut dot_bg)) = clock_dot_q.single_mut() {
        dot_node.display = if is_halftime_or_final {
            Display::None
        } else {
            Display::Flex
        };
        dot_bg.0 = if clock_actively_running {
            let pulse = 0.72 + 0.28 * (elapsed * 4.5).sin();
            Color::srgba(0.28, 0.92, 0.48, pulse)
        } else {
            Color::srgba(1.0, 1.0, 1.0, 0.20)
        };
    }

    if let Ok(mut slot) = game_clock_slot_q.single_mut() {
        slot.display = if is_halftime_or_final {
            Display::None
        } else {
            Display::Flex
        };
    }

    if let Ok((mut clk_text, mut clk_color)) = game_clock_q.single_mut() {
        let formatted = format_broadcast_clock(rules.clock.quarter_secs);
        if **clk_text != formatted {
            **clk_text = formatted;
        }
        clk_color.0 = if clock_actively_running {
            Color::WHITE
        } else {
            Color::srgb(0.76, 0.82, 0.90)
        };
    }

    // Play clock pill (visible pre-snap on timed scrimmage/kick plays; fixed slot prevents layout jitter during play)
    let show_play_clock = cur_phase == PlayPhase::PreSnap
        && !rules.snap_kind.is_untimed()
        && !matches!(rules.snap_kind, SnapKind::Kickoff { .. });
    let play_secs = rules.clock.play_clock_secs.ceil().max(0.0) as u32;

    if let Ok((mut node, mut bg, mut border, mut vis)) = play_clock_box_q.single_mut() {
        node.display = if is_halftime_or_final {
            Display::None
        } else {
            Display::Flex
        };
        if show_play_clock {
            *vis = Visibility::Inherited;
            if play_secs <= 5 {
                let pulse = 0.5 + 0.5 * (elapsed * 10.0).sin();
                bg.0 = lerp_srgb(
                    PLAY_CLK_URGENT_BG,
                    Color::srgb(0.92, 0.14, 0.18),
                    pulse * 0.65,
                );
                border.set_all(PLAY_CLK_URGENT_BORDER);
            } else if play_secs <= 10 {
                bg.0 = PLAY_CLK_WARN_BG;
                border.set_all(PLAY_CLK_WARN_BORDER);
            } else {
                bg.0 = PLAY_CLK_NORMAL_BG;
                border.set_all(PLAY_CLK_NORMAL_BORDER);
            }
        } else {
            *vis = Visibility::Hidden;
        }
    }

    if let Ok((mut text, mut color)) = play_clock_text_q.single_mut() {
        let s = format!(":{play_secs:02}");
        if **text != s {
            **text = s;
        }
        color.0 = if play_secs <= 5 {
            Color::WHITE
        } else if play_secs <= 10 {
            PLAY_CLK_WARN_TEXT
        } else {
            PLAY_CLK_NORMAL_TEXT
        };
    }
}

pub fn update_scorebug_situation(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    match_state: Res<MatchState>,
    officiating: Res<OfficiatingState>,
    mut situation_panel_q: Query<
        (&mut Node, &mut BackgroundGradient, &mut BorderColor),
        (With<SituationPanel>, Without<YardLinePill>),
    >,
    mut down_dist_q: Query<
        (&mut Text, &mut TextColor),
        (
            With<DownDistanceText>,
            Without<YardLineText>,
            Without<FlagBugText>,
        ),
    >,
    mut yard_pill_q: Query<
        (&mut Node, &mut BorderColor),
        (With<YardLinePill>, Without<SituationPanel>),
    >,
    mut yard_text_q: Query<
        (&mut Text, &mut TextColor),
        (
            With<YardLineText>,
            Without<DownDistanceText>,
            Without<FlagBugText>,
        ),
    >,
    mut flag_node_q: Query<(&mut BackgroundColor, &mut Visibility), With<FlagBugNode>>,
    mut flag_text_q: Query<
        &mut Text,
        (
            With<FlagBugText>,
            Without<DownDistanceText>,
            Without<YardLineText>,
        ),
    >,
) {
    if matches!(*phase.get(), PlayPhase::MatchSetup | PlayPhase::SeasonHub) {
        return;
    }

    let rules = &match_state.rules;
    let elapsed = time.elapsed_secs();

    let accent = classify_situation(rules);
    let in_red_zone =
        rules.snap_kind == SnapKind::Scrimmage && rules.line_of_scrimmage_yd >= 80.0;
    let show_yard_pill = !matches!(
        rules.snap_kind,
        SnapKind::Halftime | SnapKind::GameOver | SnapKind::ExtraPointChoice
    );

    if let Ok((mut panel_node, mut grad, mut border)) = situation_panel_q.single_mut() {
        panel_node.justify_content = if show_yard_pill {
            JustifyContent::SpaceBetween
        } else {
            JustifyContent::Center
        };
        let (top, bot, top_accent) = match accent {
            SituationAccent::Standard => (
                Color::srgb(0.09, 0.13, 0.21),
                Color::srgb(0.05, 0.08, 0.14),
                Color::NONE,
            ),
            SituationAccent::ThirdDown => (
                Color::srgb(0.18, 0.15, 0.08),
                Color::srgb(0.10, 0.08, 0.04),
                PGFL_GOLD,
            ),
            SituationAccent::FourthDown => (
                Color::srgb(0.34, 0.08, 0.10),
                Color::srgb(0.18, 0.04, 0.06),
                Color::srgb(0.96, 0.30, 0.26),
            ),
            SituationAccent::RedZone => (
                Color::srgb(0.22, 0.09, 0.08),
                Color::srgb(0.11, 0.05, 0.05),
                Color::srgb(0.94, 0.36, 0.18),
            ),
            SituationAccent::SpecialTeams => (
                Color::srgb(0.09, 0.17, 0.28),
                Color::srgb(0.05, 0.10, 0.18),
                Color::srgb(0.32, 0.72, 0.98),
            ),
            SituationAccent::GameStop => (
                Color::srgb(0.12, 0.11, 0.07),
                Color::srgb(0.06, 0.06, 0.04),
                PGFL_GOLD,
            ),
        };
        *grad = vertical_gradient(top, bot);
        border.top = top_accent;
    }

    if let Ok((mut dd_text, mut dd_color)) = down_dist_q.single_mut() {
        let label = match_state.format_headline(format_situation_label(rules));
        if **dd_text != label {
            **dd_text = label;
        }
        dd_color.0 = match accent {
            SituationAccent::ThirdDown | SituationAccent::GameStop => PGFL_GOLD_TEXT,
            SituationAccent::SpecialTeams => Color::srgb(0.84, 0.94, 1.0),
            _ => Color::WHITE,
        };
    }

    if let Ok((mut pill_node, mut border)) = yard_pill_q.single_mut() {
        pill_node.display = if show_yard_pill {
            Display::Flex
        } else {
            Display::None
        };
        border.set_all(if in_red_zone {
            Color::srgba(0.96, 0.42, 0.22, 0.75)
        } else {
            Color::srgba(1.0, 1.0, 1.0, 0.14)
        });
    }

    if let Ok((mut yd_text, mut yd_color)) = yard_text_q.single_mut() {
        let spot = rules.yard_line_label();
        if **yd_text != spot {
            **yd_text = spot;
        }
        yd_color.0 = if in_red_zone {
            PGFL_GOLD_TEXT
        } else {
            Color::srgb(0.84, 0.89, 0.96)
        };
    }

    // Broadcast FLAG wing
    let flag_count = officiating.ledger.flags.len();
    let show_flag = officiating.ledger.has_live_flags() || officiating.pending_decision.is_some();

    if let Ok((mut bg, mut vis)) = flag_node_q.single_mut() {
        if show_flag {
            *vis = Visibility::Inherited;
            let pulse = 0.5 + 0.5 * (elapsed * 7.0).sin();
            bg.0 = lerp_srgb(FLAG_YELLOW, FLAG_YELLOW_BRIGHT, pulse * 0.45);
        } else {
            *vis = Visibility::Hidden;
        }
    }

    if let Ok(mut text) = flag_text_q.single_mut() {
        let label = if let Some(ref pending) = officiating.pending_decision {
            let secs = pending.timeout_secs.ceil().max(0.0) as u32;
            format!("FLAG {secs}s")
        } else if flag_count > 1 {
            format!("{flag_count} FLAGS")
        } else {
            "FLAG".to_string()
        };
        if **text != label {
            **text = label;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broadcast_clock_formats_minutes_and_final_minute_tenths() {
        assert_eq!(format_broadcast_clock(120.0), "2:00");
        assert_eq!(format_broadcast_clock(900.0), "15:00");
        assert_eq!(format_broadcast_clock(60.0), "1:00");
        assert_eq!(format_broadcast_clock(59.4), ":59.4");
        assert_eq!(format_broadcast_clock(8.01), ":08.1");
        assert_eq!(format_broadcast_clock(0.0), ":00.0");
        assert_eq!(format_broadcast_clock(-1.5), ":00.0");
    }

    #[test]
    fn quarter_badge_and_situation_classification() {
        let mut rules = GameRulesState::scrimmage_at(TeamSide::Home, 25.0);
        assert_eq!(format_quarter_badge(&rules), "Q1");
        assert_eq!(classify_situation(&rules), SituationAccent::Standard);

        rules.down = 3;
        assert_eq!(classify_situation(&rules), SituationAccent::ThirdDown);

        rules.down = 4;
        assert_eq!(classify_situation(&rules), SituationAccent::FourthDown);

        rules.down = 1;
        rules.line_of_scrimmage_yd = 85.0;
        assert_eq!(classify_situation(&rules), SituationAccent::RedZone);

        rules.snap_kind = SnapKind::Halftime;
        assert_eq!(format_quarter_badge(&rules), "HALFTIME");
        assert_eq!(format_situation_label(&rules), "END OF 1ST HALF");
        assert_eq!(classify_situation(&rules), SituationAccent::GameStop);

        rules.snap_kind = SnapKind::GameOver;
        rules.home_score = 21;
        rules.away_score = 17;
        assert_eq!(format_quarter_badge(&rules), "FINAL");
        assert_eq!(format_situation_label(&rules), "HOME WINS");
        assert_eq!(classify_situation(&rules), SituationAccent::GameStop);

        rules.away_score = 24;
        assert_eq!(format_situation_label(&rules), "AWAY WINS");

        rules.home_score = 24;
        assert_eq!(format_situation_label(&rules), "TIE GAME");

        // Overtime badge formatting
        rules.snap_kind = SnapKind::Scrimmage;
        rules.clock.quarter = 5;
        assert_eq!(format_quarter_badge(&rules), "OT");
        rules.clock.quarter = 6;
        assert_eq!(format_quarter_badge(&rules), "2OT");
        rules.snap_kind = SnapKind::GameOver;
        assert_eq!(format_quarter_badge(&rules), "FINAL/OT");
    }

    #[test]
    fn scorebug_systems_sync_scores_timeouts_possession_clock_and_flags() {
        use bevy::state::app::StatesPlugin;
        use gridiron_core::{PenaltyFlag, PenaltyKind, PlayOutcome};
        use crate::officiating::PendingPenaltyDecision;

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .init_state::<PlayPhase>()
            .init_resource::<MatchState>()
            .init_resource::<BallState>()
            .init_resource::<OfficiatingState>()
            .init_resource::<ScoreBugAnimState>()
            .add_systems(Startup, |mut commands: Commands| {
                spawn_scorebug(&mut commands);
            })
            .add_systems(
                Update,
                (
                    update_scorebug_teams,
                    update_scorebug_clock,
                    update_scorebug_situation,
                ),
            );

        // Configure a live 3rd & 4 scrimmage in the Red Zone for Away
        {
            let mut ms = app.world_mut().resource_mut::<MatchState>();
            ms.rules = GameRulesState::scrimmage_at(TeamSide::Away, 86.0);
            ms.rules.down = 3;
            ms.rules.first_down_line_yd = 90.0;
            ms.rules.home_score = 14;
            ms.rules.away_score = 10;
            ms.rules.clock.quarter = 4;
            ms.rules.clock.quarter_secs = 42.3;
            ms.rules.clock.play_clock_secs = 4.2;
            ms.rules.clock.away_timeouts = 2;
        }
        app.world_mut()
            .resource_mut::<NextState<PlayPhase>>()
            .set(PlayPhase::PreSnap);
        app.update();
        app.update();

        // Check scores, possession pip, timeout pips, clock, play clock, down/distance, and yard line
        let mut score_q = app.world_mut().query::<(&TeamScoreText, &Text)>();
        let scores: Vec<(TeamSide, String)> = score_q
            .iter(app.world())
            .map(|(t, txt)| (t.0, txt.0.clone()))
            .collect();
        assert!(scores.contains(&(TeamSide::Home, "14".to_string())));
        assert!(scores.contains(&(TeamSide::Away, "10".to_string())));

        let mut pip_q = app.world_mut().query::<(&PossessionPip, &Visibility)>();
        for (pip, vis) in pip_q.iter(app.world()) {
            if pip.0 == TeamSide::Away {
                assert_eq!(*vis, Visibility::Inherited);
            } else {
                assert_eq!(*vis, Visibility::Hidden);
            }
        }

        let mut to_q = app.world_mut().query::<(&TimeoutPip, &BackgroundColor)>();
        let mut away_used = 0;
        let mut away_active = 0;
        for (pip, bg) in to_q.iter(app.world()) {
            if pip.team == TeamSide::Away {
                if bg.0 == TIMEOUT_ACTIVE {
                    away_active += 1;
                } else {
                    away_used += 1;
                }
            }
        }
        assert_eq!(away_active, 2);
        assert_eq!(away_used, 1);

        let mut clk_q = app.world_mut().query_filtered::<&Text, With<GameClockText>>();
        assert_eq!(clk_q.single(app.world()).unwrap().0, ":42.3");

        let mut pclk_q = app
            .world_mut()
            .query_filtered::<&Visibility, With<PlayClockBox>>();
        assert_eq!(*pclk_q.single(app.world()).unwrap(), Visibility::Inherited);

        let mut dd_q = app
            .world_mut()
            .query_filtered::<&Text, With<DownDistanceText>>();
        assert_eq!(dd_q.single(app.world()).unwrap().0, "3RD & 4");

        let mut yd_q = app.world_mut().query_filtered::<&Text, With<YardLineText>>();
        assert_eq!(yd_q.single(app.world()).unwrap().0, "OPP 14");

        // Trigger a score increase and verify score-flash timer activates
        app.world_mut()
            .resource_mut::<MatchState>()
            .rules
            .away_score = 16;
        app.update();
        assert!(
            app.world().resource::<ScoreBugAnimState>().away_flash_timer > 0.0,
            "Away score increase should trigger the score-pop flash"
        );

        // Trigger a pending penalty decision and verify FLAG wing shows countdown
        app.world_mut()
            .resource_mut::<OfficiatingState>()
            .pending_decision = Some(PendingPenaltyDecision {
            raw_outcome: PlayOutcome::IncompletePass,
            primary_flag: PenaltyFlag {
                kind: PenaltyKind::DefensivePassInterference,
                against: TeamSide::Home,
                spot_offense_yard: 92.0,
                world_pos: [0.0, 0.0, 0.0],
                is_dead_ball: false,
            },
            offended_team: TeamSide::Away,
            recommended_accept: true,
            timeout_secs: 4.8,
        });
        app.update();

        let mut flag_vis_q = app
            .world_mut()
            .query_filtered::<&Visibility, With<FlagBugNode>>();
        assert_eq!(
            *flag_vis_q.single(app.world()).unwrap(),
            Visibility::Inherited
        );
        let mut flag_txt_q = app.world_mut().query_filtered::<&Text, With<FlagBugText>>();
        assert_eq!(flag_txt_q.single(app.world()).unwrap().0, "FLAG 5s");
    }
}
