use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::light::NotShadowCaster;
use bevy::math::Affine2;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use gridiron_core::*;

use crate::camera::{CameraRig, MainGameCamera};
use crate::settings::{GameSettings, GrassQuality};

/// Number of stacked volumetric shell layers (Rocket League / Viva Pinata shell texturing).
pub const GRASS_SHELL_COUNT: usize = 12;

/// Total physical height of manicured stadium grass blades (~4.4 cm).
pub const GRASS_TOTAL_HEIGHT_M: f32 = 0.044;

/// World-space size of one seamless `512x512` shell texture repeat (`1 px = 2.5 mm`).
pub const GRASS_SHELL_TILE_M: f32 = 1.28;

/// Camera XZ distance cutoffs for shell-layer LOD (prevents far-field alpha-mask shimmer!).
pub const GRASS_SHELL_FULL_DIST_M: f32 = 34.0;
pub const GRASS_SHELL_MID_DIST_M: f32 = 56.0;
/// Number of lower, thicker shells kept active in mid-field (`34m..56m`).
pub const GRASS_SHELL_MID_LAYERS: usize = 5;

/// Tracks a single stacked shell plane for distance-based shell-count LOD.
#[derive(Component)]
pub struct GrassShellLayer {
    pub center_xz: Vec2,
    pub layer_index: usize,
    pub is_visible: bool,
}

/// Shared handles to the 12-layer shell `StandardMaterial`s for each field surface so
/// stadium turf palettes, team endzone/midfield colors, and rain/snow weather stay 100% synced!
#[derive(Resource, Default)]
pub struct GrassBladeMaterials {
    pub light: Vec<Handle<StandardMaterial>>,
    pub dark: Vec<Handle<StandardMaterial>>,
    pub apron: Vec<Handle<StandardMaterial>>,
    pub home_ez: Vec<Handle<StandardMaterial>>,
    pub away_ez: Vec<Handle<StandardMaterial>>,
    pub white_paint: Vec<Handle<StandardMaterial>>,
}

/// Vertical ambient-occlusion shading factor from shadowed turf root (`frac ~ 0`) to sunlit blade tip (`frac = 1`).
#[inline]
pub fn shell_ao_multiplier(layer_idx: usize, is_painted_smooth: bool) -> f32 {
    let frac = (layer_idx + 1) as f32 / GRASS_SHELL_COUNT as f32;
    if is_painted_smooth {
        // Clean, uniform, freshly-painted stadium turf finish (end zones, white lines, crest)
        0.86 + frac * 0.18
    } else {
        // Rich root-to-tip depth on natural green playing turf so individual blades pop cleanly
        0.56 + frac.powf(0.85) * 0.58
    }
}

/// Deterministic fast hash in `[0.0, 1.0]`.
#[inline]
fn shell_hash(a: u32, b: u32, seed: u32) -> f32 {
    let mut h = a
        .wrapping_mul(374_761_393)
        .wrapping_add(b.wrapping_mul(668_265_263))
        .wrapping_add(seed.wrapping_mul(1_442_695_041));
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    (h & 0xFFFF) as f32 / 65535.0
}

/// Per-blade seed properties for the seamless `80x80` (`6,400` blades per `1.28m^2` = `~3,900 blades/m^2`)
/// manicured stadium turf shell volume.
struct ShellBladeSeed {
    cx: f32,
    cy: f32,
    max_h: f32,
    base_rx: f32,
    base_ry: f32,
    cos_a: f32,
    sin_a: f32,
    bend_x: f32,
    bend_y: f32,
    shade_r: f32,
    shade_g: f32,
    shade_b: f32,
}

fn generate_shell_blade_seeds(tex_size: u32) -> Vec<ShellBladeSeed> {
    let grid: u32 = 80;
    let cell = tex_size as f32 / grid as f32;
    let mut seeds = Vec::with_capacity((grid * grid) as usize);

    for gy in 0..grid {
        for gx in 0..grid {
            let id = gy * grid + gx;
            let jx = shell_hash(id, 1, 41);
            let jy = shell_hash(id, 2, 59);
            let cx = (gx as f32 + 0.10 + jx * 0.80) * cell;
            let cy = (gy as f32 + 0.10 + jy * 0.80) * cell;

            // Varied blade heights so higher shells thin naturally into crisp individual tips
            let h_roll = shell_hash(id, 3, 73);
            let max_h = 0.42 + h_roll.powf(0.85) * 0.62;

            // Slightly elliptical flat-blade cross-section (~1.4:1 aspect ratio), wide enough
            // at the root so consecutive 3.6mm shells overlap solidly with zero pancake gaps!
            let base_r = 2.45 + shell_hash(id, 4, 89) * 0.85;
            let base_rx = base_r * 1.18;
            let base_ry = base_r * 0.84;

            let angle = shell_hash(id, 5, 107) * std::f32::consts::TAU;
            let (sin_a, cos_a) = angle.sin_cos();

            // Gentle organic per-blade curve (~1.2..2.6 px from root to tip)
            let bend_mag = 1.0 + shell_hash(id, 6, 131) * 1.6;
            let bend_x = cos_a * bend_mag;
            let bend_y = sin_a * bend_mag;

            // Clean, subtle manicured turf shade variation (+-5% only — crisp, never noisy!)
            let val = 0.94 + shell_hash(id, 7, 151) * 0.12;
            let warm = (shell_hash(id, 8, 173) - 0.5) * 0.05;
            seeds.push(ShellBladeSeed {
                cx,
                cy,
                max_h,
                base_rx,
                base_ry,
                cos_a,
                sin_a,
                bend_x,
                bend_y,
                shade_r: val + warm,
                shade_g: val * 1.01,
                shade_b: val - warm * 0.5,
            });
        }
    }
    seeds
}

/// Generates the `GRASS_SHELL_COUNT` seamless `512x512` alpha-masked volumetric grass shell textures.
/// RGB channels are filled with clean neutral blade color even on transparent pixels so bilinear
/// filtering never bleeds dark halos around individual grass blades!
fn create_grass_shell_textures(images: &mut Assets<Image>) -> Vec<Handle<Image>> {
    let size: u32 = 512;
    let total = (size * size) as usize;
    let seeds = generate_shell_blade_seeds(size);
    let mut handles = Vec::with_capacity(GRASS_SHELL_COUNT);

    for layer in 0..GRASS_SHELL_COUNT {
        let h_norm = (layer + 1) as f32 / GRASS_SHELL_COUNT as f32;
        // Neutral bright default RGB prevents any black-halo bilinear bleed around alpha edges
        let mut rgba = vec![0u8; total * 4];
        for i in 0..total {
            let idx = i * 4;
            rgba[idx] = 242;
            rgba[idx + 1] = 248;
            rgba[idx + 2] = 236;
            rgba[idx + 3] = 0;
        }
        let mut best_cov = vec![0.0_f32; total];

        for b in &seeds {
            if h_norm > b.max_h {
                continue;
            }
            // Progress along this individual blade from root (0) to its own tip (1)
            let local_t = (h_norm / b.max_h).clamp(0.0, 1.0);
            // Smooth taper to a crisp pointed tip while keeping >= 1.15 px minimum for flicker-free masking
            let taper = (1.0 - local_t * 0.62).max(0.36);
            let rx = (b.base_rx * taper).max(1.15);
            let ry = (b.base_ry * taper).max(1.05);

            // Quadratic outward bend along the blade's orientation
            let bend_f = local_t * local_t;
            let px_c = b.cx + b.bend_x * bend_f;
            let py_c = b.cy + b.bend_y * bend_f;

            let bound = rx.max(ry).ceil() as i32 + 1;
            let x0 = px_c.floor() as i32 - bound;
            let x1 = px_c.floor() as i32 + bound;
            let y0 = py_c.floor() as i32 - bound;
            let y1 = py_c.floor() as i32 + bound;

            let inv_rx = 1.0 / rx;
            let inv_ry = 1.0 / ry;

            // Subtle tip highlight along each blade
            let tip_boost = 0.94 + local_t * 0.12;
            let r_u8 = (b.shade_r * tip_boost * 246.0).clamp(0.0, 255.0) as u8;
            let g_u8 = (b.shade_g * tip_boost * 252.0).clamp(0.0, 255.0) as u8;
            let b_u8 = (b.shade_b * tip_boost * 240.0).clamp(0.0, 255.0) as u8;

            for py in y0..=y1 {
                let dy = py as f32 + 0.5 - py_c;
                let wy = py.rem_euclid(size as i32) as u32;
                let row = (wy * size) as usize;
                for px in x0..=x1 {
                    let dx = px as f32 + 0.5 - px_c;
                    // Rotate into blade-local elliptical cross-section
                    let lx = (dx * b.cos_a + dy * b.sin_a) * inv_rx;
                    let ly = (-dx * b.sin_a + dy * b.cos_a) * inv_ry;
                    let d = (lx * lx + ly * ly).sqrt();
                    if d >= 1.35 {
                        continue;
                    }
                    // Smooth signed-distance alpha ramp centered at d = 1.0 (matches AlphaMode::Mask(0.5))
                    let cov = (0.5 + (1.0 - d) * 1.65).clamp(0.0, 1.0);
                    let wx = px.rem_euclid(size as i32) as u32;
                    let cell_idx = row + wx as usize;
                    if cov > best_cov[cell_idx] {
                        best_cov[cell_idx] = cov;
                        let o = cell_idx * 4;
                        rgba[o] = r_u8;
                        rgba[o + 1] = g_u8;
                        rgba[o + 2] = b_u8;
                        rgba[o + 3] = (cov * 255.0) as u8;
                    }
                }
            }
        }

        let mut img = Image::new(
            Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            rgba,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::RENDER_WORLD,
        );
        img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: ImageAddressMode::Repeat,
            address_mode_v: ImageAddressMode::Repeat,
            mag_filter: ImageFilterMode::Linear,
            min_filter: ImageFilterMode::Linear,
            mipmap_filter: ImageFilterMode::Linear,
            anisotropy_clamp: 8,
            ..default()
        });
        handles.push(images.add(img));
    }

    handles
}

/// Batches world-space horizontal quads whose UVs map 1:1 to `(world_x / tile_m, world_z / tile_m)`
/// so painted lines, yard numbers, midfield crest, and mowed turf share pixel-aligned grass blades!
#[derive(Default)]
struct WorldQuadBatch {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u32>,
}

impl WorldQuadBatch {
    fn push_rect(&mut self, cx: f32, cz: f32, sx: f32, sz: f32, local_origin: Vec2) {
        let base = self.positions.len() as u32;
        let x0 = cx - sx * 0.5;
        let x1 = cx + sx * 0.5;
        let z0 = cz - sz * 0.5;
        let z1 = cz + sz * 0.5;

        let lx0 = x0 - local_origin.x;
        let lx1 = x1 - local_origin.x;
        let lz0 = z0 - local_origin.y;
        let lz1 = z1 - local_origin.y;

        let u0 = x0 / GRASS_SHELL_TILE_M;
        let u1 = x1 / GRASS_SHELL_TILE_M;
        let v0 = z0 / GRASS_SHELL_TILE_M;
        let v1 = z1 / GRASS_SHELL_TILE_M;

        self.positions.push([lx0, 0.0, lz0]);
        self.positions.push([lx0, 0.0, lz1]);
        self.positions.push([lx1, 0.0, lz1]);
        self.positions.push([lx1, 0.0, lz0]);

        for _ in 0..4 {
            self.normals.push([0.0, 1.0, 0.0]);
        }

        self.uvs.push([u0, v0]);
        self.uvs.push([u0, v1]);
        self.uvs.push([u1, v1]);
        self.uvs.push([u1, v0]);

        self.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    fn build(self) -> Mesh {
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs);
        mesh.insert_indices(Indices::U32(self.indices));
        mesh
    }
}

fn build_shell_material_stack(
    materials: &mut Assets<StandardMaterial>,
    textures: &[Handle<Image>],
    base_rgb: Vec3,
    roughness: f32,
    mow_lean_x_m: f32,
    is_painted_bright: bool,
) -> Vec<Handle<StandardMaterial>> {
    let mut stack = Vec::with_capacity(GRASS_SHELL_COUNT);
    for layer in 0..GRASS_SHELL_COUNT {
        let frac = (layer + 1) as f32 / GRASS_SHELL_COUNT as f32;
        let ao = shell_ao_multiplier(layer, is_painted_bright);
        let c = base_rgb * ao;
        // Subtle mowed-stripe blade lean along +-X via UV translation!
        let u_shift = (mow_lean_x_m * frac) / GRASS_SHELL_TILE_M;
        stack.push(materials.add(StandardMaterial {
            base_color: Color::srgb(c.x.clamp(0.0, 1.0), c.y.clamp(0.0, 1.0), c.z.clamp(0.0, 1.0)),
            base_color_texture: textures.get(layer).cloned(),
            alpha_mode: AlphaMode::Mask(0.5),
            perceptual_roughness: roughness,
            reflectance: 0.34,
            uv_transform: Affine2::from_translation(Vec2::new(u_shift, 0.0)),
            ..default()
        }));
    }
    stack
}

/// Builds the batched white-paint geometry (yard lines, sidelines, hashes, sideline ticks,
/// and varsity block yard numbers) for a single 5-yard band centered at `strip_z`.
fn build_white_paint_shell_mesh_for_strip(abs_yard_start: i32, strip_z: f32) -> Option<Mesh> {
    let mut batch = WorldQuadBatch::default();
    let origin = Vec2::new(0.0, strip_z);
    let strip_len = yards_to_meters(5.0);

    // Sidelines on left & right of this 5-yard strip
    for side in [-1.0_f32, 1.0] {
        batch.push_rect(
            side * (FIELD_HALF_WIDTH_M + 0.14),
            strip_z,
            0.28,
            strip_len + 0.04,
            origin,
        );
    }

    // 5-yard line / goal line / end line at the start edge (and far end line at 110)
    let start_yd = abs_yard_start;
    if start_yd != -5 && start_yd != 105 {
        let z = abs_yard_to_z(start_yd as f32);
        let thickness = if matches!(start_yd, -10 | 0 | 50 | 100 | 110) {
            0.26
        } else {
            0.14
        };
        batch.push_rect(0.0, z, FIELD_WIDTH_M, thickness, origin);
    }
    if abs_yard_start == 105 {
        batch.push_rect(0.0, abs_yard_to_z(110.0), FIELD_WIDTH_M, 0.26, origin);
    }

    // Interior 1-yard hash marks & sideline ticks (playing field 0..100 only)
    if (0..100).contains(&abs_yard_start) {
        for off in 1..5 {
            let yd = abs_yard_start + off;
            let z = abs_yard_to_z(yd as f32);
            for side in [-1.0_f32, 1.0] {
                batch.push_rect(side * HASH_OFFSET_M, z, 0.55, 0.10, origin);
                batch.push_rect(side * (FIELD_HALF_WIDTH_M - 0.55), z, 0.45, 0.09, origin);
            }
        }
    }

    // Varsity block yard-line numerals centered on 10, 20, 30, 40, 50, 40, 30, 20, 10
    if (10..=90).contains(&start_yd) && start_yd % 10 == 0 {
        const T: f32 = 0.23;
        let digit_rects = |digit: u8| -> &'static [(f32, f32, f32, f32)] {
            match digit {
                0 => &[
                    (0.0, 1.0 - T, 1.0, 1.0),
                    (0.0, 0.0, 1.0, T),
                    (0.0, 0.0, T, 1.0),
                    (1.0 - T, 0.0, 1.0, 1.0),
                ],
                1 => &[
                    (0.40, 0.0, 0.40 + T, 1.0),
                    (0.14, 1.0 - T, 0.44, 1.0),
                    (0.12, 0.0, 0.90, T),
                ],
                2 => &[
                    (0.0, 1.0 - T, 1.0, 1.0),
                    (1.0 - T, 0.44, 1.0, 1.0),
                    (0.0, 0.40, 1.0, 0.40 + T),
                    (0.0, 0.0, T, 0.56),
                    (0.0, 0.0, 1.0, T),
                ],
                3 => &[
                    (0.0, 1.0 - T, 1.0, 1.0),
                    (0.18, 0.40, 1.0, 0.40 + T),
                    (0.0, 0.0, 1.0, T),
                    (1.0 - T, 0.0, 1.0, 1.0),
                ],
                4 => &[
                    (0.0, 0.40, T, 1.0),
                    (0.0, 0.36, 1.0, 0.36 + T),
                    (1.0 - T, 0.0, 1.0, 1.0),
                ],
                5 => &[
                    (0.0, 1.0 - T, 1.0, 1.0),
                    (0.0, 0.44, T, 1.0),
                    (0.0, 0.40, 1.0, 0.40 + T),
                    (1.0 - T, 0.0, 1.0, 0.56),
                    (0.0, 0.0, 1.0, T),
                ],
                _ => &[],
            }
        };

        let display_num = if start_yd <= 50 { start_yd } else { 100 - start_yd };
        let tens = (display_num / 10) as u8;
        let digit_h = yards_to_meters(2.0);
        let digit_w = yards_to_meters(1.22);
        let gap = yards_to_meters(0.36);
        let x_offset = FIELD_HALF_WIDTH_M - yards_to_meters(8.2);
        let z_center = abs_yard_to_z(start_yd as f32);
        let arrow_world_z: f32 = if start_yd < 50 {
            -1.0
        } else if start_yd > 50 {
            1.0
        } else {
            0.0
        };

        for side in [-1.0_f32, 1.0] {
            let up_x = -side;
            let right_z = -side;
            let center_x = side * x_offset;
            let left_u0 = -(digit_w + gap * 0.5);
            let right_u0 = gap * 0.5;

            for (digit, u_origin) in [(tens, left_u0), (0_u8, right_u0)] {
                for &(u0, v0, u1, v1) in digit_rects(digit) {
                    let su = (u1 - u0) * digit_w;
                    let sv = (v1 - v0) * digit_h;
                    let u_mid = u_origin + (u0 + u1) * 0.5 * digit_w;
                    let v_mid = ((v0 + v1) * 0.5 - 0.5) * digit_h;
                    batch.push_rect(
                        center_x + up_x * v_mid,
                        z_center + right_z * u_mid,
                        sv,
                        su,
                        origin,
                    );
                }
            }

            if arrow_world_z != 0.0 {
                let arrow_u_sign = arrow_world_z * right_z;
                let arrow_u = arrow_u_sign * (digit_w + gap * 0.5 + 0.52);
                let arrow_x = center_x + up_x * (digit_h * 0.20);
                let arrow_z = z_center + right_z * arrow_u;
                for step in 0..3 {
                    let s = step as f32;
                    let bar_h = 0.48 - s * 0.14;
                    let z_off = arrow_world_z * (s * 0.13);
                    batch.push_rect(arrow_x, arrow_z + z_off, bar_h, 0.14, origin);
                }
            }
        }
    }

    if batch.positions.is_empty() {
        None
    } else {
        Some(batch.build())
    }
}

/// Spawns Rocket-League-style 12-layer volumetric shell-textured grass across the entire
/// 120-yard stadium field, end zones, sidelines, yard lines, yard numbers, and midfield crest!
pub fn spawn_3d_grass_field(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: Option<&mut Assets<Image>>,
) {
    let textures = images
        .map(create_grass_shell_textures)
        .unwrap_or_default();

    let blade_mats = GrassBladeMaterials {
        light: build_shell_material_stack(
            materials,
            &textures,
            Vec3::new(0.20, 0.52, 0.21),
            0.84,
            0.008,
            false,
        ),
        dark: build_shell_material_stack(
            materials,
            &textures,
            Vec3::new(0.16, 0.44, 0.17),
            0.86,
            -0.008,
            false,
        ),
        apron: build_shell_material_stack(
            materials,
            &textures,
            Vec3::new(0.13, 0.34, 0.14),
            0.90,
            0.0,
            false,
        ),
        home_ez: build_shell_material_stack(
            materials,
            &textures,
            Vec3::new(0.09, 0.22, 0.46),
            0.78,
            0.0,
            true,
        ),
        away_ez: build_shell_material_stack(
            materials,
            &textures,
            Vec3::new(0.58, 0.11, 0.15),
            0.78,
            0.0,
            true,
        ),
        white_paint: build_shell_material_stack(
            materials,
            &textures,
            Vec3::new(0.95, 0.96, 0.95),
            0.80,
            0.0,
            true,
        ),
    };

    // Helper: spawns the 12 stacked shell layers for a given world-aligned mesh & material stack.
    let spawn_shell_stack = |commands: &mut Commands,
                             mesh: Handle<Mesh>,
                             mat_stack: &[Handle<StandardMaterial>],
                             world_pos: Vec3,
                             height_scale: f32,
                             y_bias: f32| {
        for (layer, mat) in mat_stack.iter().enumerate() {
            let frac = (layer + 1) as f32 / GRASS_SHELL_COUNT as f32;
            let y = world_pos.y + frac * GRASS_TOTAL_HEIGHT_M * height_scale + y_bias;
            commands.spawn((
                GrassShellLayer {
                    center_xz: Vec2::new(world_pos.x, world_pos.z),
                    layer_index: layer,
                    is_visible: true,
                },
                Mesh3d(mesh.clone()),
                MeshMaterial3d(mat.clone()),
                Transform::from_xyz(world_pos.x, y, world_pos.z),
                Visibility::Inherited,
                NotShadowCaster,
            ));
        }
    };

    let strip_len = yards_to_meters(5.0);

    // 1. 20 alternating 5-yard playing-field mowed turf strips (split into left/right halves for tighter LOD)
    let half_w = FIELD_WIDTH_M * 0.5;
    for strip_i in 0..20_usize {
        let abs_yd_start = (strip_i * 5) as i32;
        let strip_z = abs_yard_to_z(abs_yd_start as f32 + 2.5);
        let mat_stack = if strip_i % 2 == 0 {
            &blade_mats.light
        } else {
            &blade_mats.dark
        };

        for side in [-1.0_f32, 1.0] {
            let cx = side * (half_w * 0.5);
            let mut b = WorldQuadBatch::default();
            b.push_rect(cx, strip_z, half_w, strip_len, Vec2::new(cx, strip_z));
            let mesh = meshes.add(b.build());
            spawn_shell_stack(commands, mesh, mat_stack, Vec3::new(cx, 0.0, strip_z), 1.0, 0.0);
        }

        // Pixel-aligned chalk-white painted grass shells over yard lines, hashes, ticks & numbers!
        if let Some(white_mesh) = build_white_paint_shell_mesh_for_strip(abs_yd_start, strip_z) {
            let white_handle = meshes.add(white_mesh);
            spawn_shell_stack(
                commands,
                white_handle,
                &blade_mats.white_paint,
                Vec3::new(0.0, 0.0, strip_z),
                1.0,
                0.0008,
            );
        }
    }

    // 2. Clean, smoothly painted End-Zone turf shells (tightly trimmed ~2.2cm satin finish!)
    for (abs_yd_start, mat_stack) in [
        (-10_i32, &blade_mats.home_ez),
        (-5_i32, &blade_mats.home_ez),
        (100_i32, &blade_mats.away_ez),
        (105_i32, &blade_mats.away_ez),
    ] {
        let strip_z = abs_yard_to_z(abs_yd_start as f32 + 2.5);
        for side in [-1.0_f32, 1.0] {
            let cx = side * (half_w * 0.5);
            let mut b = WorldQuadBatch::default();
            b.push_rect(cx, strip_z, half_w, strip_len, Vec2::new(cx, strip_z));
            let mesh = meshes.add(b.build());
            spawn_shell_stack(
                commands,
                mesh,
                mat_stack,
                Vec3::new(cx, 0.002, strip_z),
                0.50,
                0.0,
            );
        }
        if let Some(white_mesh) = build_white_paint_shell_mesh_for_strip(abs_yd_start, strip_z) {
            let white_handle = meshes.add(white_mesh);
            spawn_shell_stack(
                commands,
                white_handle,
                &blade_mats.white_paint,
                Vec3::new(0.0, 0.002, strip_z),
                0.55,
                0.0008,
            );
        }
    }

    // 3. Sideline & endline apron grass shells extending cleanly past the chalk
    let apron_margin = 9.0_f32;
    for strip_idx in -2_i32..22 {
        let strip_z = abs_yard_to_z(strip_idx as f32 * 5.0 + 2.5);
        for side in [-1.0_f32, 1.0] {
            let cx = side * (FIELD_HALF_WIDTH_M + 0.28 + apron_margin * 0.5);
            let mut b = WorldQuadBatch::default();
            b.push_rect(cx, strip_z, apron_margin, strip_len, Vec2::new(cx, strip_z));
            let mesh = meshes.add(b.build());
            spawn_shell_stack(
                commands,
                mesh,
                &blade_mats.apron,
                Vec3::new(cx, -0.012, strip_z),
                0.85,
                0.0,
            );
        }
    }
    for end_z in [
        abs_yard_to_z(-10.0) - apron_margin * 0.5 - 0.14,
        abs_yard_to_z(110.0) + apron_margin * 0.5 + 0.14,
    ] {
        let total_w = FIELD_WIDTH_M + apron_margin * 2.0 + 0.56;
        let mut b = WorldQuadBatch::default();
        b.push_rect(0.0, end_z, total_w, apron_margin, Vec2::new(0.0, end_z));
        let mesh = meshes.add(b.build());
        spawn_shell_stack(
            commands,
            mesh,
            &blade_mats.apron,
            Vec3::new(0.0, -0.012, end_z),
            0.85,
            0.0,
        );
    }

    commands.insert_resource(blade_mats);
}

/// Evaluates whether shell `layer_index` should be visible at XZ distance `dist_m` from camera.
/// Keeps all 12 volumetric shells active near the camera, drops to the lower 5 thicker shells
/// at mid-field (`34m..56m`), and hides beyond `56m` to prevent far-field alpha-mask shimmer.
#[inline]
pub fn should_shell_layer_be_visible(dist_m: f32, layer_index: usize) -> bool {
    if dist_m <= GRASS_SHELL_FULL_DIST_M {
        true
    } else if dist_m <= GRASS_SHELL_MID_DIST_M {
        layer_index < GRASS_SHELL_MID_LAYERS
    } else {
        false
    }
}

pub fn should_shell_layer_be_visible_for_quality(
    dist_m: f32,
    layer_index: usize,
    quality: GrassQuality,
) -> bool {
    match quality {
        GrassQuality::Off => false,
        GrassQuality::Low => {
            if dist_m <= 20.0 {
                layer_index < 4
            } else if dist_m <= 34.0 {
                layer_index < 2
            } else {
                false
            }
        }
        GrassQuality::Medium => {
            if dist_m <= 28.0 {
                layer_index < 8
            } else if dist_m <= 44.0 {
                layer_index < 4
            } else {
                false
            }
        }
        GrassQuality::High => should_shell_layer_be_visible(dist_m, layer_index),
    }
}

/// Smoothly culls upper fine-tip grass shells at mid/far camera distances for crisp zero-shimmer
/// rendering and locked high FPS across the 120-yard stadium.
pub fn update_grass_chunk_lod(
    rig: Option<Res<CameraRig>>,
    settings: Option<Res<GameSettings>>,
    cam_q: Query<&Transform, With<MainGameCamera>>,
    mut shells: Query<(&mut GrassShellLayer, &mut Visibility)>,
) {
    let grass_quality = settings.as_deref().map_or(GrassQuality::High, |s| s.grass);
    let cam_xz = cam_q
        .single()
        .map(|tf| Vec2::new(tf.translation.x, tf.translation.z))
        .or_else(|_| {
            rig.as_deref()
                .map(|r| Vec2::new(r.current_pos.x, r.current_pos.z))
                .ok_or(())
        })
        .unwrap_or(Vec2::ZERO);

    for (mut shell, mut vis) in &mut shells {
        let dist = shell.center_xz.distance(cam_xz);
        let want_vis = should_shell_layer_be_visible_for_quality(dist, shell.layer_index, grass_quality);
        if want_vis != shell.is_visible {
            shell.is_visible = want_vis;
            *vis = if want_vis {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_textures_taper_from_dense_root_to_crisp_tips_without_black_halo() {
        let mut images = Assets::<Image>::default();
        let handles = create_grass_shell_textures(&mut images);
        assert_eq!(handles.len(), GRASS_SHELL_COUNT);

        let count_opaque = |h: &Handle<Image>| -> (usize, usize) {
            let img = images.get(h).unwrap();
            let data = img.data.as_ref().unwrap();
            let mut opaque = 0usize;
            let mut black_transparent = 0usize;
            for px in data.chunks_exact(4) {
                if px[3] >= 128 {
                    opaque += 1;
                } else if px[0] < 100 && px[1] < 100 && px[2] < 100 {
                    black_transparent += 1;
                }
            }
            (opaque, black_transparent)
        };

        let (root_opaque, root_black) = count_opaque(&handles[0]);
        let (mid_opaque, _) = count_opaque(&handles[GRASS_SHELL_COUNT / 2]);
        let (tip_opaque, tip_black) = count_opaque(&handles[GRASS_SHELL_COUNT - 1]);

        assert!(
            root_opaque > mid_opaque && mid_opaque > tip_opaque && tip_opaque > 500,
            "shells must taper smoothly from dense root ({root_opaque}) -> mid ({mid_opaque}) -> crisp tips ({tip_opaque})"
        );
        assert_eq!(
            root_black + tip_black,
            0,
            "transparent pixels must hold bright blade RGB to prevent bilinear black halos"
        );
    }

    #[test]
    fn shell_ao_brightens_from_root_to_tip_and_lod_culls_far_shells() {
        let root_ao = shell_ao_multiplier(0, false);
        let tip_ao = shell_ao_multiplier(GRASS_SHELL_COUNT - 1, false);
        assert!(tip_ao > root_ao * 1.8, "tips must be significantly brighter than shadowed roots");

        assert!(should_shell_layer_be_visible(12.0, GRASS_SHELL_COUNT - 1));
        assert!(should_shell_layer_be_visible(44.0, 2));
        assert!(!should_shell_layer_be_visible(44.0, GRASS_SHELL_COUNT - 1));
        assert!(!should_shell_layer_be_visible(80.0, 0));
    }
}
