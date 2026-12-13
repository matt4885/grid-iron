use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use gridiron_core::{drive_direction, PlayAssignment, PlayCategory, PlayDefinition, SnapKind};

use crate::camera::{CameraMode, CameraRig};
use crate::field::{DefensiveStCall, MatchState};
use crate::gamepad::GamepadFrameState;
use crate::play::{
    choose_cpu_defense_call, choose_cpu_offense_call, CpuCoordinatorState, HuddleBreakState,
};
use crate::player::{angle_diff, horizontal_dir_to_yaw, ControlState, PlayPhase};
use crate::replay::GamePauseState;

/// Caches procedural X's & O's playbook diagram textures keyed by play ID.
#[derive(Resource, Default)]
pub struct PlaybookDiagramCache {
    pub images: HashMap<String, Handle<Image>>,
}

#[derive(Component, Clone, Copy)]
enum PlayCallChoice {
    OffensePlay(usize),
    DefensePlay(usize),
    Punt,
    FieldGoal,
    PuntReturn,
    FgBlock,
    CoachPick,
    CycleCamera,
}

#[derive(Message, Clone, Copy)]
struct SelectPlayCallMessage(PlayCallChoice);

#[derive(Message, Clone)]
struct HoveredPlayLabelMessage(String);

#[derive(Component)]
pub struct PlayCallUiRoot {
    pub layout_is_first_person: bool,
}

#[derive(Component)]
struct WristPreviewLabel;

/// Tracks keyboard / gamepad grid focus & page in the expanded playbook UI.
#[derive(Resource, Default, Debug, Clone)]
pub struct PlayCallFocus {
    pub focused_idx: usize,
    pub page: usize,
    pub dirty: bool,
}

pub struct PlaybookUiPlugin;

impl Plugin for PlaybookUiPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PlaybookDiagramCache>()
            .init_resource::<PlayCallFocus>()
            .add_message::<SelectPlayCallMessage>()
            .add_message::<HoveredPlayLabelMessage>()
            .add_systems(OnEnter(PlayPhase::PlayCall), spawn_playcall_ui)
            .add_systems(
                Update,
                (
                    sync_playcall_ui_visibility_for_replay.run_if(in_state(PlayPhase::PlayCall)),
                    (
                        handle_playcall_look_around,
                        handle_playcall_keyboard,
                        handle_playcall_selection,
                        sync_playcall_ui_on_camera_change,
                        update_wrist_preview_label,
                    )
                        .chain()
                        .run_if(in_state(PlayPhase::PlayCall))
                        .run_if(in_state(GamePauseState::Running)),
                ),
            );
    }
}

fn sync_playcall_ui_visibility_for_replay(
    pause_state: Res<State<GamePauseState>>,
    mut roots: Query<&mut Visibility, With<PlayCallUiRoot>>,
) {
    let desired = if *pause_state.get() == GamePauseState::InstantReplay {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };
    for mut vis in &mut roots {
        if *vis != desired {
            *vis = desired;
        }
    }
}

/// Software rasterizer helpers for crisp X's & O's play art textures!
struct Canvas {
    w: usize,
    h: usize,
    pixels: Vec<u8>,
}

impl Canvas {
    fn new(w: usize, h: usize, bg: [u8; 4]) -> Self {
        let mut pixels = vec![0u8; w * h * 4];
        for chunk in pixels.chunks_exact_mut(4) {
            chunk.copy_from_slice(&bg);
        }
        Self { w, h, pixels }
    }

    fn blend_px(&mut self, x: i32, y: i32, col: [u8; 4]) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let idx = (y as usize * self.w + x as usize) * 4;
        let sa = col[3] as f32 / 255.0;
        let inv = 1.0 - sa;
        for c in 0..3 {
            self.pixels[idx + c] =
                (col[c] as f32 * sa + self.pixels[idx + c] as f32 * inv).clamp(0.0, 255.0) as u8;
        }
        self.pixels[idx + 3] = 255;
    }

    fn draw_circle_filled(&mut self, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
        let x0 = (cx - r - 1.0).floor() as i32;
        let x1 = (cx + r + 1.0).ceil() as i32;
        let y0 = (cy - r - 1.0).floor() as i32;
        let y1 = (cy + r + 1.0).ceil() as i32;
        for py in y0..=y1 {
            for px in x0..=x1 {
                let d = ((px as f32 - cx).powi(2) + (py as f32 - cy).powi(2)).sqrt();
                if d <= r + 0.6 {
                    let cov = ((r + 0.6 - d) / 1.1).clamp(0.0, 1.0);
                    let mut c = col;
                    c[3] = (col[3] as f32 * cov) as u8;
                    self.blend_px(px, py, c);
                }
            }
        }
    }

    fn draw_circle_ring(&mut self, cx: f32, cy: f32, r: f32, thickness: f32, col: [u8; 4]) {
        let x0 = (cx - r - thickness - 1.0).floor() as i32;
        let x1 = (cx + r + thickness + 1.0).ceil() as i32;
        let y0 = (cy - r - thickness - 1.0).floor() as i32;
        let y1 = (cy + r + thickness + 1.0).ceil() as i32;
        for py in y0..=y1 {
            for px in x0..=x1 {
                let d = (((px as f32 - cx).powi(2) + (py as f32 - cy).powi(2)).sqrt() - r).abs();
                if d <= thickness {
                    let cov = ((thickness - d) / (thickness * 0.55).max(0.5)).clamp(0.0, 1.0);
                    let mut c = col;
                    c[3] = (col[3] as f32 * cov) as u8;
                    self.blend_px(px, py, c);
                }
            }
        }
    }

    fn draw_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, thickness: f32, col: [u8; 4]) {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let steps = dx.abs().max(dy.abs()).ceil().max(1.0) as i32;
        let r = (thickness * 0.5).max(0.6);
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let px = x0 + dx * t;
            let py = y0 + dy * t;
            self.draw_circle_filled(px, py, r, col);
        }
    }

    fn draw_arrow(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, thickness: f32, col: [u8; 4]) {
        self.draw_line(x0, y0, x1, y1, thickness, col);
        let dir = Vec2::new(x1 - x0, y1 - y0).normalize_or_zero();
        if dir.length_squared() < 0.01 {
            return;
        }
        let perp = Vec2::new(-dir.y, dir.x);
        let head_len = 5.5;
        let head_w = 3.4;
        let base = Vec2::new(x1, y1) - dir * head_len;
        let p1 = base + perp * head_w;
        let p2 = base - perp * head_w;
        self.draw_line(x1, y1, p1.x, p1.y, thickness * 0.9, col);
        self.draw_line(x1, y1, p2.x, p2.y, thickness * 0.9, col);
    }

    fn draw_x(&mut self, cx: f32, cy: f32, half: f32, col: [u8; 4]) {
        self.draw_line(cx - half, cy - half, cx + half, cy + half, 1.5, col);
        self.draw_line(cx - half, cy + half, cx + half, cy - half, 1.5, col);
    }
}

/// Renders a crisp 192x112 Tecmo/Retro Bowl-style X's & O's diagram image directly from a `PlayDefinition`.
pub fn generate_play_diagram_image(
    play: &PlayDefinition,
    is_offense: bool,
    images: &mut Assets<Image>,
) -> Handle<Image> {
    let w = 192usize;
    let h = 112usize;
    let mut canvas = Canvas::new(w, h, [18, 52, 28, 255]);

    // Subtle alternating mowed turf bands
    for band in 0..6 {
        if band % 2 == 0 {
            let y_start = (band * h) / 6;
            let y_end = ((band + 1) * h) / 6;
            for py in y_start..y_end {
                for px in 0..w {
                    canvas.blend_px(px as i32, py as i32, [28, 72, 40, 95]);
                }
            }
        }
    }

    // Coordinate mapper: offense-local (right_yd in [-20..20], forward_yd) -> pixel (px, py)
    let (min_fwd, max_fwd) = if is_offense {
        (-8.5_f32, 28.0_f32)
    } else {
        (-5.5_f32, 26.0_f32)
    };
    let map_pt = |rx: f32, rf: f32| -> (f32, f32) {
        let nx = ((rx + 19.0) / 38.0).clamp(0.04, 0.96);
        let ny = 1.0 - ((rf - min_fwd) / (max_fwd - min_fwd)).clamp(0.05, 0.95);
        (nx * (w as f32), ny * (h as f32))
    };

    // Yard lines every 5 yards + crisp electric-blue Line of Scrimmage
    for yd in (-5..=25).step_by(5) {
        let (_, ly) = map_pt(0.0, yd as f32);
        let col = if yd == 0 {
            [42, 165, 255, 225]
        } else {
            [235, 245, 238, 45]
        };
        let thick = if yd == 0 { 1.8 } else { 1.0 };
        canvas.draw_line(4.0, ly, (w - 4) as f32, ly, thick, col);
    }

    // Hash ticks
    for yd in (-5..=25).step_by(2) {
        let (hx_l, hy) = map_pt(-3.5, yd as f32);
        let (hx_r, _) = map_pt(3.5, yd as f32);
        canvas.draw_line(hx_l - 1.5, hy, hx_l + 1.5, hy, 1.0, [255, 255, 255, 45]);
        canvas.draw_line(hx_r - 1.5, hy, hx_r + 1.5, hy, 1.0, [255, 255, 255, 45]);
    }

    // First pass: Draw assignments (routes, runs, zones, blitzes, blocks) behind player markers
    for slot in &play.formation.slots {
        let (sx, sy) = map_pt(slot.offset_yards.0, slot.offset_yards.1);
        match &slot.assignment {
            PlayAssignment::Route { waypoints_yards } => {
                let mut px = sx;
                let mut py = sy;
                let col = [255, 214, 46, 245];
                for (i, &(dx, df)) in waypoints_yards.iter().enumerate() {
                    let (nx, ny) = map_pt(slot.offset_yards.0 + dx, slot.offset_yards.1 + df);
                    if i + 1 == waypoints_yards.len() {
                        canvas.draw_arrow(px, py, nx, ny, 2.0, col);
                    } else {
                        canvas.draw_line(px, py, nx, ny, 2.0, col);
                    }
                    px = nx;
                    py = ny;
                }
            }
            PlayAssignment::BallCarrierRun { waypoints_yards } => {
                let mut px = sx;
                let mut py = sy;
                let col = [255, 92, 62, 250];
                for (i, &(rx, rf)) in waypoints_yards.iter().enumerate() {
                    let (nx, ny) = map_pt(rx, rf);
                    if i + 1 == waypoints_yards.len() {
                        canvas.draw_arrow(px, py, nx, ny, 2.4, col);
                    } else {
                        canvas.draw_line(px, py, nx, ny, 2.4, col);
                    }
                    px = nx;
                    py = ny;
                }
            }
            PlayAssignment::RunBlock { push_dir } => {
                let (nx, ny) = map_pt(
                    slot.offset_yards.0 + push_dir.0 * 2.2,
                    slot.offset_yards.1 + push_dir.1 * 2.2,
                );
                canvas.draw_line(sx, sy, nx, ny, 1.4, [215, 226, 238, 175]);
            }
            PlayAssignment::PassBlock { drop_depth_yards } => {
                let (nx, ny) = map_pt(
                    slot.offset_yards.0,
                    slot.offset_yards.1 - (*drop_depth_yards * 0.45),
                );
                canvas.draw_line(sx, sy, nx, ny, 1.4, [185, 205, 230, 145]);
            }
            PlayAssignment::ZoneCoverage {
                anchor_yards,
                radius_yards,
            } => {
                let (ax, ay) = map_pt(anchor_yards.0, anchor_yards.1);
                let r_px = (*radius_yards * 1.45).clamp(8.0, 22.0);
                canvas.draw_line(sx, sy, ax, ay, 1.5, [90, 195, 255, 195]);
                canvas.draw_circle_filled(ax, ay, r_px, [56, 162, 255, 72]);
                canvas.draw_circle_ring(ax, ay, r_px, 1.4, [96, 206, 255, 215]);
            }
            PlayAssignment::PassRush { lane_offset_yards } => {
                let (tx, ty) = map_pt(*lane_offset_yards, -3.5);
                canvas.draw_arrow(sx, sy, tx, ty, 2.0, [255, 78, 64, 240]);
            }
            PlayAssignment::ManCoverage { .. } => {
                let (tx, ty) = map_pt(slot.offset_yards.0, 0.5);
                canvas.draw_line(sx, sy, tx, ty, 1.6, [232, 118, 250, 210]);
                canvas.draw_circle_ring(tx, ty, 3.5, 1.2, [232, 118, 250, 220]);
            }
            PlayAssignment::RunFitSpy { anchor_yards } => {
                let (ax, ay) = map_pt(anchor_yards.0, anchor_yards.1);
                canvas.draw_line(sx, sy, ax, ay, 1.5, [255, 198, 56, 200]);
                canvas.draw_circle_ring(ax, ay, 7.0, 1.4, [255, 198, 56, 220]);
            }
            _ => {}
        }
    }

    // Second pass: Crisp white O's (Offense) or cyan-white X's (Defense)
    for slot in &play.formation.slots {
        let (sx, sy) = map_pt(slot.offset_yards.0, slot.offset_yards.1);
        if is_offense {
            canvas.draw_circle_filled(sx, sy, 3.0, [248, 251, 255, 255]);
            canvas.draw_circle_ring(sx, sy, 3.0, 1.0, [14, 24, 38, 255]);
        } else {
            canvas.draw_x(sx, sy, 3.2, [242, 250, 255, 255]);
        }
    }

    let mut img = Image::new(
        Extent3d {
            width: w as u32,
            height: h as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        canvas.pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    images.add(img)
}

fn get_or_generate_diagram(
    cache: &mut PlaybookDiagramCache,
    play: &PlayDefinition,
    is_offense: bool,
    images: &mut Assets<Image>,
) -> Handle<Image> {
    if let Some(existing) = cache.images.get(&play.id) {
        return existing.clone();
    }
    let handle = generate_play_diagram_image(play, is_offense, images);
    cache.images.insert(play.id.clone(), handle.clone());
    handle
}

const HOTKEY_LABELS: [&str; 12] = [
    "1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "-", "=",
];

fn spawn_playcall_ui(
    mut commands: Commands,
    match_state: Res<MatchState>,
    control: Res<ControlState>,
    rig: Res<CameraRig>,
    mut focus: ResMut<PlayCallFocus>,
    mut cache: ResMut<PlaybookDiagramCache>,
    mut images: Option<ResMut<Assets<Image>>>,
) {
    let possession = match_state.rules.possession;
    let user_on_offense = control.user_team.is_none_or(|t| t == possession);
    let total = if user_on_offense {
        match_state.playbooks.scrimmage_offense().len().max(1)
    } else {
        match_state.playbooks.scrimmage_defense().len().max(1)
    };
    let page_size = if user_on_offense { 12 } else { 9 };
    let cur = if user_on_offense {
        match_state.offensive_play_idx % total
    } else {
        match_state.defensive_play_idx % total
    };
    focus.focused_idx = cur;
    focus.page = cur / page_size;
    focus.dirty = false;

    spawn_playcall_ui_for_mode(
        &mut commands,
        &match_state,
        &control,
        rig.mode,
        &focus,
        &mut cache,
        images.as_deref_mut(),
    );
}

fn sync_playcall_ui_on_camera_change(
    mut commands: Commands,
    match_state: Res<MatchState>,
    control: Res<ControlState>,
    rig: Res<CameraRig>,
    mut focus: ResMut<PlayCallFocus>,
    mut cache: ResMut<PlaybookDiagramCache>,
    mut images: Option<ResMut<Assets<Image>>>,
    existing_roots: Query<(Entity, &PlayCallUiRoot)>,
) {
    let want_fp = rig.mode == CameraMode::FirstPerson;
    let mut needs_rebuild = existing_roots.is_empty() || focus.dirty;
    for (_, root) in &existing_roots {
        if root.layout_is_first_person != want_fp {
            needs_rebuild = true;
            break;
        }
    }
    if !needs_rebuild {
        return;
    }
    focus.dirty = false;
    for (e, _) in &existing_roots {
        commands.entity(e).despawn();
    }
    spawn_playcall_ui_for_mode(
        &mut commands,
        &match_state,
        &control,
        rig.mode,
        &focus,
        &mut cache,
        images.as_deref_mut(),
    );
}

fn spawn_playcall_ui_for_mode(
    commands: &mut Commands,
    match_state: &MatchState,
    control: &ControlState,
    cam_mode: CameraMode,
    focus: &PlayCallFocus,
    cache: &mut PlaybookDiagramCache,
    images: Option<&mut Assets<Image>>,
) {
    if cam_mode == CameraMode::FirstPerson {
        spawn_wrist_coach_ui(commands, match_state, control, focus, cache, images);
    } else {
        spawn_huddle_dock_ui(commands, match_state, control, cam_mode, focus, cache, images);
    }
}

fn spawn_action_pill(
    commands: &mut Commands,
    label: String,
    choice: PlayCallChoice,
    bg: Color,
    hov: Color,
    text_col: Color,
    font_px: f32,
    pad_x: f32,
    pad_y: f32,
) -> Entity {
    commands
        .spawn((
            choice,
            Node {
                padding: UiRect::axes(px(pad_x), px(pad_y)),
                border_radius: BorderRadius::all(px(5.0)),
                border: UiRect::all(px(1.0)),
                ..default()
            },
            BackgroundColor(bg),
            BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.24)),
            children![(
                Text::new(label),
                TextFont {
                    font_size: FontSize::Px(font_px),
                    ..default()
                },
                TextColor(text_col),
                Pickable::IGNORE,
            )],
        ))
        .observe(
            move |over: On<PointerOver>, mut bgs: Query<&mut BackgroundColor>| {
                if let Ok(mut b) = bgs.get_mut(over.entity) {
                    b.0 = hov;
                }
            },
        )
        .observe(
            move |out: On<PointerOut>, mut bgs: Query<&mut BackgroundColor>| {
                if let Ok(mut b) = bgs.get_mut(out.entity) {
                    b.0 = bg;
                }
            },
        )
        .observe(
            move |_click: On<PointerClick>, mut writer: MessageWriter<SelectPlayCallMessage>| {
                writer.write(SelectPlayCallMessage(choice));
            },
        )
        .id()
}

/// First-Person Authentic QB Wrist Coach strapped onto the QB's raised left forearm!
/// Leaves the entire upper half of the screen unobstructed so you look straight at your 10
/// teammates in the huddle through your helmet visor while reading plays off your arm.
fn spawn_wrist_coach_ui(
    commands: &mut Commands,
    match_state: &MatchState,
    control: &ControlState,
    focus: &PlayCallFocus,
    cache: &mut PlaybookDiagramCache,
    mut images: Option<&mut Assets<Image>>,
) {
    let rules = &match_state.rules;
    let possession = rules.possession;
    let user_team = control.user_team.unwrap_or(possession);
    let user_on_offense = user_team == possession;
    let team_def = match_state.team(user_team);
    let tc = team_def.colors;
    let team_primary = Color::srgb(tc.primary.0, tc.primary.1, tc.primary.2);
    let team_secondary = Color::srgb(tc.secondary.0, tc.secondary.1, tc.secondary.2);

    let situation = format!(
        "{}  •  {}  •  {} {}",
        rules.down_and_distance_label(),
        gridiron_core::format_yard_line(rules.line_of_scrimmage_yd),
        crate::hud::scorebug::format_quarter_badge(rules),
        crate::hud::scorebug::format_broadcast_clock(rules.clock.quarter_secs),
    );

    let root = commands
        .spawn((
            DespawnOnExit(PlayPhase::PlayCall),
            PlayCallUiRoot {
                layout_is_first_person: true,
            },
            GlobalZIndex(10),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100.0),
                height: percent(100.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                padding: UiRect {
                    top: px(16.0),
                    bottom: px(14.0),
                    left: px(16.0),
                    right: px(16.0),
                },
                ..default()
            },
            BackgroundColor(Color::NONE),
            Pickable::IGNORE,
        ))
        .id();

    // Slim top huddle situation pill (sits right along the upper brow above the raised wristband)
    let top_bar = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: px(12.0),
                padding: UiRect::axes(px(14.0), px(5.0)),
                border: UiRect::all(px(1.5)),
                border_radius: BorderRadius::all(px(20.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.06, 0.11, 0.78)),
            BorderColor::all(team_secondary),
            children![(
                Text::new(format!("IN THE HUDDLE  |  {situation}  |  RMB: LOOK AROUND")),
                TextFont {
                    font_size: FontSize::Px(12.5),
                    ..default()
                },
                TextColor(Color::srgb(0.95, 0.97, 1.0)),
                Pickable::IGNORE,
            )],
        ))
        .id();
    let cam_chip = spawn_action_pill(
        commands,
        "[C] 3RD PERSON".to_string(),
        PlayCallChoice::CycleCamera,
        team_primary,
        Color::srgb(0.20, 0.34, 0.56),
        Color::WHITE,
        11.5,
        10.0,
        3.5,
    );
    commands.entity(top_bar).add_child(cam_chip);
    commands.entity(root).add_child(top_bar);

    // Full-size QB Wrist Coach held right up to the helmet visor over the raised left forearm!
    let wrist_anchor = commands
        .spawn((
            Node {
                width: px(980.0),
                max_width: percent(96.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: px(0.0),
                ..default()
            },
            Pickable::IGNORE,
        ))
        .id();
    commands.entity(root).add_child(wrist_anchor);

    // Top Velcro Flip-Tab protruding from the wrist coach cuff
    let tab_title = if user_on_offense {
        format!("QB WRIST COACH  •  {}", team_def.full_name().to_uppercase())
    } else {
        format!(
            "GREEN DOT WRIST COACH  •  {}",
            team_def.full_name().to_uppercase()
        )
    };
    let default_preview = if user_on_offense {
        "CLICK A CALL OR PRESS [1-=] TO BREAK HUDDLE".to_string()
    } else if rules.snap_kind == SnapKind::Punt {
        "OFFENSE IN PUNT FORMATION — [P] PUNT RETURN | [F] PUNT BLOCK | [1-9] SAFE".to_string()
    } else if matches!(rules.snap_kind, SnapKind::FieldGoal | SnapKind::ExtraPointKick) {
        "OFFENSE IN KICK FORMATION — [F] FG BLOCK | [1-9] SAFE".to_string()
    } else {
        "CLICK A COVERAGE, [P] PUNT RETURN, OR [F] FG BLOCK".to_string()
    };

    let velcro_tab = commands
        .spawn((
            Node {
                width: px(760.0),
                max_width: percent(88.0),
                padding: UiRect::axes(px(16.0), px(6.0)),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                border: UiRect {
                    top: px(2.0),
                    left: px(2.0),
                    right: px(2.0),
                    bottom: px(0.0),
                },
                border_radius: BorderRadius::top(px(10.0)),
                ..default()
            },
            BackgroundColor(team_primary),
            BorderColor::all(Color::srgb(0.06, 0.07, 0.10)),
            children![
                (
                    Text::new(tab_title),
                    TextFont {
                        font_size: FontSize::Px(13.5),
                        ..default()
                    },
                    TextColor(team_secondary),
                    Pickable::IGNORE,
                ),
                (
                    WristPreviewLabel,
                    Text::new(default_preview),
                    TextFont {
                        font_size: FontSize::Px(12.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.96, 0.98, 1.0)),
                    Pickable::IGNORE,
                ),
            ],
        ))
        .id();
    commands.entity(wrist_anchor).add_child(velcro_tab);

    // Outer Matte Neoprene Forearm Band (full-size readable wristband with left/right elastic straps!)
    let neoprene_band = commands
        .spawn((
            Node {
                width: percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Stretch,
                column_gap: px(10.0),
                padding: UiRect::axes(px(14.0), px(12.0)),
                border: UiRect::all(px(3.0)),
                border_radius: BorderRadius::all(px(18.0)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.08, 0.09, 0.12)),
            BorderColor::all(Color::srgb(0.22, 0.24, 0.29)),
            BoxShadow::new(
                Color::srgba(0.0, 0.0, 0.0, 0.80),
                px(0.0),
                px(10.0),
                px(0.0),
                px(24.0),
            ),
        ))
        .id();
    commands.entity(wrist_anchor).add_child(neoprene_band);

    // Left forearm neoprene elastic strap accent
    let left_strap = commands
        .spawn((
            Node {
                width: px(16.0),
                border_radius: BorderRadius::all(px(7.0)),
                border: UiRect::left(px(4.0)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.13, 0.14, 0.18)),
            BorderColor::all(team_secondary),
            Pickable::IGNORE,
        ))
        .id();
    commands.entity(neoprene_band).add_child(left_strap);

    // Clear Vinyl Playbook Window containing the laminated off-white athletic play card
    let vinyl_window = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                flex_direction: FlexDirection::Column,
                row_gap: px(8.0),
                padding: UiRect::all(px(10.0)),
                border: UiRect::all(px(2.5)),
                border_radius: BorderRadius::all(px(10.0)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.94, 0.95, 0.91)),
            BorderColor::all(Color::srgb(0.15, 0.17, 0.22)),
        ))
        .id();
    commands.entity(neoprene_band).add_child(vinyl_window);

    // Subtle glossy vinyl plastic glare strip across the top of the clear window
    let glare = commands
        .spawn((
            Node {
                width: percent(100.0),
                height: px(4.0),
                border_radius: BorderRadius::all(px(2.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.62)),
            Pickable::IGNORE,
        ))
        .id();
    commands.entity(vinyl_window).add_child(glare);

    let all_plays: Vec<PlayDefinition> = if user_on_offense {
        match_state
            .playbooks
            .scrimmage_offense()
            .into_iter()
            .cloned()
            .collect()
    } else {
        match_state
            .playbooks
            .scrimmage_defense()
            .into_iter()
            .cloned()
            .collect()
    };

    let cols: usize = if user_on_offense { 4 } else { 3 };
    let page_size: usize = if user_on_offense { 12 } else { 9 };
    let total_pages = all_plays.len().div_ceil(page_size).max(1);
    let page = focus.page % total_pages;
    let page_start = page * page_size;
    let page_end = (page_start + page_size).min(all_plays.len());
    let plays = &all_plays[page_start..page_end];
    let diag_h = if user_on_offense { 94.0 } else { 108.0 };

    let card_grid = commands
        .spawn(Node {
            width: percent(100.0),
            flex_direction: FlexDirection::Column,
            row_gap: px(8.0),
            ..default()
        })
        .id();
    commands.entity(vinyl_window).add_child(card_grid);

    for (row_i, chunk) in plays.chunks(cols).enumerate() {
        let row_node = commands
            .spawn(Node {
                width: percent(100.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                column_gap: px(8.0),
                ..default()
            })
            .id();
        commands.entity(card_grid).add_child(row_node);

        for (col_i, play) in chunk.iter().enumerate() {
            let local_idx = row_i * cols + col_i;
            let idx = page_start + local_idx;
            let choice = if user_on_offense {
                PlayCallChoice::OffensePlay(idx)
            } else {
                PlayCallChoice::DefensePlay(idx)
            };
            let is_selected = idx == focus.focused_idx;

            let (badge_bg, cell_tint) = if user_on_offense {
                match play.category {
                    PlayCategory::Run => (
                        Color::srgb(0.76, 0.14, 0.14),
                        Color::srgb(0.99, 0.94, 0.92),
                    ),
                    PlayCategory::Pass => (
                        Color::srgb(0.09, 0.28, 0.60),
                        Color::srgb(0.93, 0.96, 0.99),
                    ),
                    PlayCategory::SpecialTeams => (
                        Color::srgb(0.14, 0.45, 0.22),
                        Color::srgb(0.93, 0.98, 0.94),
                    ),
                }
            } else if play.id.contains("blitz") {
                (
                    Color::srgb(0.78, 0.14, 0.14),
                    Color::srgb(0.99, 0.93, 0.93),
                )
            } else if play.category == PlayCategory::Run {
                (
                    Color::srgb(0.72, 0.44, 0.06),
                    Color::srgb(0.99, 0.97, 0.91),
                )
            } else if play.id.contains("man") {
                (
                    Color::srgb(0.50, 0.18, 0.64),
                    Color::srgb(0.97, 0.94, 0.99),
                )
            } else {
                (
                    Color::srgb(0.09, 0.30, 0.62),
                    Color::srgb(0.93, 0.96, 0.99),
                )
            };

            let base_bg = if is_selected {
                Color::srgb(1.0, 0.96, 0.72)
            } else {
                cell_tint
            };
            let hover_bg = Color::srgb(1.0, 0.93, 0.42);
            let base_border = if is_selected {
                Color::srgb(0.84, 0.52, 0.04)
            } else {
                Color::srgb(0.22, 0.25, 0.30)
            };

            let diagram_handle = images
                .as_deref_mut()
                .map(|imgs| get_or_generate_diagram(cache, play, user_on_offense, imgs));

            let hotkey = HOTKEY_LABELS.get(local_idx).copied().unwrap_or("");
            let preview_str = format!(
                "{} ({}) — {}",
                play.name.to_uppercase(),
                play.formation_name.to_uppercase(),
                play.description
            );
            let sub_label = format!(
                "{}  •  {}",
                play.formation_name.to_uppercase(),
                play.category.tag()
            );

            let cell = commands
                .spawn((
                    choice,
                    Node {
                        flex_grow: 1.0,
                        flex_basis: px(0.0),
                        padding: UiRect::all(px(6.0)),
                        flex_direction: FlexDirection::Column,
                        row_gap: px(4.0),
                        border: UiRect::all(px(1.5)),
                        border_radius: BorderRadius::all(px(5.0)),
                        ..default()
                    },
                    BackgroundColor(base_bg),
                    BorderColor::all(base_border),
                ))
                .observe(
                    move |over: On<PointerOver>,
                          mut q: Query<(&mut BackgroundColor, &mut BorderColor)>,
                          mut prev_w: MessageWriter<HoveredPlayLabelMessage>| {
                        if let Ok((mut bg, mut border)) = q.get_mut(over.entity) {
                            bg.0 = hover_bg;
                            border.set_all(Color::srgb(0.06, 0.09, 0.15));
                        }
                        prev_w.write(HoveredPlayLabelMessage(preview_str.clone()));
                    },
                )
                .observe(
                    move |out: On<PointerOut>,
                          mut q: Query<(&mut BackgroundColor, &mut BorderColor)>| {
                        if let Ok((mut bg, mut border)) = q.get_mut(out.entity) {
                            bg.0 = base_bg;
                            border.set_all(base_border);
                        }
                    },
                )
                .observe(
                    move |_click: On<PointerClick>,
                          mut writer: MessageWriter<SelectPlayCallMessage>| {
                        writer.write(SelectPlayCallMessage(choice));
                    },
                )
                .id();

            if let Some(handle) = diagram_handle {
                let diag = commands
                    .spawn((
                        ImageNode {
                            image: handle,
                            image_mode: NodeImageMode::Stretch,
                            ..default()
                        },
                        Node {
                            width: percent(100.0),
                            height: px(diag_h),
                            border: UiRect::all(px(1.0)),
                            border_radius: BorderRadius::all(px(4.0)),
                            ..default()
                        },
                        BorderColor::all(Color::srgb(0.14, 0.18, 0.22)),
                        Pickable::IGNORE,
                    ))
                    .id();
                commands.entity(cell).add_child(diag);
            }

            let title_row = commands
                .spawn((
                    Node {
                        width: percent(100.0),
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    Pickable::IGNORE,
                    children![
                        (
                            Text::new(play.name.clone()),
                            TextFont {
                                font_size: FontSize::Px(13.5),
                                ..default()
                            },
                            TextColor(Color::srgb(0.07, 0.09, 0.13)),
                            Pickable::IGNORE,
                        ),
                        (
                            Node {
                                padding: UiRect::axes(px(5.0), px(1.5)),
                                border_radius: BorderRadius::all(px(3.0)),
                                ..default()
                            },
                            BackgroundColor(badge_bg),
                            Pickable::IGNORE,
                            children![(
                                Text::new(hotkey),
                                TextFont {
                                    font_size: FontSize::Px(11.0),
                                    ..default()
                                },
                                TextColor(Color::WHITE),
                                Pickable::IGNORE,
                            )],
                        ),
                    ],
                ))
                .id();
            commands.entity(cell).add_child(title_row);

            let sub = commands
                .spawn((
                    Text::new(sub_label),
                    TextFont {
                        font_size: FontSize::Px(10.5),
                        ..default()
                    },
                    TextColor(badge_bg),
                    Pickable::IGNORE,
                ))
                .id();
            commands.entity(cell).add_child(sub);

            commands.entity(row_node).add_child(cell);
        }
    }

    // Bottom laminated action strip inside the vinyl window
    let action_row = commands
        .spawn(Node {
            width: percent(100.0),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(8.0),
            ..default()
        })
        .id();
    commands.entity(vinyl_window).add_child(action_row);

    let coach_btn = spawn_action_pill(
        commands,
        "[SPACE / ENTER] COACH'S SUGGESTION".to_string(),
        PlayCallChoice::CoachPick,
        Color::srgb(0.11, 0.44, 0.21),
        Color::srgb(0.16, 0.58, 0.28),
        Color::WHITE,
        13.5,
        14.0,
        7.0,
    );
    commands.entity(action_row).add_child(coach_btn);

    if user_on_offense && rules.snap_kind != SnapKind::TwoPointConversion {
        let fg_yds = (100.0 - rules.line_of_scrimmage_yd + 17.0).round() as i32;
        let punt_btn = spawn_action_pill(
            commands,
            "[P] PUNT FORMATION".to_string(),
            PlayCallChoice::Punt,
            Color::srgb(0.16, 0.24, 0.40),
            Color::srgb(0.24, 0.36, 0.56),
            Color::WHITE,
            13.5,
            14.0,
            7.0,
        );
        let fg_btn = spawn_action_pill(
            commands,
            format!("[F] FIELD GOAL ({fg_yds} YDS)"),
            PlayCallChoice::FieldGoal,
            Color::srgb(0.56, 0.38, 0.08),
            Color::srgb(0.72, 0.50, 0.12),
            Color::WHITE,
            13.5,
            14.0,
            7.0,
        );
        commands.entity(action_row).add_child(punt_btn);
        commands.entity(action_row).add_child(fg_btn);
    } else if !user_on_offense && rules.snap_kind != SnapKind::TwoPointConversion {
        let punt_highlight = rules.snap_kind == SnapKind::Punt || rules.down >= 4;
        let fg_highlight = matches!(rules.snap_kind, SnapKind::FieldGoal | SnapKind::ExtraPointKick);
        let punt_ret_btn = spawn_action_pill(
            commands,
            "[P] PUNT RETURN".to_string(),
            PlayCallChoice::PuntReturn,
            if punt_highlight {
                Color::srgb(0.08, 0.36, 0.64)
            } else {
                Color::srgb(0.16, 0.24, 0.40)
            },
            Color::srgb(0.16, 0.48, 0.78),
            Color::WHITE,
            13.5,
            14.0,
            7.0,
        );
        let block_btn = spawn_action_pill(
            commands,
            "[F] PUNT / FG BLOCK".to_string(),
            PlayCallChoice::FgBlock,
            if fg_highlight {
                Color::srgb(0.68, 0.30, 0.08)
            } else {
                Color::srgb(0.50, 0.32, 0.08)
            },
            Color::srgb(0.76, 0.44, 0.14),
            Color::WHITE,
            13.5,
            14.0,
            7.0,
        );
        commands.entity(action_row).add_child(punt_ret_btn);
        commands.entity(action_row).add_child(block_btn);
    }

    // Right forearm neoprene elastic strap accent
    let right_strap = commands
        .spawn((
            Node {
                width: px(16.0),
                border_radius: BorderRadius::all(px(7.0)),
                border: UiRect::right(px(4.0)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.13, 0.14, 0.18)),
            BorderColor::all(team_secondary),
            Pickable::IGNORE,
        ))
        .id();
    commands.entity(neoprene_band).add_child(right_strap);
}

/// Third-Person & Coach-Cam compact lower-dock Playbook Drawer so all 11 huddled players stay
/// crystal-clear and completely unobstructed in the upper viewport while you pick your play!
fn spawn_huddle_dock_ui(
    commands: &mut Commands,
    match_state: &MatchState,
    control: &ControlState,
    cam_mode: CameraMode,
    focus: &PlayCallFocus,
    cache: &mut PlaybookDiagramCache,
    mut images: Option<&mut Assets<Image>>,
) {
    let rules = &match_state.rules;
    let possession = rules.possession;
    let user_team = control.user_team.unwrap_or(possession);
    let user_on_offense = user_team == possession;
    let team_def = match_state.team(user_team);
    let tc = team_def.colors;
    let team_primary = Color::srgb(tc.primary.0, tc.primary.1, tc.primary.2);
    let team_secondary = Color::srgb(tc.secondary.0, tc.secondary.1, tc.secondary.2);

    let side_title = if user_on_offense {
        format!(
            "{}  —  IN THE HUDDLE (OFFENSE)",
            team_def.full_name().to_uppercase()
        )
    } else if rules.snap_kind == SnapKind::Punt {
        format!(
            "{}  —  OFFENSE IN PUNT FORMATION!",
            team_def.full_name().to_uppercase()
        )
    } else if matches!(rules.snap_kind, SnapKind::FieldGoal | SnapKind::ExtraPointKick) {
        format!(
            "{}  —  OFFENSE IN FIELD GOAL FORMATION!",
            team_def.full_name().to_uppercase()
        )
    } else {
        format!(
            "{}  —  IN THE HUDDLE (DEFENSE)",
            team_def.full_name().to_uppercase()
        )
    };
    let situation = format!(
        "{}  |  {}  |  {} {}",
        rules.down_and_distance_label(),
        gridiron_core::format_yard_line(rules.line_of_scrimmage_yd),
        crate::hud::scorebug::format_quarter_badge(rules),
        crate::hud::scorebug::format_broadcast_clock(rules.clock.quarter_secs),
    );

    let root = commands
        .spawn((
            DespawnOnExit(PlayPhase::PlayCall),
            PlayCallUiRoot {
                layout_is_first_person: false,
            },
            GlobalZIndex(10),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100.0),
                height: percent(100.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::FlexEnd,
                align_items: AlignItems::Center,
                padding: UiRect {
                    left: px(16.0),
                    right: px(16.0),
                    bottom: px(12.0),
                    top: px(12.0),
                },
                ..default()
            },
            BackgroundColor(Color::NONE),
            Pickable::IGNORE,
        ))
        .id();

    let sheet = commands
        .spawn((
            Node {
                width: px(940.0),
                max_width: percent(96.0),
                flex_direction: FlexDirection::Column,
                row_gap: px(7.0),
                padding: UiRect::all(px(11.0)),
                border: UiRect::all(px(2.0)),
                border_radius: BorderRadius::all(px(10.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.05, 0.08, 0.14, 0.90)),
            BorderColor::all(team_secondary),
            BoxShadow::new(
                Color::srgba(0.0, 0.0, 0.0, 0.72),
                px(0.0),
                px(8.0),
                px(0.0),
                px(20.0),
            ),
        ))
        .id();
    commands.entity(root).add_child(sheet);

    // Compact Header bar styled with team colors + live Camera switch button
    let header = commands
        .spawn((
            Node {
                width: percent(100.0),
                padding: UiRect::axes(px(12.0), px(6.0)),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                border_radius: BorderRadius::all(px(6.0)),
                border: UiRect::left(px(5.0)),
                ..default()
            },
            BackgroundColor(team_primary),
            BorderColor::all(team_secondary),
            children![
                (
                    Text::new(side_title),
                    TextFont {
                        font_size: FontSize::Px(15.5),
                        ..default()
                    },
                    TextColor(Color::WHITE),
                    Pickable::IGNORE,
                ),
                (
                    Text::new(situation),
                    TextFont {
                        font_size: FontSize::Px(13.5),
                        ..default()
                    },
                    TextColor(Color::srgb(0.99, 0.86, 0.28)),
                    Pickable::IGNORE,
                ),
            ],
        ))
        .id();

    let next_cam_label = match cam_mode {
        CameraMode::ThirdPerson => "[C] 1ST PERSON WRISTBAND",
        CameraMode::CoachCam => "[C] 3RD PERSON HUDDLE",
        CameraMode::FirstPerson => "[C] 3RD PERSON HUDDLE",
    };
    let cam_btn = spawn_action_pill(
        commands,
        next_cam_label.to_string(),
        PlayCallChoice::CycleCamera,
        Color::srgba(0.04, 0.07, 0.13, 0.78),
        Color::srgba(0.14, 0.24, 0.40, 0.95),
        Color::srgb(0.98, 0.86, 0.30),
        11.5,
        10.0,
        4.0,
    );
    commands.entity(header).add_child(cam_btn);
    commands.entity(sheet).add_child(header);

    // Paginated Play cards grid (12 per page offense 4x3, 9 per page defense 3x3; [TAB / LB-RB] pages!)
    let all_plays: Vec<PlayDefinition> = if user_on_offense {
        match_state
            .playbooks
            .scrimmage_offense()
            .into_iter()
            .cloned()
            .collect()
    } else {
        match_state
            .playbooks
            .scrimmage_defense()
            .into_iter()
            .cloned()
            .collect()
    };

    let cols: usize = if user_on_offense { 4 } else { 3 };
    let page_size: usize = if user_on_offense { 12 } else { 9 };
    let total_pages = all_plays.len().div_ceil(page_size).max(1);
    let page = focus.page % total_pages;
    let page_start = page * page_size;
    let page_end = (page_start + page_size).min(all_plays.len());
    let plays = &all_plays[page_start..page_end];
    let diag_h = if user_on_offense { 96.0 } else { 110.0 };

    let grid = commands
        .spawn(Node {
            width: percent(100.0),
            flex_direction: FlexDirection::Column,
            row_gap: px(9.0),
            ..default()
        })
        .id();
    commands.entity(sheet).add_child(grid);

    for (row_i, chunk) in plays.chunks(cols).enumerate() {
        let row_node = commands
            .spawn(Node {
                width: percent(100.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                column_gap: px(9.0),
                ..default()
            })
            .id();
        commands.entity(grid).add_child(row_node);

        for (col_i, play) in chunk.iter().enumerate() {
            let local_idx = row_i * cols + col_i;
            let idx = page_start + local_idx;
            let choice = if user_on_offense {
                PlayCallChoice::OffensePlay(idx)
            } else {
                PlayCallChoice::DefensePlay(idx)
            };
            let is_selected = idx == focus.focused_idx;

            let tag_color = if user_on_offense {
                match play.category {
                    PlayCategory::Run => Color::srgb(0.95, 0.42, 0.20),
                    PlayCategory::Pass => Color::srgb(0.22, 0.76, 0.98),
                    PlayCategory::SpecialTeams => Color::srgb(0.95, 0.78, 0.18),
                }
            } else if play.id.contains("blitz") {
                Color::srgb(0.94, 0.28, 0.24)
            } else if play.category == PlayCategory::Run {
                Color::srgb(0.95, 0.64, 0.16)
            } else if play.id.contains("man") {
                Color::srgb(0.84, 0.42, 0.96)
            } else {
                Color::srgb(0.24, 0.72, 0.98)
            };

            let base_bg = if is_selected {
                Color::srgb(0.12, 0.19, 0.30)
            } else {
                Color::srgb(0.08, 0.12, 0.20)
            };
            let hover_bg = Color::srgb(0.16, 0.25, 0.39);
            let base_border = if is_selected {
                Color::srgb(0.98, 0.82, 0.22)
            } else {
                Color::srgba(1.0, 1.0, 1.0, 0.16)
            };

            let diagram_handle = images
                .as_deref_mut()
                .map(|imgs| get_or_generate_diagram(cache, play, user_on_offense, imgs));

            let hotkey = HOTKEY_LABELS.get(local_idx).copied().unwrap_or("");
            let sub_label = format!(
                "{}  •  {}",
                play.formation_name.to_uppercase(),
                play.category.tag()
            );

            let card = commands
                .spawn((
                    choice,
                    Node {
                        flex_grow: 1.0,
                        flex_basis: px(0.0),
                        padding: UiRect::all(px(6.0)),
                        flex_direction: FlexDirection::Column,
                        row_gap: px(4.0),
                        border: UiRect::all(px(1.5)),
                        border_radius: BorderRadius::all(px(6.0)),
                        ..default()
                    },
                    BackgroundColor(base_bg),
                    BorderColor::all(base_border),
                ))
                .observe(
                    move |over: On<PointerOver>,
                          mut q: Query<(&mut BackgroundColor, &mut BorderColor)>| {
                        if let Ok((mut bg, mut border)) = q.get_mut(over.entity) {
                            bg.0 = hover_bg;
                            border.set_all(Color::srgb(0.99, 0.84, 0.24));
                        }
                    },
                )
                .observe(
                    move |out: On<PointerOut>,
                          mut q: Query<(&mut BackgroundColor, &mut BorderColor)>| {
                        if let Ok((mut bg, mut border)) = q.get_mut(out.entity) {
                            bg.0 = base_bg;
                            border.set_all(base_border);
                        }
                    },
                )
                .observe(
                    move |_click: On<PointerClick>,
                          mut writer: MessageWriter<SelectPlayCallMessage>| {
                        writer.write(SelectPlayCallMessage(choice));
                    },
                )
                .id();

            if let Some(handle) = diagram_handle {
                let diag = commands
                    .spawn((
                        ImageNode {
                            image: handle,
                            image_mode: NodeImageMode::Stretch,
                            ..default()
                        },
                        Node {
                            width: percent(100.0),
                            height: px(diag_h),
                            border_radius: BorderRadius::all(px(4.0)),
                            ..default()
                        },
                        Pickable::IGNORE,
                    ))
                    .id();
                commands.entity(card).add_child(diag);
            }

            let title_row = commands
                .spawn((
                    Node {
                        width: percent(100.0),
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    Pickable::IGNORE,
                    children![
                        (
                            Text::new(play.name.clone()),
                            TextFont {
                                font_size: FontSize::Px(13.5),
                                ..default()
                            },
                            TextColor(Color::WHITE),
                            Pickable::IGNORE,
                        ),
                        (
                            Text::new(format!("[{hotkey}]")),
                            TextFont {
                                font_size: FontSize::Px(12.0),
                                ..default()
                            },
                            TextColor(Color::srgb(0.98, 0.82, 0.22)),
                            Pickable::IGNORE,
                        ),
                    ],
                ))
                .id();
            commands.entity(card).add_child(title_row);

            let sub = commands
                .spawn((
                    Text::new(sub_label),
                    TextFont {
                        font_size: FontSize::Px(10.5),
                        ..default()
                    },
                    TextColor(tag_color),
                    Pickable::IGNORE,
                ))
                .id();
            commands.entity(card).add_child(sub);

            commands.entity(row_node).add_child(card);
        }
    }

    // Bottom action row (Special Teams + Coach's Suggestion quick pick)
    let footer = commands
        .spawn(Node {
            width: percent(100.0),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(8.0),
            ..default()
        })
        .id();
    commands.entity(sheet).add_child(footer);

    let coach_btn = spawn_action_pill(
        commands,
        "[SPACE / ENTER] COACH'S SUGGESTION".to_string(),
        PlayCallChoice::CoachPick,
        Color::srgb(0.14, 0.48, 0.24),
        Color::srgb(0.20, 0.62, 0.32),
        Color::WHITE,
        13.0,
        14.0,
        6.0,
    );
    commands.entity(footer).add_child(coach_btn);

    if user_on_offense && rules.snap_kind != SnapKind::TwoPointConversion {
        let fg_yds = (100.0 - rules.line_of_scrimmage_yd + 17.0).round() as i32;
        let punt_btn = spawn_action_pill(
            commands,
            "[P] PUNT FORMATION".to_string(),
            PlayCallChoice::Punt,
            Color::srgb(0.18, 0.26, 0.42),
            Color::srgb(0.26, 0.38, 0.58),
            Color::WHITE,
            13.0,
            14.0,
            6.0,
        );
        let fg_btn = spawn_action_pill(
            commands,
            format!("[F] FIELD GOAL ({fg_yds} YDS)"),
            PlayCallChoice::FieldGoal,
            Color::srgb(0.48, 0.34, 0.10),
            Color::srgb(0.66, 0.48, 0.14),
            Color::WHITE,
            13.0,
            14.0,
            6.0,
        );
        commands.entity(footer).add_child(punt_btn);
        commands.entity(footer).add_child(fg_btn);
    } else if !user_on_offense && rules.snap_kind != SnapKind::TwoPointConversion {
        let punt_highlight = rules.snap_kind == SnapKind::Punt || rules.down >= 4;
        let fg_highlight = matches!(rules.snap_kind, SnapKind::FieldGoal | SnapKind::ExtraPointKick);
        let punt_ret_btn = spawn_action_pill(
            commands,
            "[P] PUNT RETURN".to_string(),
            PlayCallChoice::PuntReturn,
            if punt_highlight {
                Color::srgb(0.10, 0.42, 0.72)
            } else {
                Color::srgb(0.18, 0.26, 0.42)
            },
            Color::srgb(0.18, 0.54, 0.86),
            Color::WHITE,
            13.0,
            14.0,
            6.0,
        );
        let block_btn = spawn_action_pill(
            commands,
            "[F] PUNT / FG BLOCK".to_string(),
            PlayCallChoice::FgBlock,
            if fg_highlight {
                Color::srgb(0.66, 0.32, 0.08)
            } else {
                Color::srgb(0.48, 0.34, 0.10)
            },
            Color::srgb(0.76, 0.44, 0.14),
            Color::WHITE,
            13.0,
            14.0,
            6.0,
        );
        commands.entity(footer).add_child(punt_ret_btn);
        commands.entity(footer).add_child(block_btn);
    }
}

fn update_wrist_preview_label(
    mut reader: MessageReader<HoveredPlayLabelMessage>,
    mut labels: Query<&mut Text, With<WristPreviewLabel>>,
) {
    let Some(last) = reader.read().last() else {
        return;
    };
    if let Ok(mut txt) = labels.single_mut() {
        **txt = last.0.clone();
    }
}

/// Allows holding Right Mouse Button while in the huddle to glance around at your teammates!
fn handle_playcall_look_around(
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    mouse_motion: Res<AccumulatedMouseMotion>,
    match_state: Res<MatchState>,
    control: Res<ControlState>,
    mut rig: ResMut<CameraRig>,
) {
    if rig.mode != CameraMode::FirstPerson
        || !mouse_buttons.pressed(MouseButton::Right)
        || mouse_motion.delta == Vec2::ZERO
    {
        return;
    }

    let possession = match_state.rules.possession;
    let user_on_offense = control.user_team.is_none_or(|t| t == possession);
    let drive_z = drive_direction(possession);
    let base_dir = Vec3::new(0.0, 0.0, if user_on_offense { drive_z } else { -drive_z });
    let base_yaw = horizontal_dir_to_yaw(base_dir);

    let sens = 0.0024;
    let proposed_yaw = rig.yaw - mouse_motion.delta.x * sens;
    let offset = angle_diff(base_yaw, proposed_yaw).clamp(-1.05, 1.05);
    rig.yaw = base_yaw + offset;
    rig.pitch = (rig.pitch - mouse_motion.delta.y * sens).clamp(-0.42, 0.45);
}

fn handle_playcall_keyboard(
    keys: Res<ButtonInput<KeyCode>>,
    gp: Res<GamepadFrameState>,
    match_state: Res<MatchState>,
    control: Res<ControlState>,
    mut focus: ResMut<PlayCallFocus>,
    mut writer: MessageWriter<SelectPlayCallMessage>,
) {
    let possession = match_state.rules.possession;
    let user_on_offense = control.user_team.is_none_or(|t| t == possession);
    let cols: usize = if user_on_offense { 4 } else { 3 };
    let page_size: usize = if user_on_offense { 12 } else { 9 };
    let max_plays = if user_on_offense {
        match_state.playbooks.scrimmage_offense().len().max(1)
    } else {
        match_state.playbooks.scrimmage_defense().len().max(1)
    };
    let total_pages = max_plays.div_ceil(page_size).max(1);

    // C or Gamepad Y: Switch live between 1st-Person QB Wrist Coach, 3rd-Person Huddle, and Coach Cam!
    if keys.just_pressed(KeyCode::KeyC) || gp.north_just_pressed {
        writer.write(SelectPlayCallMessage(PlayCallChoice::CycleCamera));
        return;
    }

    // Tab or Gamepad LB/RB: Flip playbook page (26 offense / 15 defense plays!)
    if keys.just_pressed(KeyCode::Tab) || gp.rb_just_pressed {
        focus.page = (focus.page + 1) % total_pages;
        focus.focused_idx = (focus.page * page_size).min(max_plays - 1);
        focus.dirty = true;
        return;
    }
    if gp.lb_just_pressed {
        focus.page = (focus.page + total_pages - 1) % total_pages;
        focus.focused_idx = (focus.page * page_size).min(max_plays - 1);
        focus.dirty = true;
        return;
    }

    // Grid navigation via Arrow keys or Gamepad D-pad / Left-Stick
    let mut new_focus = focus.focused_idx.min(max_plays - 1);
    let mut moved = false;
    if keys.just_pressed(KeyCode::ArrowRight) || gp.nav_right {
        new_focus = (new_focus + 1) % max_plays;
        moved = true;
    } else if keys.just_pressed(KeyCode::ArrowLeft) || gp.nav_left {
        new_focus = (new_focus + max_plays - 1) % max_plays;
        moved = true;
    } else if keys.just_pressed(KeyCode::ArrowDown) || gp.nav_down {
        new_focus = (new_focus + cols).min(max_plays - 1);
        moved = true;
    } else if keys.just_pressed(KeyCode::ArrowUp) || gp.nav_up {
        new_focus = new_focus.saturating_sub(cols);
        moved = true;
    }
    if moved {
        focus.focused_idx = new_focus;
        focus.page = new_focus / page_size;
        focus.dirty = true;
        return;
    }

    // Space / Gamepad West (X): Coach Pick; Enter / Gamepad South (A): Call focused play!
    if keys.just_pressed(KeyCode::Space) || gp.west_just_pressed {
        writer.write(SelectPlayCallMessage(PlayCallChoice::CoachPick));
        return;
    }
    if keys.just_pressed(KeyCode::Enter) || gp.south_just_pressed {
        let choice = if user_on_offense {
            PlayCallChoice::OffensePlay(focus.focused_idx % max_plays)
        } else {
            PlayCallChoice::DefensePlay(focus.focused_idx % max_plays)
        };
        writer.write(SelectPlayCallMessage(choice));
        return;
    }

    if match_state.rules.snap_kind != SnapKind::TwoPointConversion {
        if keys.just_pressed(KeyCode::KeyP) {
            writer.write(SelectPlayCallMessage(if user_on_offense {
                PlayCallChoice::Punt
            } else {
                PlayCallChoice::PuntReturn
            }));
            return;
        }
        if keys.just_pressed(KeyCode::KeyF) {
            writer.write(SelectPlayCallMessage(if user_on_offense {
                PlayCallChoice::FieldGoal
            } else {
                PlayCallChoice::FgBlock
            }));
            return;
        }
    }

    let play_keys = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
        KeyCode::Digit0,
        KeyCode::Minus,
        KeyCode::Equal,
    ];
    let page_start = (focus.page % total_pages) * page_size;
    let visible = (max_plays.saturating_sub(page_start)).min(page_size);

    for (local_idx, k) in play_keys.iter().take(visible).enumerate() {
        if keys.just_pressed(*k) {
            let idx = page_start + local_idx;
            let choice = if user_on_offense {
                PlayCallChoice::OffensePlay(idx)
            } else {
                PlayCallChoice::DefensePlay(idx)
            };
            writer.write(SelectPlayCallMessage(choice));
            return;
        }
    }
}

fn handle_playcall_selection(
    mut reader: MessageReader<SelectPlayCallMessage>,
    mut match_state: ResMut<MatchState>,
    control: Res<ControlState>,
    mut cpu_coord: ResMut<CpuCoordinatorState>,
    mut huddle_break: ResMut<HuddleBreakState>,
    mut rig: ResMut<CameraRig>,
    mut next_phase: ResMut<NextState<PlayPhase>>,
) {
    let Some(msg) = reader.read().next() else {
        return;
    };
    let possession = match_state.rules.possession;
    let user_on_offense = control.user_team.is_none_or(|t| t == possession);

    match msg.0 {
        PlayCallChoice::CycleCamera => {
            rig.mode = rig.mode.next();
            let drive_z = drive_direction(possession);
            let look_dir = Vec3::new(0.0, 0.0, if user_on_offense { drive_z } else { -drive_z });
            rig.yaw = horizontal_dir_to_yaw(look_dir);
            rig.pitch = -0.02;
            rig.initialized = false;
            for _ in reader.read() {}
            return;
        }
        PlayCallChoice::OffensePlay(idx) => {
            match_state.offensive_play_idx = idx;
            match_state.defensive_st_call = DefensiveStCall::Auto;
            if matches!(match_state.rules.snap_kind, SnapKind::Punt | SnapKind::FieldGoal) {
                match_state.rules.snap_kind = SnapKind::Scrimmage;
            }
        }
        PlayCallChoice::DefensePlay(idx) => {
            match_state.defensive_play_idx = idx;
            match_state.defensive_st_call = DefensiveStCall::BaseDefense;
        }
        PlayCallChoice::Punt => {
            match_state.rules.snap_kind = SnapKind::Punt;
            match_state.defensive_st_call = DefensiveStCall::Auto;
        }
        PlayCallChoice::FieldGoal => {
            match_state.rules.snap_kind = SnapKind::FieldGoal;
            match_state.defensive_st_call = DefensiveStCall::Auto;
        }
        PlayCallChoice::PuntReturn => {
            match_state.defensive_st_call = DefensiveStCall::PuntReturn;
        }
        PlayCallChoice::FgBlock => {
            match_state.defensive_st_call = DefensiveStCall::FgBlock;
        }
        PlayCallChoice::CoachPick => {
            let mut rng = rand::rng();
            let roll: f32 = rand::Rng::random(&mut rng);
            if user_on_offense {
                let off_plays = match_state.playbooks.scrimmage_offense();
                let (snap_override, idx) =
                    choose_cpu_offense_call(&match_state.rules, &off_plays, roll);
                match_state.offensive_play_idx = idx;
                match_state.defensive_st_call = DefensiveStCall::Auto;
                if let Some(sk) = snap_override {
                    match_state.rules.snap_kind = sk;
                }
            } else if match_state.rules.snap_kind == SnapKind::Punt {
                match_state.defensive_st_call = DefensiveStCall::PuntReturn;
            } else if matches!(
                match_state.rules.snap_kind,
                SnapKind::FieldGoal | SnapKind::ExtraPointKick
            ) {
                match_state.defensive_st_call = DefensiveStCall::FgBlock;
            } else {
                let def_plays = match_state.playbooks.scrimmage_defense();
                match_state.defensive_play_idx =
                    choose_cpu_defense_call(&match_state.rules, &def_plays, roll);
                match_state.defensive_st_call = DefensiveStCall::BaseDefense;
            }
        }
    }

    huddle_break.pending_break_from_huddle = true;
    // Preserve CPU offense's already-announced 4th-down call (e.g. Punt/FG) when user is on Defense!
    if user_on_offense {
        cpu_coord.play_called_for_snap = false;
    }
    next_phase.set(PlayPhase::PreSnap);
    for _ in reader.read() {}
}
