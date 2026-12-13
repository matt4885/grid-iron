use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::window::PrimaryWindow;
use gridiron_core::TeamSide;

use crate::camera::{CameraMode, CameraRig};
use crate::field::MatchState;
use crate::player::{ControlState, FootballPlayer, PlayPhase};
use crate::settings::GameSettings;

#[derive(Component)]
pub struct FirstPersonVisorRoot;

#[derive(Component)]
pub struct FirstPersonVisorImage;

#[derive(Component)]
pub struct FirstPersonBrowTrim;

#[derive(Component)]
pub struct FirstPersonFatigueEdge;

#[derive(Resource, Default)]
pub struct VisorAnimState {
    pub fatigue_alpha: f32,
    /// Quantized `(aspect * 100.0)` for which the visor texture was last generated,
    /// so resizing or running on 21:9 / 32:9 ultrawide seamlessly regenerates edge-to-edge!
    pub generated_aspect_x100: u32,
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Shortest distance from point `p` to line segment `a..b`, plus signed side for cylindrical shading.
#[inline]
fn dist_to_segment(p: Vec2, a: Vec2, b: Vec2) -> (f32, f32) {
    let ab = b - a;
    let ap = p - a;
    let len_sq = ab.length_squared().max(1e-6);
    let t = (ap.dot(ab) / len_sq).clamp(0.0, 1.0);
    let closest = a + ab * t;
    let diff = p - closest;
    let dist = diff.length();
    // Positive when point is "above" (smaller y in screen coords) the segment for top specular highlight
    let normal_up = Vec2::new(ab.y, -ab.x).normalize_or_zero();
    let signed = if normal_up.y < 0.0 {
        diff.dot(normal_up)
    } else {
        -diff.dot(normal_up)
    };
    (dist, signed)
}

/// Alpha-composites foreground `(r, g, b, a)` over background `(br, bg, bb, ba)`.
#[inline]
fn blend_over(dst: &mut [f32; 4], src: [f32; 4]) {
    let sa = src[3].clamp(0.0, 1.0);
    if sa <= 0.0001 {
        return;
    }
    let out_a = sa + dst[3] * (1.0 - sa);
    if out_a > 0.0001 {
        for c in 0..3 {
            dst[c] = (src[c] * sa + dst[c] * dst[3] * (1.0 - sa)) / out_a;
        }
    }
    dst[3] = out_a;
}

/// Generates a crisp aspect-aware RGBA football-helmet interior + tinted visor sheen + sleek
/// peripheral facemask bar texture matching any aspect ratio (16:9, 16:10, 21:9, 32:9, etc.)
/// while keeping the central field of view unobstructed.
pub fn create_helmet_visor_texture(images: &mut Assets<Image>, aspect: f32) -> Handle<Image> {
    let clamped_aspect = aspect.clamp(1.15, 3.80);
    let height: u32 = 360;
    let width: u32 = ((height as f32) * clamped_aspect).round().clamp(414.0, 1368.0) as u32;
    let aspect = width as f32 / height as f32;
    let mut pixels = vec![0u8; (width * height * 4) as usize];

    // Keep inner facemask proportions physically natural on ultrawide (21:9 / 32:9) while outer
    // struts and helmet cheek pads wrap cleanly to the true left/right viewport edges!
    let inner_strut_x = (0.47 * aspect).min(0.92);
    let sub_strut_x = (0.62 * aspect).min(1.24);
    let clip_x = (0.26 * aspect).min(0.46);

    for py in 0..height {
        // Screen-space normalized coordinates: u in [-1, 1] left->right, v in [-1, 1] top->bottom
        let v = ((py as f32 + 0.5) / height as f32) * 2.0 - 1.0;
        for px in 0..width {
            let u = ((px as f32 + 0.5) / width as f32) * 2.0 - 1.0;
            let p_aspect = Vec2::new(u * aspect, v);
            let mut col = [0.0_f32; 4];

            // 1. Soft athletic radial vignette spanning full viewport width (center ~70% crystal clear)
            let radial = ((u * 0.92).powi(2) + ((v + 0.04) * 1.02).powi(2)).sqrt();
            let vig = smoothstep(0.62, 1.26, radial);
            blend_over(&mut col, [0.02, 0.03, 0.05, vig * 0.52]);

            // 2. Subtle tinted optical visor rim sheen & stadium-light arc near the upper brow
            let brow_y = -0.84 + 0.14 * u * u;
            let brow_dist = v - brow_y; // > 0 is inside opening below brow
            if brow_dist > -0.02 && brow_dist < 0.28 {
                let band = (1.0 - smoothstep(0.0, 0.26, brow_dist.max(0.0)))
                    * smoothstep(-0.02, 0.03, brow_dist);
                let glint = (1.0 - (u * 0.95).abs()).clamp(0.0, 1.0).powf(1.5);
                let sheen_a = band * (0.045 + 0.075 * glint);
                blend_over(&mut col, [0.68, 0.84, 1.0, sheen_a]);
            }

            // 3. Curved helmet interior shell opening (brow pad at top + curved ear/cheek pads on edges)
            // Keep opening generous so passing reads & blitz detection stay unobstructed across 21:9!
            let cheek_x = 0.962 - 0.058 * ((v + 0.15).max(0.0)).powf(1.6) - 0.035 * (-v).max(0.0).powi(2);
            let side_depth = (u.abs() - cheek_x) * (aspect / 1.778).min(1.35);
            let top_depth = brow_y - v;
            let corner_depth = ((u / 0.96).abs().powf(4.4) + ((v - 0.02) / 0.94).abs().powf(4.4))
                .powf(1.0 / 4.4)
                - 1.0;

            let shell_signed = top_depth.max(side_depth).max(corner_depth * 0.40);
            let shell_mask = smoothstep(-0.028, 0.014, shell_signed);
            if shell_mask > 0.001 {
                // Subtle foam/shell inner rim highlight right along the lip
                let rim = smoothstep(-0.026, -0.004, shell_signed)
                    * (1.0 - smoothstep(-0.002, 0.022, shell_signed));
                let base_r = 0.04 + rim * 0.14;
                let base_g = 0.05 + rim * 0.16;
                let base_b = 0.07 + rim * 0.21;
                blend_over(&mut col, [base_r, base_g, base_b, shell_mask * 0.94]);
            }

            // 4. Sleek peripheral metallic facemask cage (bottom edge + lower corners ONLY!)
            //    a) Gently curved lower chin bar sweeping edge-to-edge across full viewport
            let chin_v = 0.905 - 0.080 * u * u;
            let d_chin = (v - chin_v).abs();
            let chin_signed = chin_v - v; // >0 above center of bar
            let chin_half_w = 0.025 + 0.007 * u * u;

            //    b) Left & right angled cheek-guard struts sweeping from outer viewport edges to chin bar
            let (d_strut_l, s_strut_l) = dist_to_segment(
                p_aspect,
                Vec2::new(-1.00 * aspect, 0.34),
                Vec2::new(-inner_strut_x, 0.89),
            );
            let (d_strut_r, s_strut_r) = dist_to_segment(
                p_aspect,
                Vec2::new(1.00 * aspect, 0.34),
                Vec2::new(inner_strut_x, 0.89),
            );

            //    c) Lower secondary cheek cross-bars framing far lower-left/right corners
            let (d_sub_l, s_sub_l) = dist_to_segment(
                p_aspect,
                Vec2::new(-1.01 * aspect, 0.62),
                Vec2::new(-sub_strut_x, 0.92),
            );
            let (d_sub_r, s_sub_r) = dist_to_segment(
                p_aspect,
                Vec2::new(1.01 * aspect, 0.62),
                Vec2::new(sub_strut_x, 0.92),
            );

            //    d) Two short vertical chin-bridge clips strictly BELOW the chin bar
            let (d_clip_l, s_clip_l) = dist_to_segment(
                p_aspect,
                Vec2::new(-clip_x, 0.90),
                Vec2::new(-clip_x * 0.93, 1.03),
            );
            let (d_clip_r, s_clip_r) = dist_to_segment(
                p_aspect,
                Vec2::new(clip_x, 0.90),
                Vec2::new(clip_x * 0.93, 1.03),
            );

            let bar_candidates = [
                (d_chin / chin_half_w, chin_signed / chin_half_w),
                (d_strut_l / 0.026, s_strut_l / 0.026),
                (d_strut_r / 0.026, s_strut_r / 0.026),
                (d_sub_l / 0.022, s_sub_l / 0.022),
                (d_sub_r / 0.022, s_sub_r / 0.022),
                (d_clip_l / 0.022, s_clip_l / 0.022),
                (d_clip_r / 0.022, s_clip_r / 0.022),
            ];

            let mut best_norm_d = f32::MAX;
            let mut best_shade = 0.0_f32;
            for (nd, shade) in bar_candidates {
                if nd < best_norm_d {
                    best_norm_d = nd;
                    best_shade = shade;
                }
            }

            // Soft drop-shadow behind bars + crisp brushed-gunmetal bar body with top highlight
            if best_norm_d < 1.85 {
                let shadow_a = (1.0 - smoothstep(0.9, 1.85, best_norm_d)) * 0.24;
                blend_over(&mut col, [0.01, 0.015, 0.025, shadow_a]);

                let bar_a = (1.0 - smoothstep(0.76, 1.12, best_norm_d)) * 0.80;
                if bar_a > 0.001 {
                    // Cylindrical shading: specular top edge catching stadium floodlights
                    let top_hl = smoothstep(0.05, 0.72, best_shade).powf(1.4);
                    let r = 0.13 + top_hl * 0.28;
                    let g = 0.15 + top_hl * 0.30;
                    let b = 0.19 + top_hl * 0.35;
                    blend_over(&mut col, [r, g, b, bar_a]);
                }
            }

            let idx = ((py * width + px) * 4) as usize;
            pixels[idx] = (col[0].clamp(0.0, 1.0) * 255.0) as u8;
            pixels[idx + 1] = (col[1].clamp(0.0, 1.0) * 255.0) as u8;
            pixels[idx + 2] = (col[2].clamp(0.0, 1.0) * 255.0) as u8;
            pixels[idx + 3] = (col[3].clamp(0.0, 1.0) * 255.0) as u8;
        }
    }

    let mut img = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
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

/// Spawns the full-screen First-Person Helmet Visor / Facemask vignette layer (hidden unless in 1st person).
pub fn spawn_first_person_visor(
    commands: &mut Commands,
    images: Option<&mut Assets<Image>>,
    initial_aspect: f32,
) -> Entity {
    let visor_handle = images.map(|imgs| create_helmet_visor_texture(imgs, initial_aspect));

    let root = commands
        .spawn((
            FirstPersonVisorRoot,
            GlobalZIndex(1),
            Node {
                position_type: PositionType::Absolute,
                left: px(0.0),
                top: px(0.0),
                right: px(0.0),
                bottom: px(0.0),
                width: percent(100.0),
                height: percent(100.0),
                ..default()
            },
            Pickable::IGNORE,
            Visibility::Hidden,
        ))
        .id();

    // Subtle fatigue/sprint inner border tint (only visible when player stamina drops low)
    let fatigue = commands
        .spawn((
            FirstPersonFatigueEdge,
            Node {
                position_type: PositionType::Absolute,
                left: px(0.0),
                top: px(0.0),
                right: px(0.0),
                bottom: px(0.0),
                width: percent(100.0),
                height: percent(100.0),
                border: UiRect::all(px(18.0)),
                ..default()
            },
            BorderColor::all(Color::srgba(0.03, 0.05, 0.09, 0.0)),
            Pickable::IGNORE,
        ))
        .id();
    commands.entity(root).add_child(fatigue);

    // Full-screen procedural helmet shell + visor sheen + peripheral facemask bar image
    if let Some(handle) = visor_handle {
        let img_node = commands
            .spawn((
                FirstPersonVisorImage,
                ImageNode {
                    image: handle,
                    image_mode: NodeImageMode::Stretch,
                    ..default()
                },
                Node {
                    position_type: PositionType::Absolute,
                    left: px(0.0),
                    top: px(0.0),
                    right: px(0.0),
                    bottom: px(0.0),
                    width: percent(100.0),
                    height: percent(100.0),
                    ..default()
                },
                Pickable::IGNORE,
            ))
            .id();
        commands.entity(root).add_child(img_node);
    }

    // Subtle team-colored painted helmet brow stripe along the very top 4px edge
    let brow_trim = commands
        .spawn((
            FirstPersonBrowTrim,
            Node {
                position_type: PositionType::Absolute,
                top: px(0.0),
                left: percent(30.0),
                width: percent(40.0),
                height: px(4.0),
                border_radius: BorderRadius::bottom(px(3.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.95, 0.78, 0.18, 0.72)),
            Pickable::IGNORE,
        ))
        .id();
    commands.entity(root).add_child(brow_trim);

    root
}

/// Shows and dynamically modulates the First-Person helmet visor vignette (aim focus, low stamina,
/// team color, and automatic aspect-ratio regeneration for 21:9 / ultrawide / resized windows).
pub fn update_first_person_visor(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    pause_state: Option<Res<State<crate::replay::GamePauseState>>>,
    settings: Option<Res<GameSettings>>,
    match_state: Res<MatchState>,
    rig: Res<CameraRig>,
    control: Res<ControlState>,
    mut anim: ResMut<VisorAnimState>,
    mut images: Option<ResMut<Assets<Image>>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    players: Query<&FootballPlayer>,
    mut visor_root: Query<&mut Visibility, With<FirstPersonVisorRoot>>,
    mut visor_img: Query<&mut ImageNode, With<FirstPersonVisorImage>>,
    mut brow_trim: Query<&mut BackgroundColor, With<FirstPersonBrowTrim>>,
    mut fatigue_edge: Query<&mut BorderColor, With<FirstPersonFatigueEdge>>,
) {
    // Regenerate the visor texture whenever the window aspect ratio changes (e.g., 16:9 -> 21:9 fullscreen!)
    if let Ok(win) = windows.single() {
        let w = win.width();
        let h = win.height();
        if w > 1.0 && h > 1.0 {
            let aspect = w / h;
            let aspect_x100 = (aspect * 100.0).round() as u32;
            if anim.generated_aspect_x100 != aspect_x100 {
                if let (Some(imgs), Ok(mut img_node)) =
                    (images.as_deref_mut(), visor_img.single_mut())
                {
                    img_node.image = create_helmet_visor_texture(imgs, aspect);
                    anim.generated_aspect_x100 = aspect_x100;
                }
            }
        }
    }
    let in_replay = pause_state
        .as_deref()
        .is_some_and(|ps| *ps.get() == crate::replay::GamePauseState::InstantReplay);
    let visor_enabled = settings.as_deref().is_none_or(|s| s.show_helmet_visor);
    let show = visor_enabled
        && !in_replay
        && !matches!(*phase.get(), PlayPhase::MatchSetup | PlayPhase::SeasonHub)
        && !matches!(
            match_state.rules.snap_kind,
            gridiron_core::SnapKind::Halftime | gridiron_core::SnapKind::GameOver
        )
        && rig.mode == CameraMode::FirstPerson
        && !control.ai_takes_over_controlled;

    if let Ok(mut vis) = visor_root.single_mut() {
        let desired = if show {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != desired {
            *vis = desired;
        }
    }

    if !show {
        anim.fatigue_alpha = 0.0;
        return;
    }

    let controlled_player = control.controlled.and_then(|e| players.get(e).ok());
    let stamina = controlled_player.map(|p| p.stamina).unwrap_or(1.0);
    let team = controlled_player
        .map(|p| p.team)
        .or(control.user_team)
        .unwrap_or(TeamSide::Home);

    // Subtle heartbeat-like darkening around the edges when stamina drops below 45%
    let target_fatigue = if stamina < 0.45 {
        let low = ((0.45 - stamina) / 0.45).clamp(0.0, 1.0);
        let pulse = 0.72 + 0.28 * (time.elapsed_secs() * 5.2).sin();
        low * 0.34 * pulse
    } else {
        0.0
    };
    anim.fatigue_alpha += (target_fatigue - anim.fatigue_alpha) * (time.delta_secs() * 6.0).min(1.0);

    if let Ok(mut border) = fatigue_edge.single_mut() {
        border.set_all(Color::srgba(0.02, 0.03, 0.06, anim.fatigue_alpha));
    }

    // Subtle visor focus tint when holding RMB Aim Zoom
    if let Ok(mut img) = visor_img.single_mut() {
        let alpha = if rig.aim_zoom { 0.88 } else { 0.97 };
        img.color = Color::srgba(1.0, 1.0, 1.0, alpha);
    }

    // Team helmet accent along the top brow (uses active PGFL franchise secondary color!)
    if let Ok(mut bg) = brow_trim.single_mut() {
        let sec = match_state.team(team).colors.secondary;
        bg.0 = Color::srgba(sec.0, sec.1, sec.2, 0.78);
    }
}
