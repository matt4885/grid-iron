use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use gridiron_core::TeamDefinition;

const CREST_SIZE: usize = 512;

#[inline]
fn srgb_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[inline]
fn blend_px(buf: &mut [u8], x: i32, y: i32, rgba: [u8; 4]) {
    if x < 0 || y < 0 || x >= CREST_SIZE as i32 || y >= CREST_SIZE as i32 {
        return;
    }
    let idx = (y as usize * CREST_SIZE + x as usize) * 4;
    let a = rgba[3] as f32 / 255.0;
    if a >= 0.995 {
        buf[idx..idx + 4].copy_from_slice(&rgba);
    } else if a > 0.005 {
        let inv = 1.0 - a;
        let dst_a = buf[idx + 3] as f32 / 255.0;
        let out_a = a + dst_a * inv;
        if out_a > 0.001 {
            for c in 0..3 {
                let src_c = rgba[c] as f32;
                let dst_c = buf[idx + c] as f32;
                buf[idx + c] = ((src_c * a + dst_c * dst_a * inv) / out_a).clamp(0.0, 255.0) as u8;
            }
            buf[idx + 3] = (out_a * 255.0).clamp(0.0, 255.0) as u8;
        }
    }
}

/// Signed distance to a classic athletic pro-football heraldic shield in normalized coords
/// `p in [-1, 1] x [-1, 1]` (y = -1 top, y = +1 bottom). Negative = inside.
#[inline]
fn shield_sdf(nx: f32, ny: f32, scale: f32) -> f32 {
    let x = nx.abs() / scale;
    let y = ny / scale;

    // Top edge: gently arched peak at x=0, slight corner notch at shoulders
    let top_y = -0.84 + 0.07 * (x * 1.15).powi(2);
    // Side/bottom boundary: straight armored shoulders down to y=0.02, then smooth pointed taper to (0, 0.92)
    let half_w = if y <= 0.02 {
        0.84 - 0.05 * ((y + 0.84) / 0.86).clamp(0.0, 1.0)
    } else {
        let t = ((y - 0.02) / 0.90).clamp(0.0, 1.0);
        0.79 * (1.0 - t.powf(1.55))
    };

    let d_top = top_y - y;
    let d_bot = y - 0.92;
    let d_side = x - half_w;
    d_top.max(d_bot).max(d_side) * scale
}

/// 5x7 crisp varsity block glyphs for uppercase A-Z.
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01111, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b01111],
        'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01111, 0b10000, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b11111],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        _ => [0; 7],
    }
}

fn fill_rect(buf: &mut [u8], x0: i32, y0: i32, x1: i32, y1: i32, rgba: [u8; 4]) {
    for y in y0.min(y1)..=y0.max(y1) {
        for x in x0.min(x1)..=x0.max(x1) {
            blend_px(buf, x, y, rgba);
        }
    }
}

fn fill_circle(buf: &mut [u8], cx: f32, cy: f32, r: f32, rgba: [u8; 4]) {
    let x0 = (cx - r - 1.0).floor() as i32;
    let x1 = (cx + r + 1.0).ceil() as i32;
    let y0 = (cy - r - 1.0).floor() as i32;
    let y1 = (cy + r + 1.0).ceil() as i32;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
            if d <= r {
                blend_px(buf, x, y, rgba);
            }
        }
    }
}

fn fill_tri(buf: &mut [u8], a: (f32, f32), b: (f32, f32), c: (f32, f32), rgba: [u8; 4]) {
    let min_x = a.0.min(b.0).min(c.0).floor() as i32;
    let max_x = a.0.max(b.0).max(c.0).ceil() as i32;
    let min_y = a.1.min(b.1).min(c.1).floor() as i32;
    let max_y = a.1.max(b.1).max(c.1).ceil() as i32;
    let edge = |p0: (f32, f32), p1: (f32, f32), p: (f32, f32)| -> f32 {
        (p.0 - p0.0) * (p1.1 - p0.1) - (p.1 - p0.1) * (p1.0 - p0.0)
    };
    let area = edge(a, b, c);
    if area.abs() < 1e-4 {
        return;
    }
    let sign = area.signum();
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let p = (x as f32 + 0.5, y as f32 + 0.5);
            if edge(a, b, p) * sign >= 0.0
                && edge(b, c, p) * sign >= 0.0
                && edge(c, a, p) * sign >= 0.0
            {
                blend_px(buf, x, y, rgba);
            }
        }
    }
}

/// Draws a bold varsity wordmark centered horizontally at `(cx, cy)`.
fn draw_varsity_wordmark(
    buf: &mut [u8],
    text: &str,
    cx: i32,
    cy: i32,
    cell: i32,
    fg: [u8; 4],
    shadow: [u8; 4],
) {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return;
    }
    let char_w = 5 * cell;
    let gap = (cell as f32 * 1.4).round() as i32;
    let total_w = chars.len() as i32 * char_w + (chars.len() as i32 - 1) * gap;
    let total_h = 7 * cell;
    let start_x = cx - total_w / 2;
    let start_y = cy - total_h / 2;

    for (ci, &ch) in chars.iter().enumerate() {
        let rows = glyph_5x7(ch);
        let ox = start_x + ci as i32 * (char_w + gap);
        // Drop shadow pass
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (bits >> (4 - rx)) & 1 == 1 {
                    let px0 = ox + rx * cell + 5;
                    let py0 = start_y + ry as i32 * cell + 5;
                    fill_rect(buf, px0, py0, px0 + cell - 1, py0 + cell - 1, shadow);
                }
            }
        }
        // Crisp foreground pass
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (bits >> (4 - rx)) & 1 == 1 {
                    let px0 = ox + rx * cell;
                    let py0 = start_y + ry as i32 * cell;
                    fill_rect(buf, px0, py0, px0 + cell - 1, py0 + cell - 1, fg);
                }
            }
        }
    }
}

/// Draws a distinct geometric franchise emblem in the upper half of the midfield shield.
fn draw_team_emblem(buf: &mut [u8], team_id: &str, accent: [u8; 4], white: [u8; 4]) {
    let cx = 256.0_f32;
    let cy = 166.0_f32;
    match team_id {
        "iron_city_forgers" => {
            // Heavy Steel Anvil + twin forge spark diamonds
            fill_rect(buf, 184, 152, 328, 174, accent);
            fill_tri(buf, (152.0, 152.0), (186.0, 152.0), (186.0, 172.0), accent);
            fill_tri(buf, (326.0, 152.0), (358.0, 160.0), (326.0, 174.0), accent);
            fill_rect(buf, 220, 174, 292, 196, accent);
            fill_rect(buf, 194, 194, 318, 210, white);
            // Spark diamond above anvil
            fill_tri(buf, (256.0, 108.0), (240.0, 128.0), (272.0, 128.0), white);
            fill_tri(buf, (256.0, 148.0), (240.0, 128.0), (272.0, 128.0), white);
        }
        "bayou_vipers" => {
            // Twin lethal Viper Fangs + strike bolt
            fill_tri(buf, (196.0, 122.0), (234.0, 122.0), (218.0, 210.0), white);
            fill_tri(buf, (278.0, 122.0), (316.0, 122.0), (294.0, 210.0), white);
            fill_tri(buf, (206.0, 126.0), (226.0, 126.0), (218.0, 186.0), accent);
            fill_tri(buf, (286.0, 126.0), (306.0, 126.0), (294.0, 186.0), accent);
            // Center venom chevron
            fill_tri(buf, (256.0, 114.0), (236.0, 154.0), (276.0, 154.0), accent);
            fill_tri(buf, (256.0, 190.0), (242.0, 154.0), (270.0, 154.0), accent);
        }
        "cascade_timberwolves" => {
            // Twin Cascade Evergreen Peaks + bold wolf-claw slashes
            fill_tri(buf, (214.0, 116.0), (156.0, 206.0), (272.0, 206.0), accent);
            fill_tri(buf, (296.0, 126.0), (238.0, 206.0), (354.0, 206.0), white);
            fill_tri(buf, (214.0, 116.0), (192.0, 152.0), (236.0, 152.0), white);
            // Diagonal claw slash across peaks
            for s in [-22, 0, 22] {
                fill_tri(
                    buf,
                    (226.0 + s as f32, 126.0),
                    (236.0 + s as f32, 126.0),
                    (266.0 + s as f32, 204.0),
                    accent,
                );
            }
        }
        "mesa_scorpions" => {
            // Desert Sun + curved Scorpion Stinger Chevron
            fill_circle(buf, cx, 154.0, 34.0, accent);
            fill_tri(buf, (176.0, 198.0), (256.0, 154.0), (336.0, 198.0), white);
            fill_tri(buf, (206.0, 206.0), (256.0, 174.0), (306.0, 206.0), accent);
            fill_tri(buf, (256.0, 102.0), (240.0, 134.0), (272.0, 134.0), white);
        }
        "harbor_admirals" => {
            // Classic Maritime Anchor
            fill_circle(buf, cx, 122.0, 15.0, accent);
            fill_rect(buf, 248, 132, 264, 204, accent);
            fill_rect(buf, 214, 146, 298, 158, white);
            // Curved anchor arms / flukes
            fill_tri(buf, (192.0, 178.0), (256.0, 212.0), (256.0, 196.0), accent);
            fill_tri(buf, (320.0, 178.0), (256.0, 212.0), (256.0, 196.0), accent);
            fill_tri(buf, (184.0, 170.0), (206.0, 176.0), (192.0, 196.0), white);
            fill_tri(buf, (328.0, 170.0), (306.0, 176.0), (320.0, 196.0), white);
        }
        "northstar_huskies" => {
            // Sharp 8-Point Arctic North Star
            fill_tri(buf, (cx, 104.0), (cx - 18.0, cy), (cx + 18.0, cy), white);
            fill_tri(buf, (cx, 220.0), (cx - 18.0, cy), (cx + 18.0, cy), white);
            fill_tri(buf, (184.0, cy), (cx, cy - 18.0), (cx, cy + 18.0), white);
            fill_tri(buf, (328.0, cy), (cx, cy - 18.0), (cx, cy + 18.0), white);
            // Diagonal ice rays
            for &(dx, dy) in &[(-40.0, -40.0), (40.0, -40.0), (-40.0, 40.0), (40.0, 40.0)] {
                fill_tri(
                    buf,
                    (cx + dx, cy + dy),
                    (cx - dy * 0.25, cy + dx * 0.25),
                    (cx + dy * 0.25, cy - dx * 0.25),
                    accent,
                );
            }
            fill_circle(buf, cx, cy, 14.0, accent);
        }
        "metro_monarchs" => {
            // 5-Point Royal Crown
            fill_rect(buf, 184, 184, 328, 206, accent);
            fill_tri(buf, (184.0, 184.0), (174.0, 130.0), (218.0, 184.0), accent);
            fill_tri(buf, (216.0, 184.0), (256.0, 114.0), (296.0, 184.0), accent);
            fill_tri(buf, (294.0, 184.0), (338.0, 130.0), (328.0, 184.0), accent);
            fill_circle(buf, 174.0, 126.0, 8.0, white);
            fill_circle(buf, 256.0, 110.0, 10.0, white);
            fill_circle(buf, 338.0, 126.0, 8.0, white);
            fill_rect(buf, 196, 191, 316, 199, white);
        }
        "redrock_mustangs" => {
            // Bold Racing Stripes + Twin Mountain Chevrons
            fill_tri(buf, (176.0, 196.0), (256.0, 116.0), (336.0, 196.0), white);
            fill_tri(buf, (206.0, 196.0), (256.0, 144.0), (306.0, 196.0), accent);
            fill_rect(buf, 176, 202, 336, 212, white);
        }
        "suncoast_sharks" => {
            // Sweeping Shark Dorsal Fin cutting Twin Ocean Waves
            fill_tri(buf, (204.0, 194.0), (274.0, 114.0), (292.0, 194.0), accent);
            fill_tri(buf, (238.0, 194.0), (274.0, 132.0), (282.0, 194.0), white);
            // Stylized wave crests across base
            for i in 0..4 {
                let wx = 176.0 + i as f32 * 44.0;
                fill_tri(buf, (wx, 204.0), (wx + 24.0, 184.0), (wx + 48.0, 204.0), white);
            }
            fill_rect(buf, 176, 202, 336, 212, accent);
        }
        "heartland_bison" => {
            // Heavy Charging Bison Horns + Solid Brow
            fill_tri(buf, (164.0, 128.0), (194.0, 182.0), (218.0, 166.0), white);
            fill_tri(buf, (348.0, 128.0), (318.0, 182.0), (294.0, 166.0), white);
            fill_rect(buf, 202, 158, 310, 192, accent);
            fill_tri(buf, (214.0, 192.0), (298.0, 192.0), (256.0, 216.0), accent);
            fill_rect(buf, 224, 168, 288, 178, white);
        }
        "summit_hawks" => {
            // Outspread Layered Hawk Wings + Bold Chevron
            for tier in 0..3 {
                let dy = tier as f32 * 22.0;
                let w = 88.0 - tier as f32 * 14.0;
                fill_tri(
                    buf,
                    (cx, 124.0 + dy),
                    (cx - w, 146.0 + dy),
                    (cx - w * 0.55, 162.0 + dy),
                    if tier % 2 == 0 { accent } else { white },
                );
                fill_tri(
                    buf,
                    (cx, 124.0 + dy),
                    (cx + w, 146.0 + dy),
                    (cx + w * 0.55, 162.0 + dy),
                    if tier % 2 == 0 { accent } else { white },
                );
            }
            fill_tri(buf, (cx, 114.0), (cx - 22.0, 154.0), (cx + 22.0, 154.0), white);
        }
        "emerald_knights" => {
            // Crenellated Castle Rook / Battlement Tower
            fill_rect(buf, 204, 154, 308, 208, white);
            fill_rect(buf, 198, 124, 226, 156, accent);
            fill_rect(buf, 242, 124, 270, 156, accent);
            fill_rect(buf, 286, 124, 314, 156, accent);
            fill_rect(buf, 204, 146, 308, 160, accent);
            // Dark visor slit cross
            fill_rect(buf, 248, 168, 264, 200, accent);
            fill_rect(buf, 228, 178, 284, 188, accent);
        }
        _ => {
            // Classic football diamond emblem fallback
            fill_tri(buf, (cx, 118.0), (cx - 56.0, cy), (cx + 56.0, cy), accent);
            fill_tri(buf, (cx, 214.0), (cx - 56.0, cy), (cx + 56.0, cy), accent);
            fill_rect(buf, 232, 160, 280, 172, white);
        }
    }
}

/// Generates a crisp `512x512` procedural RGBA Team Midfield Crest image for the active Home PGFL team.
/// When `grass_stipple` is true, modulates alpha with a fine turf-blade mask so the elevated shell
/// pass blends naturally into the 3D volumetric grass blades.
pub fn build_team_midfield_crest_image(team: &TeamDefinition, grass_stipple: bool) -> Image {
    let mut buf = vec![0u8; CREST_SIZE * CREST_SIZE * 4];
    let c = team.colors;
    let pri = [srgb_u8(c.primary.0), srgb_u8(c.primary.1), srgb_u8(c.primary.2), 255];
    let pri_dark = [
        srgb_u8(c.primary.0 * 0.72),
        srgb_u8(c.primary.1 * 0.72),
        srgb_u8(c.primary.2 * 0.72),
        255,
    ];
    let sec = [
        srgb_u8(c.secondary.0),
        srgb_u8(c.secondary.1),
        srgb_u8(c.secondary.2),
        255,
    ];
    let white = [246u8, 248, 250, 255];
    let dark_shadow = [14u8, 18, 24, 220];

    let half = CREST_SIZE as f32 * 0.5;

    // 1. Render heraldic shield base (crisp white outer chalk border, secondary trim, primary body)
    for y in 0..CREST_SIZE {
        let ny = (y as f32 + 0.5 - half) / half;
        for x in 0..CREST_SIZE {
            let nx = (x as f32 + 0.5 - half) / half;
            let d_outer = shield_sdf(nx, ny, 0.94);
            if d_outer > 0.0 {
                continue;
            }
            let d_trim = shield_sdf(nx, ny, 0.875);
            let d_inner = shield_sdf(nx, ny, 0.815);

            let rgba = if d_trim > 0.0 {
                white
            } else if d_inner > 0.0 {
                sec
            } else {
                // Subtle diagonal broadcast stripe sheen inside primary shield body
                let stripe = ((x as i32 + y as i32) / 22) % 2 == 0;
                if ny > 0.14 || stripe {
                    pri
                } else {
                    pri_dark
                }
            };
            let idx = (y * CREST_SIZE + x) * 4;
            buf[idx..idx + 4].copy_from_slice(&rgba);
        }
    }

    // 2. Bold horizontal divider accent band across mid-shield
    for y in 230..242 {
        let ny = (y as f32 + 0.5 - half) / half;
        for x in 0..CREST_SIZE {
            let nx = (x as f32 + 0.5 - half) / half;
            if shield_sdf(nx, ny, 0.81) <= 0.0 {
                blend_px(&mut buf, x as i32, y as i32, sec);
            }
        }
    }

    // 3. Unique geometric franchise emblem in upper shield
    draw_team_emblem(&mut buf, &team.id, sec, white);

    // 4. Oversized varsity 3-letter team wordmark centered in lower-mid shield
    draw_varsity_wordmark(&mut buf, &team.abbr, 256, 316, 15, white, dark_shadow);

    // 5. Optional high-frequency grass-blade alpha stipple for the top 3D turf-tip overlay pass
    if grass_stipple {
        for y in 0..CREST_SIZE {
            for x in 0..CREST_SIZE {
                let idx = (y * CREST_SIZE + x) * 4;
                if buf[idx + 3] == 0 {
                    continue;
                }
                let mut h = (x as u32)
                    .wrapping_mul(374_761_393)
                    .wrapping_add((y as u32).wrapping_mul(668_265_263));
                h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
                h ^= h >> 16;
                let blade_keep = (h & 0xFF) < 178; // ~70% painted grass-tip coverage
                if !blade_keep {
                    buf[idx + 3] = 0;
                }
            }
        }
    }

    let mut img = Image::new(
        Extent3d {
            width: CREST_SIZE as u32,
            height: CREST_SIZE as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        buf,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: 8,
        ..default()
    });
    img
}

#[cfg(test)]
mod tests {
    use super::*;
    use gridiron_core::LeagueLibrary;

    #[test]
    fn every_pgfl_team_generates_non_empty_midfield_shield_crest() {
        let league = LeagueLibrary::load_or_embedded();
        for team in &league.teams {
            let base = build_team_midfield_crest_image(team, false);
            let tip = build_team_midfield_crest_image(team, true);
            let base_bytes = base.data.as_ref().expect("base crest bytes");
            let tip_bytes = tip.data.as_ref().expect("tip crest bytes");

            let base_opaque = base_bytes.chunks_exact(4).filter(|px| px[3] > 200).count();
            let tip_opaque = tip_bytes.chunks_exact(4).filter(|px| px[3] > 200).count();
            assert!(
                base_opaque > 80_000,
                "team {} midfield crest too sparse ({} opaque px)",
                team.id,
                base_opaque
            );
            assert!(
                tip_opaque > 40_000 && tip_opaque < base_opaque,
                "team {} grass-tip crest should stipple alpha cleanly ({} vs {})",
                team.id,
                tip_opaque,
                base_opaque
            );
            // Outer corners must remain transparent so shield shape never shows a square box
            assert_eq!(base_bytes[3], 0);
        }
    }
}
