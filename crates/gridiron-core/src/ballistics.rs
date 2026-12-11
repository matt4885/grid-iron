/// Iterative ballistic lead-pass solver under constant vertical gravity (`gravity > 0.0`).
/// Returns the launch velocity vector `[vx, vy, vz]` to hit a moving receiver at `target_pos`
/// moving with `target_vel`, thrown at speed `speed` m/s.
pub fn solve_lead_pass(
    origin: [f32; 3],
    target_pos: [f32; 3],
    target_vel: [f32; 3],
    speed: f32,
    gravity: f32,
) -> Option<[f32; 3]> {
    if speed <= 1.0 || gravity <= 0.0 {
        return None;
    }

    // Initial flight time estimate based on straight-line distance
    let dx0 = target_pos[0] - origin[0];
    let dy0 = target_pos[1] - origin[1];
    let dz0 = target_pos[2] - origin[2];
    let dist0 = (dx0 * dx0 + dy0 * dy0 + dz0 * dz0).sqrt();
    let mut t = (dist0 / speed).clamp(0.15, 3.5);

    for _ in 0..5 {
        let px = target_pos[0] + target_vel[0] * t - origin[0];
        let py = target_pos[1] + target_vel[1] * t - origin[1];
        let pz = target_pos[2] + target_vel[2] * t - origin[2];
        let horiz = (px * px + pz * pz).sqrt();
        // Low-arc ballistic time estimate
        let vy_needed = (py + 0.5 * gravity * t * t) / t;
        let vh_needed = horiz / t;
        let required_speed = (vh_needed * vh_needed + vy_needed * vy_needed).sqrt();
        if required_speed > 1e-3 {
            t = (t * (required_speed / speed)).clamp(0.15, 3.5);
        }
    }

    let px = target_pos[0] + target_vel[0] * t - origin[0];
    let py = target_pos[1] + target_vel[1] * t - origin[1];
    let pz = target_pos[2] + target_vel[2] * t - origin[2];

    let vx = px / t;
    let vy = (py + 0.5 * gravity * t * t) / t;
    let vz = pz / t;

    let mag = (vx * vx + vy * vy + vz * vz).sqrt();
    if mag > speed * 1.45 {
        // Clamp to max throw speed while keeping direction
        let scale = speed / mag;
        Some([vx * scale, vy * scale, vz * scale])
    } else {
        Some([vx, vy, vz])
    }
}

/// Sample points along a projectile trajectory with gravity and quadratic aerodynamic drag.
pub fn sample_ballistic_arc(
    origin: [f32; 3],
    velocity: [f32; 3],
    gravity: f32,
    drag_coeff: f32,
    steps: usize,
    dt: f32,
) -> Vec<[f32; 3]> {
    let mut points = Vec::with_capacity(steps + 1);
    let mut p = origin;
    let mut v = velocity;
    points.push(p);

    for _ in 0..steps {
        let speed = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        let drag_factor = drag_coeff * speed;
        let ax = -v[0] * drag_factor;
        let ay = -gravity - v[1] * drag_factor;
        let az = -v[2] * drag_factor;

        v[0] += ax * dt;
        v[1] += ay * dt;
        v[2] += az * dt;

        p[0] += v[0] * dt;
        p[1] += v[1] * dt;
        p[2] += v[2] * dt;

        points.push(p);
        if p[1] <= 0.05 {
            break;
        }
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lead_pass_hits_moving_receiver() {
        let origin = [0.0, 1.8, 0.0];
        let target_pos = [10.0, 1.6, 15.0];
        let target_vel = [-2.0, 0.0, 7.5];
        let speed = 25.0;
        let gravity = 9.81;

        let vel = solve_lead_pass(origin, target_pos, target_vel, speed, gravity)
            .expect("should solve pass");

        // Simulate zero-drag flight and verify closest approach to moving receiver
        let mut best_dist = f32::MAX;
        let dt = 0.01;
        for step in 1..300 {
            let t = step as f32 * dt;
            let bx = origin[0] + vel[0] * t;
            let by = origin[1] + vel[1] * t - 0.5 * gravity * t * t;
            let bz = origin[2] + vel[2] * t;

            let rx = target_pos[0] + target_vel[0] * t;
            let ry = target_pos[1] + target_vel[1] * t;
            let rz = target_pos[2] + target_vel[2] * t;

            let d = ((bx - rx).powi(2) + (by - ry).powi(2) + (bz - rz).powi(2)).sqrt();
            best_dist = best_dist.min(d);
        }

        assert!(
            best_dist < 0.35,
            "Expected ballistic lead pass to pass within 0.35m of receiver, got {best_dist:.3}m"
        );
    }
}
