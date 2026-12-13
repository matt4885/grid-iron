use bevy::prelude::*;

use crate::audio::AudioEngine;
use crate::gamepad::GamepadFrameState;
use crate::settings::{GameSettings, SettingsMenuState, SettingsTab};

pub struct SettingsMenuUiPlugin;

impl Plugin for SettingsMenuUiPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SettingsModalRuntime>()
            .add_message::<SettingsActionMessage>()
            .add_systems(
                Update,
                (
                    handle_settings_modal_keyboard,
                    handle_settings_actions,
                    sync_settings_modal_lifecycle,
                    update_settings_modal_widgets,
                )
                    .chain()
                    .after(crate::settings::handle_global_settings_hotkeys),
            );
    }
}

#[derive(Resource, Default)]
struct SettingsModalRuntime {
    root: Option<Entity>,
    rendered_tab: Option<SettingsTab>,
}

#[derive(Component)]
pub struct SettingsModalRoot;

#[derive(Component, Clone, Copy)]
enum SettingsAction {
    SelectTab(SettingsTab),
    Close,
    ResetDefaults,
    // Audio
    ToggleMute,
    MasterVolDelta(f32),
    CrowdVolDelta(f32),
    SfxVolDelta(f32),
    WeatherVolDelta(f32),
    TestSound,
    // Display
    DisplayModePrev,
    DisplayModeNext,
    ToggleFullscreenQuick,
    ResolutionPrev,
    ResolutionNext,
    ToggleVsync,
    FovDelta(f32),
    ToggleShowFps,
    // Graphics
    PresetPrev,
    PresetNext,
    MsaaPrev,
    MsaaNext,
    ShadowsPrev,
    ShadowsNext,
    GrassPrev,
    GrassNext,
    ToggleBloom,
    WeatherFxPrev,
    WeatherFxNext,
    // Controls & HUD
    MouseSensDelta(f32),
    ToggleInvertY,
    GamepadSensDelta(f32),
    DefaultCamPrev,
    DefaultCamNext,
    ToggleHelmetVisor,
    TogglePlayArt,
}

#[derive(Message, Clone, Copy)]
struct SettingsActionMessage(SettingsAction);

#[derive(Component, Clone, Copy)]
enum SettingValueLabel {
    MasterVol,
    CrowdVol,
    SfxVol,
    WeatherVol,
    DisplayMode,
    Resolution,
    Fov,
    GraphicsPreset,
    Msaa,
    Shadows,
    Grass,
    WeatherFx,
    MouseSens,
    GamepadSens,
    DefaultCam,
    StatusFooter,
}

#[derive(Component, Clone, Copy)]
enum SettingBarFill {
    MasterVol,
    CrowdVol,
    SfxVol,
    WeatherVol,
    Fov,
    MouseSens,
    GamepadSens,
}

#[derive(Component, Clone, Copy)]
enum SettingTogglePill {
    Mute,
    Vsync,
    ShowFps,
    Bloom,
    InvertY,
    HelmetVisor,
    PlayArt,
}

#[derive(Component, Clone, Copy)]
struct SettingToggleText(SettingTogglePill);

fn spawn_action_btn(
    commands: &mut Commands,
    label: &str,
    action: SettingsAction,
    base: Color,
    hover: Color,
    min_width: Option<f32>,
    font_size: f32,
) -> Entity {
    let mut node = Node {
        padding: UiRect::axes(px(12.0), px(7.0)),
        border: UiRect::all(px(1.5)),
        border_radius: BorderRadius::all(px(5.0)),
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        ..default()
    };
    if let Some(w) = min_width {
        node.min_width = px(w);
    }

    commands
        .spawn((
            action,
            node,
            BackgroundColor(base),
            BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.22)),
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
            move |_click: On<PointerClick>, mut writer: MessageWriter<SettingsActionMessage>| {
                writer.write(SettingsActionMessage(action));
            },
        )
        .id()
}

fn spawn_row_shell(commands: &mut Commands, title: &str, subtitle: &str) -> (Entity, Entity) {
    let row = commands
        .spawn((
            Node {
                width: percent(100.0),
                padding: UiRect::axes(px(14.0), px(10.0)),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                column_gap: px(12.0),
                border_radius: BorderRadius::all(px(6.0)),
                border: UiRect::all(px(1.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.08, 0.12, 0.20, 0.92)),
            BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.08)),
        ))
        .id();

    let label_col = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(2.0),
                flex_shrink: 1.0,
                ..default()
            },
            children![
                (
                    Text::new(title),
                    TextFont {
                        font_size: FontSize::Px(14.0),
                        ..default()
                    },
                    TextColor(Color::WHITE),
                ),
                (
                    Text::new(subtitle),
                    TextFont {
                        font_size: FontSize::Px(11.5),
                        ..default()
                    },
                    TextColor(Color::srgb(0.66, 0.74, 0.86)),
                ),
            ],
        ))
        .id();

    let controls = commands
        .spawn(Node {
            align_items: AlignItems::Center,
            column_gap: px(8.0),
            flex_shrink: 0.0,
            ..default()
        })
        .id();

    commands.entity(row).add_children(&[label_col, controls]);
    (row, controls)
}

fn spawn_slider_row(
    commands: &mut Commands,
    title: &str,
    subtitle: &str,
    dec_action: SettingsAction,
    inc_action: SettingsAction,
    fill_tag: SettingBarFill,
    label_tag: SettingValueLabel,
) -> Entity {
    let (row, controls) = spawn_row_shell(commands, title, subtitle);

    let dec_btn = spawn_action_btn(
        commands,
        "-",
        dec_action,
        Color::srgb(0.16, 0.24, 0.38),
        Color::srgb(0.24, 0.36, 0.56),
        Some(34.0),
        15.0,
    );

    let track = commands
        .spawn((
            Node {
                width: px(136.0),
                height: px(10.0),
                border_radius: BorderRadius::all(px(5.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.14)),
        ))
        .id();
    let fill = commands
        .spawn((
            fill_tag,
            Node {
                width: percent(50.0),
                height: percent(100.0),
                border_radius: BorderRadius::all(px(5.0)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.97, 0.79, 0.19)),
        ))
        .id();
    commands.entity(track).add_child(fill);

    let inc_btn = spawn_action_btn(
        commands,
        "+",
        inc_action,
        Color::srgb(0.16, 0.24, 0.38),
        Color::srgb(0.24, 0.36, 0.56),
        Some(34.0),
        15.0,
    );

    let readout = commands
        .spawn((
            Node {
                min_width: px(58.0),
                justify_content: JustifyContent::End,
                ..default()
            },
            children![(
                label_tag,
                Text::new("100%"),
                TextFont {
                    font_size: FontSize::Px(13.5),
                    ..default()
                },
                TextColor(Color::srgb(0.99, 0.85, 0.28)),
            )],
        ))
        .id();

    commands
        .entity(controls)
        .add_children(&[dec_btn, track, inc_btn, readout]);
    row
}

fn spawn_cycle_row(
    commands: &mut Commands,
    title: &str,
    subtitle: &str,
    prev_action: SettingsAction,
    next_action: SettingsAction,
    label_tag: SettingValueLabel,
) -> Entity {
    let (row, controls) = spawn_row_shell(commands, title, subtitle);

    let prev_btn = spawn_action_btn(
        commands,
        "<",
        prev_action,
        Color::srgb(0.16, 0.24, 0.38),
        Color::srgb(0.24, 0.36, 0.56),
        Some(34.0),
        14.0,
    );
    let badge = commands
        .spawn((
            Node {
                width: px(188.0),
                padding: UiRect::axes(px(10.0), px(7.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border_radius: BorderRadius::all(px(5.0)),
                border: UiRect::all(px(1.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.07, 0.12, 0.95)),
            BorderColor::all(Color::srgba(0.97, 0.79, 0.19, 0.35)),
            children![(
                label_tag,
                Text::new("VALUE"),
                TextFont {
                    font_size: FontSize::Px(13.0),
                    ..default()
                },
                TextColor(Color::srgb(0.96, 0.98, 1.0)),
            )],
        ))
        .id();
    let next_btn = spawn_action_btn(
        commands,
        ">",
        next_action,
        Color::srgb(0.16, 0.24, 0.38),
        Color::srgb(0.24, 0.36, 0.56),
        Some(34.0),
        14.0,
    );

    commands
        .entity(controls)
        .add_children(&[prev_btn, badge, next_btn]);
    row
}

fn spawn_toggle_row(
    commands: &mut Commands,
    title: &str,
    subtitle: &str,
    action: SettingsAction,
    pill_tag: SettingTogglePill,
) -> Entity {
    let (row, controls) = spawn_row_shell(commands, title, subtitle);

    let pill = commands
        .spawn((
            action,
            pill_tag,
            Node {
                width: px(124.0),
                padding: UiRect::axes(px(14.0), px(7.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border_radius: BorderRadius::all(px(5.0)),
                border: UiRect::all(px(1.5)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.14, 0.44, 0.24)),
            BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.25)),
            children![(
                SettingToggleText(pill_tag),
                Text::new("ON"),
                TextFont {
                    font_size: FontSize::Px(13.0),
                    ..default()
                },
                TextColor(Color::WHITE),
                Pickable::IGNORE,
            )],
        ))
        .observe(
            move |_click: On<PointerClick>, mut writer: MessageWriter<SettingsActionMessage>| {
                writer.write(SettingsActionMessage(action));
            },
        )
        .id();

    commands.entity(controls).add_child(pill);
    row
}

fn spawn_settings_modal(commands: &mut Commands, active_tab: SettingsTab) -> Entity {
    let root = commands
        .spawn((
            SettingsModalRoot,
            GlobalZIndex(45),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100.0),
                height: percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                padding: UiRect::all(px(16.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.01, 0.03, 0.06, 0.84)),
        ))
        .id();

    let card = commands
        .spawn((
            Node {
                width: px(760.0),
                max_width: percent(96.0),
                max_height: percent(94.0),
                padding: UiRect::all(px(18.0)),
                flex_direction: FlexDirection::Column,
                row_gap: px(12.0),
                border: UiRect::all(px(2.0)),
                border_radius: BorderRadius::all(px(10.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.07, 0.13, 0.98)),
            BorderColor::all(Color::srgb(0.97, 0.79, 0.19)),
            BoxShadow::new(
                Color::srgba(0.0, 0.0, 0.0, 0.75),
                px(0.0),
                px(10.0),
                px(0.0),
                px(24.0),
            ),
        ))
        .id();
    commands.entity(root).add_child(card);

    // Header bar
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
            BackgroundColor(Color::srgb(0.08, 0.13, 0.23)),
            children![
                (
                    Text::new("SETTINGS  //  PREFERENCES"),
                    TextFont {
                        font_size: FontSize::Px(20.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.99, 0.84, 0.24)),
                ),
                (
                    Text::new("[Q/E] TABS  •  [F11 / ALT+ENTER] FULLSCREEN  •  [ESC] CLOSE"),
                    TextFont {
                        font_size: FontSize::Px(11.5),
                        ..default()
                    },
                    TextColor(Color::srgb(0.75, 0.84, 0.94)),
                ),
            ],
        ))
        .id();
    commands.entity(card).add_child(header);

    // Tab strip
    let tab_row = commands
        .spawn(Node {
            width: percent(100.0),
            column_gap: px(8.0),
            justify_content: JustifyContent::SpaceBetween,
            ..default()
        })
        .id();
    for tab in SettingsTab::ALL {
        let is_active = tab == active_tab;
        let base = if is_active {
            Color::srgb(0.16, 0.36, 0.64)
        } else {
            Color::srgb(0.09, 0.14, 0.22)
        };
        let hover = if is_active {
            Color::srgb(0.20, 0.42, 0.74)
        } else {
            Color::srgb(0.15, 0.23, 0.36)
        };
        let border = if is_active {
            Color::srgb(0.98, 0.82, 0.22)
        } else {
            Color::srgba(1.0, 1.0, 1.0, 0.16)
        };
        let tab_btn = commands
            .spawn((
                SettingsAction::SelectTab(tab),
                Node {
                    flex_grow: 1.0,
                    padding: UiRect::axes(px(12.0), px(9.0)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    border: UiRect::all(px(1.5)),
                    border_radius: BorderRadius::all(px(6.0)),
                    ..default()
                },
                BackgroundColor(base),
                BorderColor::all(border),
                children![(
                    Text::new(tab.label()),
                    TextFont {
                        font_size: FontSize::Px(13.5),
                        ..default()
                    },
                    TextColor(if is_active {
                        Color::srgb(1.0, 0.92, 0.42)
                    } else {
                        Color::srgb(0.84, 0.90, 0.96)
                    }),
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
                      mut writer: MessageWriter<SettingsActionMessage>| {
                    writer.write(SettingsActionMessage(SettingsAction::SelectTab(tab)));
                },
            )
            .id();
        commands.entity(tab_row).add_child(tab_btn);
    }
    commands.entity(card).add_child(tab_row);

    // Body rows for the selected tab
    let body = commands
        .spawn(Node {
            width: percent(100.0),
            flex_direction: FlexDirection::Column,
            row_gap: px(8.0),
            ..default()
        })
        .id();
    commands.entity(card).add_child(body);

    match active_tab {
        SettingsTab::Audio => {
            let r_mute = spawn_toggle_row(
                commands,
                "Audio Output",
                "Mute or unmute all stadium audio ([F8] hotkey)",
                SettingsAction::ToggleMute,
                SettingTogglePill::Mute,
            );
            let r_master = spawn_slider_row(
                commands,
                "Master Volume",
                "Overall stadium output gain across all channels",
                SettingsAction::MasterVolDelta(-0.05),
                SettingsAction::MasterVolDelta(0.05),
                SettingBarFill::MasterVol,
                SettingValueLabel::MasterVol,
            );
            let r_crowd = spawn_slider_row(
                commands,
                "Stadium Crowd",
                "Ambient crowd murmur and big-play cheers",
                SettingsAction::CrowdVolDelta(-0.05),
                SettingsAction::CrowdVolDelta(0.05),
                SettingBarFill::CrowdVol,
                SettingValueLabel::CrowdVol,
            );
            let r_sfx = spawn_slider_row(
                commands,
                "On-Field SFX",
                "Referee whistle, pad hits, kicks, and pass throws",
                SettingsAction::SfxVolDelta(-0.05),
                SettingsAction::SfxVolDelta(0.05),
                SettingBarFill::SfxVol,
                SettingValueLabel::SfxVol,
            );
            let r_weather = spawn_slider_row(
                commands,
                "Weather & Ambience",
                "Rain patter, stadium wind, snow howl, and thunder",
                SettingsAction::WeatherVolDelta(-0.05),
                SettingsAction::WeatherVolDelta(0.05),
                SettingBarFill::WeatherVol,
                SettingValueLabel::WeatherVol,
            );

            let (r_test, test_controls) = spawn_row_shell(
                commands,
                "Audio Preview",
                "Play a quick referee whistle chirp at the current volume",
            );
            let test_btn = spawn_action_btn(
                commands,
                "TEST WHISTLE",
                SettingsAction::TestSound,
                Color::srgb(0.16, 0.36, 0.62),
                Color::srgb(0.24, 0.48, 0.78),
                Some(140.0),
                13.0,
            );
            commands.entity(test_controls).add_child(test_btn);

            commands
                .entity(body)
                .add_children(&[r_mute, r_master, r_crowd, r_sfx, r_weather, r_test]);
        }
        SettingsTab::Display => {
            let r_mode = spawn_cycle_row(
                commands,
                "Display Mode",
                "Windowed, Borderless Fullscreen, or Exclusive Fullscreen",
                SettingsAction::DisplayModePrev,
                SettingsAction::DisplayModeNext,
                SettingValueLabel::DisplayMode,
            );

            let (r_fs_quick, fs_controls) = spawn_row_shell(
                commands,
                "Fullscreen Quick Toggle",
                "Instantly switch between Windowed and Borderless Fullscreen ([F11] / [Alt+Enter])",
            );
            let fs_btn = spawn_action_btn(
                commands,
                "TOGGLE FULLSCREEN",
                SettingsAction::ToggleFullscreenQuick,
                Color::srgb(0.16, 0.36, 0.62),
                Color::srgb(0.24, 0.48, 0.78),
                Some(188.0),
                13.0,
            );
            commands.entity(fs_controls).add_child(fs_btn);

            let r_res = spawn_cycle_row(
                commands,
                "Window Resolution",
                "Applies when running in Windowed mode",
                SettingsAction::ResolutionPrev,
                SettingsAction::ResolutionNext,
                SettingValueLabel::Resolution,
            );
            let r_vsync = spawn_toggle_row(
                commands,
                "VSync",
                "Synchronize frame presentation to monitor refresh rate",
                SettingsAction::ToggleVsync,
                SettingTogglePill::Vsync,
            );
            let r_fov = spawn_slider_row(
                commands,
                "Field of View (FOV)",
                "Base vertical camera angle (scales 3rd-Person, 1st-Person, and Coach Cam)",
                SettingsAction::FovDelta(-5.0),
                SettingsAction::FovDelta(5.0),
                SettingBarFill::Fov,
                SettingValueLabel::Fov,
            );
            let r_fps = spawn_toggle_row(
                commands,
                "Show FPS Counter",
                "Display live framerate and frame-time readout in top-right corner",
                SettingsAction::ToggleShowFps,
                SettingTogglePill::ShowFps,
            );
            commands
                .entity(body)
                .add_children(&[r_mode, r_fs_quick, r_res, r_vsync, r_fov, r_fps]);
        }
        SettingsTab::Graphics => {
            let r_preset = spawn_cycle_row(
                commands,
                "Graphics Quality Preset",
                "Quickly configure MSAA, shadows, 3D grass, bloom, and weather effects",
                SettingsAction::PresetPrev,
                SettingsAction::PresetNext,
                SettingValueLabel::GraphicsPreset,
            );
            let r_msaa = spawn_cycle_row(
                commands,
                "Anti-Aliasing (MSAA)",
                "Smooths jagged edges on helmets, yard lines, and stadium architecture",
                SettingsAction::MsaaPrev,
                SettingsAction::MsaaNext,
                SettingValueLabel::Msaa,
            );
            let r_shadows = spawn_cycle_row(
                commands,
                "Stadium Shadows",
                "Directional sun cascade shadow maps (Off saves GPU in open-air stadiums)",
                SettingsAction::ShadowsPrev,
                SettingsAction::ShadowsNext,
                SettingValueLabel::Shadows,
            );
            let r_grass = spawn_cycle_row(
                commands,
                "3D Volumetric Grass",
                "Shell-textured grass blade density and draw distance",
                SettingsAction::GrassPrev,
                SettingsAction::GrassNext,
                SettingValueLabel::Grass,
            );
            let r_bloom = spawn_toggle_row(
                commands,
                "HDR Bloom",
                "Soft glow on stadium floodlights, night games, and lightning",
                SettingsAction::ToggleBloom,
                SettingTogglePill::Bloom,
            );
            let r_weather_fx = spawn_cycle_row(
                commands,
                "Weather Particle Density",
                "Controls 3D rain streak and falling snow crystal counts",
                SettingsAction::WeatherFxPrev,
                SettingsAction::WeatherFxNext,
                SettingValueLabel::WeatherFx,
            );
            commands
                .entity(body)
                .add_children(&[r_preset, r_msaa, r_shadows, r_grass, r_bloom, r_weather_fx]);
        }
        SettingsTab::Controls => {
            let r_msens = spawn_slider_row(
                commands,
                "Mouse Look Sensitivity",
                "Camera look speed for 3rd-Person and 1st-Person aiming",
                SettingsAction::MouseSensDelta(-0.1),
                SettingsAction::MouseSensDelta(0.1),
                SettingBarFill::MouseSens,
                SettingValueLabel::MouseSens,
            );
            let r_invert = spawn_toggle_row(
                commands,
                "Invert Vertical Look (Y-Axis)",
                "Reverses up/down pitch for mouse and gamepad right-stick",
                SettingsAction::ToggleInvertY,
                SettingTogglePill::InvertY,
            );
            let r_gsens = spawn_slider_row(
                commands,
                "Gamepad Look Sensitivity",
                "Right-stick camera turn rate",
                SettingsAction::GamepadSensDelta(-0.1),
                SettingsAction::GamepadSensDelta(0.1),
                SettingBarFill::GamepadSens,
                SettingValueLabel::GamepadSens,
            );
            let r_cam = spawn_cycle_row(
                commands,
                "Preferred Camera Mode",
                "Default camera angle on kickoff and live switching ([C] in-game)",
                SettingsAction::DefaultCamPrev,
                SettingsAction::DefaultCamNext,
                SettingValueLabel::DefaultCam,
            );
            let r_visor = spawn_toggle_row(
                commands,
                "First-Person Helmet Visor",
                "Show peripheral helmet interior and facemask frame in 1st-Person",
                SettingsAction::ToggleHelmetVisor,
                SettingTogglePill::HelmetVisor,
            );
            let r_playart = spawn_toggle_row(
                commands,
                "Pre-Snap On-Field Play Art",
                "Draw route arrows and coverage zones on the turf before the snap",
                SettingsAction::TogglePlayArt,
                SettingTogglePill::PlayArt,
            );
            commands
                .entity(body)
                .add_children(&[r_msens, r_invert, r_gsens, r_cam, r_visor, r_playart]);
        }
    }

    // Footer bar
    let footer = commands
        .spawn(Node {
            width: percent(100.0),
            padding: UiRect::top(px(4.0)),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(10.0),
            ..default()
        })
        .id();

    let status_lbl = commands
        .spawn((
            SettingValueLabel::StatusFooter,
            Text::new("CHANGES AUTO-SAVE TO CONFIG"),
            TextFont {
                font_size: FontSize::Px(12.0),
                ..default()
            },
            TextColor(Color::srgb(0.68, 0.78, 0.90)),
        ))
        .id();

    let footer_btns = commands
        .spawn(Node {
            column_gap: px(10.0),
            align_items: AlignItems::Center,
            ..default()
        })
        .id();
    let reset_btn = spawn_action_btn(
        commands,
        "RESET DEFAULTS",
        SettingsAction::ResetDefaults,
        Color::srgb(0.42, 0.22, 0.16),
        Color::srgb(0.58, 0.30, 0.22),
        Some(142.0),
        13.0,
    );
    let done_btn = spawn_action_btn(
        commands,
        "DONE [ESC]",
        SettingsAction::Close,
        Color::srgb(0.14, 0.50, 0.24),
        Color::srgb(0.20, 0.66, 0.33),
        Some(132.0),
        13.5,
    );
    commands
        .entity(footer_btns)
        .add_children(&[reset_btn, done_btn]);
    commands
        .entity(footer)
        .add_children(&[status_lbl, footer_btns]);
    commands.entity(card).add_child(footer);

    root
}

fn handle_settings_modal_keyboard(
    keys: Res<ButtonInput<KeyCode>>,
    gp: Res<GamepadFrameState>,
    mut menu: ResMut<SettingsMenuState>,
    settings: Res<GameSettings>,
) {
    if !menu.open {
        return;
    }

    if keys.just_pressed(KeyCode::Escape) || gp.east_just_pressed {
        menu.close();
        let _ = settings.save_to_disk();
        return;
    }

    if keys.just_pressed(KeyCode::KeyQ) || gp.lb_just_pressed {
        menu.active_tab = menu.active_tab.prev();
    } else if keys.just_pressed(KeyCode::KeyE) || gp.rb_just_pressed {
        menu.active_tab = menu.active_tab.next();
    } else if keys.just_pressed(KeyCode::Digit1) {
        menu.active_tab = SettingsTab::Audio;
    } else if keys.just_pressed(KeyCode::Digit2) {
        menu.active_tab = SettingsTab::Display;
    } else if keys.just_pressed(KeyCode::Digit3) {
        menu.active_tab = SettingsTab::Graphics;
    } else if keys.just_pressed(KeyCode::Digit4) {
        menu.active_tab = SettingsTab::Controls;
    }
}

fn handle_settings_actions(
    mut reader: MessageReader<SettingsActionMessage>,
    mut settings: ResMut<GameSettings>,
    mut menu: ResMut<SettingsMenuState>,
    mut audio: Option<ResMut<AudioEngine>>,
) {
    for SettingsActionMessage(act) in reader.read().copied() {
        match act {
            SettingsAction::SelectTab(tab) => {
                menu.active_tab = tab;
            }
            SettingsAction::Close => {
                menu.close();
                let _ = settings.save_to_disk();
            }
            SettingsAction::ResetDefaults => {
                *settings = GameSettings::default();
                menu.show_status("DEFAULTS RESTORED");
            }
            SettingsAction::ToggleMute => {
                settings.muted = !settings.muted;
                menu.show_status(if settings.muted {
                    "AUDIO MUTED"
                } else {
                    "AUDIO UNMUTED"
                });
            }
            SettingsAction::MasterVolDelta(d) => {
                settings.master_volume = ((settings.master_volume + d) * 20.0).round() / 20.0;
                settings.master_volume = settings.master_volume.clamp(0.0, 1.0);
                if settings.master_volume > 0.0 && settings.muted {
                    settings.muted = false;
                }
            }
            SettingsAction::CrowdVolDelta(d) => {
                settings.crowd_volume = ((settings.crowd_volume + d) * 20.0).round() / 20.0;
                settings.crowd_volume = settings.crowd_volume.clamp(0.0, 1.0);
            }
            SettingsAction::SfxVolDelta(d) => {
                settings.sfx_volume = ((settings.sfx_volume + d) * 20.0).round() / 20.0;
                settings.sfx_volume = settings.sfx_volume.clamp(0.0, 1.0);
            }
            SettingsAction::WeatherVolDelta(d) => {
                settings.weather_volume = ((settings.weather_volume + d) * 20.0).round() / 20.0;
                settings.weather_volume = settings.weather_volume.clamp(0.0, 1.0);
            }
            SettingsAction::TestSound => {
                if let Some(ref mut aud) = audio {
                    aud.set_muted(settings.muted);
                    aud.set_master_volume(settings.master_volume);
                    aud.set_channel_volumes(
                        settings.crowd_volume,
                        settings.sfx_volume,
                        settings.weather_volume,
                    );
                    aud.play_test_whistle();
                }
                menu.show_status(if settings.muted {
                    "AUDIO IS MUTED — UNMUTE TO HEAR PREVIEW"
                } else {
                    "PLAYING REFEREE WHISTLE PREVIEW"
                });
            }
            SettingsAction::DisplayModePrev => {
                settings.display_mode = settings.display_mode.prev();
                menu.show_status(format!("DISPLAY: {}", settings.display_mode.label()));
            }
            SettingsAction::DisplayModeNext => {
                settings.display_mode = settings.display_mode.next();
                menu.show_status(format!("DISPLAY: {}", settings.display_mode.label()));
            }
            SettingsAction::ToggleFullscreenQuick => {
                settings.toggle_fullscreen();
                menu.show_status(format!("DISPLAY: {}", settings.display_mode.label()));
            }
            SettingsAction::ResolutionPrev => {
                settings.resolution = settings.resolution.prev();
                menu.show_status(format!("RESOLUTION: {}", settings.resolution.label()));
            }
            SettingsAction::ResolutionNext => {
                settings.resolution = settings.resolution.next();
                menu.show_status(format!("RESOLUTION: {}", settings.resolution.label()));
            }
            SettingsAction::ToggleVsync => {
                settings.vsync = settings.vsync.toggle();
                menu.show_status(format!("VSYNC: {}", settings.vsync.label()));
            }
            SettingsAction::FovDelta(d) => {
                settings.fov_deg = (settings.fov_deg + d).round().clamp(55.0, 90.0);
            }
            SettingsAction::ToggleShowFps => {
                settings.show_fps = !settings.show_fps;
            }
            SettingsAction::PresetPrev => {
                let p = settings.graphics_preset.prev_selectable();
                settings.apply_graphics_preset(p);
                menu.show_status(format!("GRAPHICS PRESET: {}", p.label()));
            }
            SettingsAction::PresetNext => {
                let p = settings.graphics_preset.next_selectable();
                settings.apply_graphics_preset(p);
                menu.show_status(format!("GRAPHICS PRESET: {}", p.label()));
            }
            SettingsAction::MsaaPrev => {
                settings.msaa = settings.msaa.prev();
                settings.sync_graphics_preset();
            }
            SettingsAction::MsaaNext => {
                settings.msaa = settings.msaa.next();
                settings.sync_graphics_preset();
            }
            SettingsAction::ShadowsPrev => {
                settings.shadows = settings.shadows.prev();
                settings.sync_graphics_preset();
            }
            SettingsAction::ShadowsNext => {
                settings.shadows = settings.shadows.next();
                settings.sync_graphics_preset();
            }
            SettingsAction::GrassPrev => {
                settings.grass = settings.grass.prev();
                settings.sync_graphics_preset();
            }
            SettingsAction::GrassNext => {
                settings.grass = settings.grass.next();
                settings.sync_graphics_preset();
            }
            SettingsAction::ToggleBloom => {
                settings.bloom = !settings.bloom;
                settings.sync_graphics_preset();
            }
            SettingsAction::WeatherFxPrev => {
                settings.weather_effects = settings.weather_effects.prev();
                settings.sync_graphics_preset();
            }
            SettingsAction::WeatherFxNext => {
                settings.weather_effects = settings.weather_effects.next();
                settings.sync_graphics_preset();
            }
            SettingsAction::MouseSensDelta(d) => {
                settings.mouse_sensitivity =
                    ((settings.mouse_sensitivity + d) * 10.0).round() / 10.0;
                settings.mouse_sensitivity = settings.mouse_sensitivity.clamp(0.4, 2.0);
            }
            SettingsAction::ToggleInvertY => {
                settings.invert_mouse_y = !settings.invert_mouse_y;
            }
            SettingsAction::GamepadSensDelta(d) => {
                settings.gamepad_sensitivity =
                    ((settings.gamepad_sensitivity + d) * 10.0).round() / 10.0;
                settings.gamepad_sensitivity = settings.gamepad_sensitivity.clamp(0.4, 2.0);
            }
            SettingsAction::DefaultCamPrev => {
                settings.default_camera = settings.default_camera.prev();
            }
            SettingsAction::DefaultCamNext => {
                settings.default_camera = settings.default_camera.next();
            }
            SettingsAction::ToggleHelmetVisor => {
                settings.show_helmet_visor = !settings.show_helmet_visor;
            }
            SettingsAction::TogglePlayArt => {
                settings.show_play_art = !settings.show_play_art;
            }
        }
    }
}

fn sync_settings_modal_lifecycle(
    mut commands: Commands,
    menu: Res<SettingsMenuState>,
    mut runtime: ResMut<SettingsModalRuntime>,
) {
    if !menu.open {
        if let Some(root) = runtime.root.take() {
            commands.entity(root).despawn();
        }
        runtime.rendered_tab = None;
        return;
    }

    if runtime.root.is_none() || runtime.rendered_tab != Some(menu.active_tab) {
        if let Some(old) = runtime.root.take() {
            commands.entity(old).despawn();
        }
        let root = spawn_settings_modal(&mut commands, menu.active_tab);
        runtime.root = Some(root);
        runtime.rendered_tab = Some(menu.active_tab);
    }
}

fn update_settings_modal_widgets(
    menu: Res<SettingsMenuState>,
    settings: Res<GameSettings>,
    mut labels: Query<(&SettingValueLabel, &mut Text), Without<SettingToggleText>>,
    mut fills: Query<(&SettingBarFill, &mut Node)>,
    mut pills: Query<(&SettingTogglePill, &mut BackgroundColor)>,
    mut pill_texts: Query<(&SettingToggleText, &mut Text), Without<SettingValueLabel>>,
) {
    if !menu.open {
        return;
    }

    for (tag, mut text) in &mut labels {
        let desired = match tag {
            SettingValueLabel::MasterVol => {
                format!("{}%", (settings.master_volume * 100.0).round() as u32)
            }
            SettingValueLabel::CrowdVol => {
                format!("{}%", (settings.crowd_volume * 100.0).round() as u32)
            }
            SettingValueLabel::SfxVol => {
                format!("{}%", (settings.sfx_volume * 100.0).round() as u32)
            }
            SettingValueLabel::WeatherVol => {
                format!("{}%", (settings.weather_volume * 100.0).round() as u32)
            }
            SettingValueLabel::DisplayMode => settings.display_mode.label().to_string(),
            SettingValueLabel::Resolution => settings.resolution.label().to_string(),
            SettingValueLabel::Fov => format!("{}°", settings.fov_deg.round() as u32),
            SettingValueLabel::GraphicsPreset => settings.graphics_preset.label().to_string(),
            SettingValueLabel::Msaa => settings.msaa.label().to_string(),
            SettingValueLabel::Shadows => settings.shadows.label().to_string(),
            SettingValueLabel::Grass => settings.grass.label().to_string(),
            SettingValueLabel::WeatherFx => settings.weather_effects.label().to_string(),
            SettingValueLabel::MouseSens => format!("{:.1}x", settings.mouse_sensitivity),
            SettingValueLabel::GamepadSens => format!("{:.1}x", settings.gamepad_sensitivity),
            SettingValueLabel::DefaultCam => settings.default_camera.label().to_string(),
            SettingValueLabel::StatusFooter => {
                if !menu.status_text.is_empty() {
                    menu.status_text.clone()
                } else {
                    "CHANGES AUTO-SAVE TO CONFIG".to_string()
                }
            }
        };
        if **text != desired {
            **text = desired;
        }
    }

    for (tag, mut node) in &mut fills {
        let pct = match tag {
            SettingBarFill::MasterVol => settings.master_volume * 100.0,
            SettingBarFill::CrowdVol => settings.crowd_volume * 100.0,
            SettingBarFill::SfxVol => settings.sfx_volume * 100.0,
            SettingBarFill::WeatherVol => settings.weather_volume * 100.0,
            SettingBarFill::Fov => ((settings.fov_deg - 55.0) / 35.0) * 100.0,
            SettingBarFill::MouseSens => ((settings.mouse_sensitivity - 0.4) / 1.6) * 100.0,
            SettingBarFill::GamepadSens => ((settings.gamepad_sensitivity - 0.4) / 1.6) * 100.0,
        }
        .clamp(0.0, 100.0);
        node.width = percent(pct);
    }

    let toggle_state = |tag: SettingTogglePill| -> (bool, &'static str, Color) {
        match tag {
            SettingTogglePill::Mute => {
                if settings.muted {
                    (false, "MUTED", Color::srgb(0.62, 0.16, 0.18))
                } else {
                    (true, "ACTIVE", Color::srgb(0.14, 0.48, 0.24))
                }
            }
            SettingTogglePill::Vsync => {
                let on = matches!(settings.vsync, crate::settings::VsyncMode::On);
                (
                    on,
                    settings.vsync.label(),
                    if on {
                        Color::srgb(0.14, 0.48, 0.24)
                    } else {
                        Color::srgb(0.24, 0.28, 0.36)
                    },
                )
            }
            SettingTogglePill::ShowFps => (
                settings.show_fps,
                if settings.show_fps { "ON" } else { "OFF" },
                if settings.show_fps {
                    Color::srgb(0.14, 0.48, 0.24)
                } else {
                    Color::srgb(0.24, 0.28, 0.36)
                },
            ),
            SettingTogglePill::Bloom => (
                settings.bloom,
                if settings.bloom { "ON" } else { "OFF" },
                if settings.bloom {
                    Color::srgb(0.14, 0.48, 0.24)
                } else {
                    Color::srgb(0.24, 0.28, 0.36)
                },
            ),
            SettingTogglePill::InvertY => (
                settings.invert_mouse_y,
                if settings.invert_mouse_y { "INVERTED" } else { "NORMAL" },
                if settings.invert_mouse_y {
                    Color::srgb(0.16, 0.38, 0.64)
                } else {
                    Color::srgb(0.24, 0.28, 0.36)
                },
            ),
            SettingTogglePill::HelmetVisor => (
                settings.show_helmet_visor,
                if settings.show_helmet_visor { "ON" } else { "OFF" },
                if settings.show_helmet_visor {
                    Color::srgb(0.14, 0.48, 0.24)
                } else {
                    Color::srgb(0.24, 0.28, 0.36)
                },
            ),
            SettingTogglePill::PlayArt => (
                settings.show_play_art,
                if settings.show_play_art { "ON" } else { "OFF" },
                if settings.show_play_art {
                    Color::srgb(0.14, 0.48, 0.24)
                } else {
                    Color::srgb(0.24, 0.28, 0.36)
                },
            ),
        }
    };

    for (pill, mut bg) in &mut pills {
        let (_, _, color) = toggle_state(*pill);
        bg.0 = color;
    }

    for (SettingToggleText(pill), mut txt) in &mut pill_texts {
        let (_, label, _) = toggle_state(*pill);
        if **txt != label {
            **txt = label.to_string();
        }
    }
}
