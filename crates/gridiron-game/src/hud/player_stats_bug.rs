use bevy::prelude::*;
use gridiron_core::{PlayerBoxStats, Position, PositionGroup, SnapKind, TeamMatchStats};

use crate::field::MatchState;
use crate::player::{ControlState, FootballPlayer, PlayPhase};
use crate::replay::GamePauseState;

const CHASSIS_BG: Color = Color::srgba(0.05, 0.08, 0.14, 0.90);
const CHASSIS_BORDER: Color = Color::srgba(1.0, 1.0, 1.0, 0.16);
const TILE_BG: Color = Color::srgba(0.09, 0.13, 0.21, 0.92);
const PGFL_GOLD: Color = Color::srgb(0.97, 0.79, 0.19);
const PGFL_GOLD_TEXT: Color = Color::srgb(1.0, 0.86, 0.30);
const DANGER_TEXT: Color = Color::srgb(1.0, 0.42, 0.42);
const LABEL_COLOR: Color = Color::srgb(0.62, 0.71, 0.82);
const SUBLINE_COLOR: Color = Color::srgb(0.78, 0.85, 0.94);

const STAT_FLASH_DURATION: f32 = 1.45;
const MAX_STAT_TILES: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatAccent {
    Normal,
    Gold,
    Danger,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatTile {
    pub label: String,
    pub value: String,
    pub accent: StatAccent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerStatBugModel {
    pub header: String,
    pub badge: String,
    pub tiles: Vec<StatTile>,
    pub subline: Option<String>,
}

/// Builds the position-tailored live stat bug display model for the controlled player.
pub fn build_player_stat_bug_model(
    name: &str,
    jersey: u8,
    position: Position,
    team_abbr: &str,
    stats: Option<&PlayerBoxStats>,
    team_stats: &TeamMatchStats,
) -> PlayerStatBugModel {
    let header = format!("#{jersey} {}", name.to_uppercase());
    let badge = format!("{}  •  {}", position.short_name(), team_abbr);

    let pass_comp = stats.map_or(0, |s| s.pass_comp);
    let pass_att = stats.map_or(0, |s| s.pass_att);
    let pass_yards = stats.map_or(0, |s| s.pass_yards);
    let pass_tds = stats.map_or(0, |s| s.pass_tds);
    let pass_ints = stats.map_or(0, |s| s.pass_ints);
    let rush_att = stats.map_or(0, |s| s.rush_att);
    let rush_yards = stats.map_or(0, |s| s.rush_yards);
    let rush_tds = stats.map_or(0, |s| s.rush_tds);
    let long_rush = stats.map_or(0, |s| s.long_rush);
    let receptions = stats.map_or(0, |s| s.receptions);
    let rec_yards = stats.map_or(0, |s| s.rec_yards);
    let rec_tds = stats.map_or(0, |s| s.rec_tds);
    let long_rec = stats.map_or(0, |s| s.long_rec);
    let tackles = stats.map_or(0, |s| s.tackles);
    let solo_tackles = stats.map_or(0, |s| s.solo_tackles);
    let sacks = stats.map_or(0, |s| s.sacks);
    let def_ints = stats.map_or(0, |s| s.def_ints);
    let forced_fumbles = stats.map_or(0, |s| s.forced_fumbles);
    let fumble_recoveries = stats.map_or(0, |s| s.fumble_recoveries);
    let def_tds = stats.map_or(0, |s| s.def_tds);
    let fg_made = stats.map_or(0, |s| s.fg_made);
    let fg_att = stats.map_or(0, |s| s.fg_att);
    let pat_made = stats.map_or(0, |s| s.pat_made);
    let pat_att = stats.map_or(0, |s| s.pat_att);

    let mut tiles = Vec::with_capacity(MAX_STAT_TILES);
    let mut subline: Option<String> = None;

    match position.group() {
        PositionGroup::Quarterback => {
            let cmp_val = if pass_att > 0 {
                let pct = (pass_comp as f32 / pass_att as f32) * 100.0;
                format!("{pass_comp}/{pass_att} ({pct:.0}%)")
            } else {
                "0/0 (0%)".to_string()
            };
            tiles.push(StatTile {
                label: "CMP / ATT".to_string(),
                value: cmp_val,
                accent: StatAccent::Normal,
            });
            tiles.push(StatTile {
                label: "YARDS".to_string(),
                value: pass_yards.to_string(),
                accent: if pass_yards > 0 {
                    StatAccent::Gold
                } else {
                    StatAccent::Normal
                },
            });
            tiles.push(StatTile {
                label: "TDS".to_string(),
                value: pass_tds.to_string(),
                accent: if pass_tds > 0 {
                    StatAccent::Gold
                } else {
                    StatAccent::Normal
                },
            });
            if pass_ints > 0 {
                tiles.push(StatTile {
                    label: "INTS".to_string(),
                    value: pass_ints.to_string(),
                    accent: StatAccent::Danger,
                });
            }
            if rush_att > 0 {
                let ypc = rush_yards as f32 / rush_att as f32;
                let mut line = format!("RUSH: {rush_att} CAR  •  {rush_yards} YDS  •  {ypc:.1} YPC");
                if rush_tds > 0 {
                    line.push_str(&format!("  •  {rush_tds} TD"));
                }
                subline = Some(line);
            }
        }
        PositionGroup::RunningBack => {
            let ypc = if rush_att > 0 {
                rush_yards as f32 / rush_att as f32
            } else {
                0.0
            };
            tiles.push(StatTile {
                label: "CARRIES".to_string(),
                value: rush_att.to_string(),
                accent: StatAccent::Normal,
            });
            tiles.push(StatTile {
                label: "YARDS".to_string(),
                value: rush_yards.to_string(),
                accent: if rush_yards > 0 {
                    StatAccent::Gold
                } else {
                    StatAccent::Normal
                },
            });
            tiles.push(StatTile {
                label: "YDS / CAR".to_string(),
                value: format!("{ypc:.1}"),
                accent: StatAccent::Normal,
            });
            if rush_tds > 0 {
                tiles.push(StatTile {
                    label: "TDS".to_string(),
                    value: rush_tds.to_string(),
                    accent: StatAccent::Gold,
                });
            }
            let mut extras = Vec::new();
            if long_rush > 0 {
                extras.push(format!("LONG {long_rush}"));
            }
            if receptions > 0 {
                let mut rec_str = format!("REC: {receptions} ({rec_yards} YDS)");
                if rec_tds > 0 {
                    rec_str.push_str(&format!(" {rec_tds} TD"));
                }
                extras.push(rec_str);
            }
            if !extras.is_empty() {
                subline = Some(extras.join("  •  "));
            }
        }
        PositionGroup::Receiver | PositionGroup::TightEnd => {
            let avg = if receptions > 0 {
                rec_yards as f32 / receptions as f32
            } else {
                0.0
            };
            tiles.push(StatTile {
                label: "REC".to_string(),
                value: receptions.to_string(),
                accent: StatAccent::Normal,
            });
            tiles.push(StatTile {
                label: "YARDS".to_string(),
                value: rec_yards.to_string(),
                accent: if rec_yards > 0 {
                    StatAccent::Gold
                } else {
                    StatAccent::Normal
                },
            });
            tiles.push(StatTile {
                label: "YDS / REC".to_string(),
                value: format!("{avg:.1}"),
                accent: StatAccent::Normal,
            });
            tiles.push(StatTile {
                label: "TDS".to_string(),
                value: rec_tds.to_string(),
                accent: if rec_tds > 0 {
                    StatAccent::Gold
                } else {
                    StatAccent::Normal
                },
            });
            let mut extras = Vec::new();
            if long_rec > 0 {
                extras.push(format!("LONG {long_rec}"));
            }
            if rush_att > 0 {
                let mut r_str = format!("RUSH: {rush_att} CAR ({rush_yards} YDS)");
                if rush_tds > 0 {
                    r_str.push_str(&format!(" {rush_tds} TD"));
                }
                extras.push(r_str);
            }
            if !extras.is_empty() {
                subline = Some(extras.join("  •  "));
            }
        }
        PositionGroup::Linebacker | PositionGroup::DefensiveLine | PositionGroup::DefensiveBack => {
            tiles.push(StatTile {
                label: "TACKLES".to_string(),
                value: tackles.to_string(),
                accent: if tackles > 0 {
                    StatAccent::Gold
                } else {
                    StatAccent::Normal
                },
            });
            tiles.push(StatTile {
                label: "SOLO".to_string(),
                value: solo_tackles.to_string(),
                accent: StatAccent::Normal,
            });
            tiles.push(StatTile {
                label: "INTS".to_string(),
                value: def_ints.to_string(),
                accent: if def_ints > 0 {
                    StatAccent::Gold
                } else {
                    StatAccent::Normal
                },
            });
            tiles.push(StatTile {
                label: "SACKS".to_string(),
                value: sacks.to_string(),
                accent: if sacks > 0 {
                    StatAccent::Gold
                } else {
                    StatAccent::Normal
                },
            });
            let mut extras = Vec::new();
            if forced_fumbles > 0 {
                extras.push(format!("{forced_fumbles} FF"));
            }
            if fumble_recoveries > 0 {
                extras.push(format!("{fumble_recoveries} FR"));
            }
            if def_tds > 0 {
                extras.push(format!("{def_tds} DEF TD"));
            }
            if !extras.is_empty() {
                subline = Some(extras.join("  •  "));
            }
        }
        PositionGroup::SpecialTeams => {
            tiles.push(StatTile {
                label: "FG".to_string(),
                value: format!("{fg_made}/{fg_att}"),
                accent: if fg_made > 0 {
                    StatAccent::Gold
                } else {
                    StatAccent::Normal
                },
            });
            tiles.push(StatTile {
                label: "PAT".to_string(),
                value: format!("{pat_made}/{pat_att}"),
                accent: if pat_made > 0 {
                    StatAccent::Gold
                } else {
                    StatAccent::Normal
                },
            });
            if tackles > 0 {
                tiles.push(StatTile {
                    label: "TACKLES".to_string(),
                    value: tackles.to_string(),
                    accent: StatAccent::Normal,
                });
            }
        }
        PositionGroup::OffensiveLine => {
            tiles.push(StatTile {
                label: "TEAM YDS".to_string(),
                value: team_stats.total_yards.to_string(),
                accent: StatAccent::Normal,
            });
            tiles.push(StatTile {
                label: "PASS YDS".to_string(),
                value: team_stats.passing_yards.to_string(),
                accent: StatAccent::Normal,
            });
            tiles.push(StatTile {
                label: "RUSH YDS".to_string(),
                value: team_stats.rushing_yards.to_string(),
                accent: StatAccent::Normal,
            });
            tiles.push(StatTile {
                label: "1ST DNS".to_string(),
                value: team_stats.first_downs.to_string(),
                accent: StatAccent::Gold,
            });
            subline = Some("TEAM OFFENSE".to_string());
        }
    }

    PlayerStatBugModel {
        header,
        badge,
        tiles,
        subline,
    }
}

#[derive(Resource, Default)]
pub struct PlayerStatBugAnimState {
    last_player_key: Option<(String, u8)>,
    last_fingerprint: String,
    flash_timer: f32,
}

#[derive(Component)]
pub struct PlayerStatBugRoot;

#[derive(Component)]
pub struct PlayerStatBugStripe;

#[derive(Component)]
pub struct PlayerStatBugHeader;

#[derive(Component)]
pub struct PlayerStatBugBadge;

#[derive(Component, Clone, Copy)]
pub struct PlayerStatTileBox(pub usize);

#[derive(Component, Clone, Copy)]
pub struct PlayerStatTileValue(pub usize);

#[derive(Component, Clone, Copy)]
pub struct PlayerStatTileLabel(pub usize);

#[derive(Component)]
pub struct PlayerStatBugSublineBox;

#[derive(Component)]
pub struct PlayerStatBugSublineText;

fn no_wrap() -> TextLayout {
    TextLayout::default().with_no_wrap()
}

pub fn spawn_player_stats_bug(commands: &mut Commands) -> Entity {
    let root = commands
        .spawn((
            PlayerStatBugRoot,
            Node {
                position_type: PositionType::Absolute,
                top: px(12.0),
                right: px(14.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Stretch,
                border: UiRect::all(px(1.5)),
                border_radius: BorderRadius::all(px(6.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(CHASSIS_BG),
            BorderColor::all(CHASSIS_BORDER),
            BoxShadow::new(
                Color::srgba(0.0, 0.0, 0.0, 0.42),
                px(0.0),
                px(3.0),
                px(0.0),
                px(10.0),
            ),
            Visibility::Hidden,
        ))
        .id();

    let stripe = commands
        .spawn((
            PlayerStatBugStripe,
            Node {
                width: px(4.0),
                ..default()
            },
            BackgroundColor(PGFL_GOLD),
        ))
        .id();

    let body = commands
        .spawn(Node {
            padding: UiRect {
                left: px(10.0),
                right: px(10.0),
                top: px(7.0),
                bottom: px(7.0),
            },
            flex_direction: FlexDirection::Column,
            row_gap: px(6.0),
            ..default()
        })
        .id();

    let header_row = commands
        .spawn(Node {
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(10.0),
            ..default()
        })
        .id();

    let header_text = commands
        .spawn((
            PlayerStatBugHeader,
            Text::new("#12 PLAYER"),
            TextFont {
                font_size: FontSize::Px(12.5),
                ..default()
            },
            TextColor(Color::WHITE),
            no_wrap(),
        ))
        .id();

    let badge_pill = commands
        .spawn((
            Node {
                padding: UiRect::axes(px(6.0), px(2.0)),
                border_radius: BorderRadius::all(px(3.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.10)),
            children![(
                PlayerStatBugBadge,
                Text::new("QB"),
                TextFont {
                    font_size: FontSize::Px(10.0),
                    ..default()
                },
                TextColor(PGFL_GOLD_TEXT),
                no_wrap(),
            )],
        ))
        .id();
    commands
        .entity(header_row)
        .add_children(&[header_text, badge_pill]);

    let tiles_row = commands
        .spawn(Node {
            flex_direction: FlexDirection::Row,
            column_gap: px(5.0),
            ..default()
        })
        .id();

    for i in 0..MAX_STAT_TILES {
        let tile = commands
            .spawn((
                PlayerStatTileBox(i),
                Node {
                    min_width: px(54.0),
                    padding: UiRect::axes(px(8.0), px(4.0)),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: px(1.0),
                    border: UiRect::all(px(1.0)),
                    border_radius: BorderRadius::all(px(4.0)),
                    ..default()
                },
                BackgroundColor(TILE_BG),
                BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.08)),
                children![
                    (
                        PlayerStatTileValue(i),
                        Text::new("0"),
                        TextFont {
                            font_size: FontSize::Px(15.0),
                            ..default()
                        },
                        TextColor(Color::WHITE),
                        no_wrap(),
                    ),
                    (
                        PlayerStatTileLabel(i),
                        Text::new("STAT"),
                        TextFont {
                            font_size: FontSize::Px(9.0),
                            ..default()
                        },
                        TextColor(LABEL_COLOR),
                        no_wrap(),
                    ),
                ],
            ))
            .id();
        commands.entity(tiles_row).add_child(tile);
    }

    let subline_box = commands
        .spawn((
            PlayerStatBugSublineBox,
            Node {
                display: Display::None,
                padding: UiRect::top(px(2.0)),
                border: UiRect::top(px(1.0)),
                ..default()
            },
            BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.10)),
            children![(
                PlayerStatBugSublineText,
                Text::new(""),
                TextFont {
                    font_size: FontSize::Px(10.5),
                    ..default()
                },
                TextColor(SUBLINE_COLOR),
                no_wrap(),
            )],
        ))
        .id();

    commands
        .entity(body)
        .add_children(&[header_row, tiles_row, subline_box]);
    commands.entity(root).add_children(&[stripe, body]);
    root
}

pub fn update_player_stats_bug(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    pause_state: Option<Res<State<GamePauseState>>>,
    match_state: Res<MatchState>,
    control: Res<ControlState>,
    mut anim: ResMut<PlayerStatBugAnimState>,
    players: Query<&FootballPlayer>,
    mut root_q: Query<(&mut Visibility, &mut BorderColor), With<PlayerStatBugRoot>>,
    mut stripe_q: Query<&mut BackgroundColor, With<PlayerStatBugStripe>>,
    mut header_q: Query<
        &mut Text,
        (
            With<PlayerStatBugHeader>,
            Without<PlayerStatBugBadge>,
            Without<PlayerStatTileValue>,
            Without<PlayerStatTileLabel>,
            Without<PlayerStatBugSublineText>,
        ),
    >,
    mut badge_q: Query<
        &mut Text,
        (
            With<PlayerStatBugBadge>,
            Without<PlayerStatBugHeader>,
            Without<PlayerStatTileValue>,
            Without<PlayerStatTileLabel>,
            Without<PlayerStatBugSublineText>,
        ),
    >,
    mut tile_boxes: Query<(&PlayerStatTileBox, &mut Node), Without<PlayerStatBugSublineBox>>,
    mut tile_vals: Query<
        (&PlayerStatTileValue, &mut Text, &mut TextColor),
        (
            Without<PlayerStatBugHeader>,
            Without<PlayerStatBugBadge>,
            Without<PlayerStatTileLabel>,
            Without<PlayerStatBugSublineText>,
        ),
    >,
    mut tile_labels: Query<
        (&PlayerStatTileLabel, &mut Text),
        (
            Without<PlayerStatBugHeader>,
            Without<PlayerStatBugBadge>,
            Without<PlayerStatTileValue>,
            Without<PlayerStatBugSublineText>,
        ),
    >,
    mut subline_box_q: Query<
        &mut Node,
        (With<PlayerStatBugSublineBox>, Without<PlayerStatTileBox>),
    >,
    mut subline_text_q: Query<
        &mut Text,
        (
            With<PlayerStatBugSublineText>,
            Without<PlayerStatBugHeader>,
            Without<PlayerStatBugBadge>,
            Without<PlayerStatTileValue>,
            Without<PlayerStatTileLabel>,
        ),
    >,
) {
    let dt = time.delta_secs();
    if anim.flash_timer > 0.0 {
        anim.flash_timer = (anim.flash_timer - dt).max(0.0);
    }

    let in_replay = pause_state
        .as_deref()
        .is_some_and(|ps| *ps.get() == GamePauseState::InstantReplay);
    let hide = in_replay
        || control.ai_takes_over_controlled
        || matches!(
            *phase.get(),
            PlayPhase::MatchSetup | PlayPhase::SeasonHub | PlayPhase::PlayCall
        )
        || matches!(
            match_state.rules.snap_kind,
            SnapKind::Halftime | SnapKind::GameOver
        );

    let player_opt = if hide {
        None
    } else {
        control.controlled.and_then(|e| players.get(e).ok())
    };

    let Ok((mut root_vis, mut root_border)) = root_q.single_mut() else {
        return;
    };

    let Some(p) = player_opt else {
        if *root_vis != Visibility::Hidden {
            *root_vis = Visibility::Hidden;
        }
        return;
    };

    if *root_vis != Visibility::Inherited {
        *root_vis = Visibility::Inherited;
    }

    // Color the left vertical accent bar with the player's team primary color
    if let Ok(mut stripe_bg) = stripe_q.single_mut() {
        let tc = match_state.team(p.team).colors.primary;
        stripe_bg.0 = Color::srgb(tc.0, tc.1, tc.2);
    }

    let box_stats = match_state.stats.player(p.team, &p.name);
    let team_stats = match_state.stats.team(p.team);
    let model = build_player_stat_bug_model(
        &p.name,
        p.jersey,
        p.position,
        match_state.team_abbr(p.team),
        box_stats,
        team_stats,
    );

    // Trigger a subtle broadcast gold pulse whenever the same controlled player's stats update!
    let player_key = (p.name.clone(), p.jersey);
    let mut fingerprint = String::new();
    for t in &model.tiles {
        fingerprint.push_str(&t.value);
        fingerprint.push('|');
    }
    if let Some(ref s) = model.subline {
        fingerprint.push_str(s);
    }
    if anim.last_player_key.as_ref() == Some(&player_key) {
        if !anim.last_fingerprint.is_empty() && anim.last_fingerprint != fingerprint {
            anim.flash_timer = STAT_FLASH_DURATION;
        }
    } else {
        anim.last_player_key = Some(player_key);
        anim.flash_timer = 0.0;
    }
    anim.last_fingerprint = fingerprint;

    let flash_t = (anim.flash_timer / STAT_FLASH_DURATION).clamp(0.0, 1.0);
    if flash_t > 0.01 {
        let alpha = 0.25 + 0.75 * flash_t;
        root_border.set_all(Color::srgba(0.97, 0.79, 0.19, alpha));
    } else {
        root_border.set_all(CHASSIS_BORDER);
    }

    if let Ok(mut text) = header_q.single_mut()
        && **text != model.header
    {
        **text = model.header;
    }
    if let Ok(mut text) = badge_q.single_mut()
        && **text != model.badge
    {
        **text = model.badge;
    }

    for (tile_id, mut node) in &mut tile_boxes {
        let desired = if tile_id.0 < model.tiles.len() {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != desired {
            node.display = desired;
        }
    }

    for (val_id, mut text, mut color) in &mut tile_vals {
        if let Some(tile) = model.tiles.get(val_id.0) {
            if **text != tile.value {
                **text = tile.value.clone();
            }
            color.0 = match tile.accent {
                StatAccent::Normal => Color::WHITE,
                StatAccent::Gold => PGFL_GOLD_TEXT,
                StatAccent::Danger => DANGER_TEXT,
            };
        }
    }

    for (lbl_id, mut text) in &mut tile_labels {
        if let Some(tile) = model.tiles.get(lbl_id.0)
            && **text != tile.label
        {
            **text = tile.label.clone();
        }
    }

    if let Ok(mut sub_node) = subline_box_q.single_mut() {
        let desired = if model.subline.is_some() {
            Display::Flex
        } else {
            Display::None
        };
        if sub_node.display != desired {
            sub_node.display = desired;
        }
    }
    if let (Some(sub), Ok(mut sub_text)) = (model.subline, subline_text_q.single_mut())
        && **sub_text != sub
    {
        **sub_text = sub;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gridiron_core::TeamSide;

    #[test]
    fn qb_stat_bug_hides_ints_until_thrown_and_formats_pct() {
        let team_stats = TeamMatchStats::default();
        let mut s = PlayerBoxStats::new(TeamSide::Home, "Marcus Vance".into(), 12, Position::Qb);
        s.pass_comp = 12;
        s.pass_att = 16;
        s.pass_yards = 184;
        s.pass_tds = 2;

        let model = build_player_stat_bug_model("Marcus Vance", 12, Position::Qb, "SEA", Some(&s), &team_stats);
        assert_eq!(model.tiles.len(), 3, "INT tile must be hidden when pass_ints == 0");
        assert_eq!(model.tiles[0].value, "12/16 (75%)");
        assert_eq!(model.tiles[1].value, "184");
        assert_eq!(model.tiles[2].value, "2");
        assert!(model.subline.is_none());

        s.pass_ints = 1;
        s.rush_att = 3;
        s.rush_yards = 24;
        let model_int = build_player_stat_bug_model("Marcus Vance", 12, Position::Qb, "SEA", Some(&s), &team_stats);
        assert_eq!(model_int.tiles.len(), 4, "INT tile must appear once pass_ints > 0");
        assert_eq!(model_int.tiles[3].label, "INTS");
        assert_eq!(model_int.tiles[3].value, "1");
        assert_eq!(model_int.tiles[3].accent, StatAccent::Danger);
        assert_eq!(
            model_int.subline.as_deref(),
            Some("RUSH: 3 CAR  •  24 YDS  •  8.0 YPC")
        );
    }

    #[test]
    fn rb_wr_and_lb_stat_bugs_show_position_appropriate_lines() {
        let team_stats = TeamMatchStats::default();

        let mut rb = PlayerBoxStats::new(TeamSide::Home, "Derrick Cole".into(), 28, Position::Rb);
        rb.rush_att = 8;
        rb.rush_yards = 54;
        rb.long_rush = 18;
        let rb_m = build_player_stat_bug_model("Derrick Cole", 28, Position::Rb, "SEA", Some(&rb), &team_stats);
        assert_eq!(rb_m.tiles.len(), 3);
        assert_eq!(rb_m.tiles[0].label, "CARRIES");
        assert_eq!(rb_m.tiles[0].value, "8");
        assert_eq!(rb_m.tiles[1].label, "YARDS");
        assert_eq!(rb_m.tiles[1].value, "54");
        assert_eq!(rb_m.tiles[2].label, "YDS / CAR");
        assert_eq!(rb_m.tiles[2].value, "6.8");

        let mut wr = PlayerBoxStats::new(TeamSide::Home, "Jalen Mercer".into(), 11, Position::Wr);
        wr.receptions = 4;
        wr.rec_yards = 68;
        wr.rec_tds = 1;
        wr.long_rec = 31;
        let wr_m = build_player_stat_bug_model("Jalen Mercer", 11, Position::Wr, "SEA", Some(&wr), &team_stats);
        assert_eq!(wr_m.tiles.len(), 4);
        assert_eq!(wr_m.tiles[0].value, "4");
        assert_eq!(wr_m.tiles[1].value, "68");
        assert_eq!(wr_m.tiles[2].value, "17.0");
        assert_eq!(wr_m.tiles[3].value, "1");
        assert_eq!(wr_m.subline.as_deref(), Some("LONG 31"));

        let mut lb = PlayerBoxStats::new(TeamSide::Away, "Titus Boone".into(), 54, Position::Ilb);
        lb.tackles = 6;
        lb.solo_tackles = 4;
        lb.def_ints = 1;
        lb.sacks = 2;
        lb.forced_fumbles = 1;
        let lb_m = build_player_stat_bug_model("Titus Boone", 54, Position::Ilb, "BOS", Some(&lb), &team_stats);
        assert_eq!(lb_m.tiles.len(), 4);
        assert_eq!(lb_m.tiles[0].label, "TACKLES");
        assert_eq!(lb_m.tiles[0].value, "6");
        assert_eq!(lb_m.tiles[1].label, "SOLO");
        assert_eq!(lb_m.tiles[1].value, "4");
        assert_eq!(lb_m.tiles[2].label, "INTS");
        assert_eq!(lb_m.tiles[2].value, "1");
        assert_eq!(lb_m.tiles[3].label, "SACKS");
        assert_eq!(lb_m.tiles[3].value, "2");
        assert_eq!(lb_m.subline.as_deref(), Some("1 FF"));
    }
}
