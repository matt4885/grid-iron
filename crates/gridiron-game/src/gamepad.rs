use std::time::Duration;

use bevy::input::gamepad::{
    GamepadAxis, GamepadButton, GamepadRumbleIntensity, GamepadRumbleRequest,
};
use bevy::prelude::*;

use crate::kicking::KickBallMessage;
use crate::officiating::PenaltyFlagThrownMessage;
use crate::player::ragdoll::ActivateRagdollMessage;

pub struct GamepadInputPlugin;

impl Plugin for GamepadInputPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<GamepadFrameState>()
            .init_resource::<LinuxJsFallback>()
            .add_message::<RumbleFeedbackMessage>()
            .add_systems(PreUpdate, poll_gamepad_frame_state)
            .add_systems(
                Update,
                (emit_gameplay_rumble_feedback, dispatch_rumble_requests).chain(),
            );
    }
}

/// Requests haptic force feedback on all connected gamepads (active when `bevy_gilrs` / `Gamepad` entities exist).
#[derive(Message, Debug, Clone, Copy)]
pub struct RumbleFeedbackMessage {
    pub strong: f32,
    pub weak: f32,
    pub duration_secs: f32,
}

/// Normalized per-frame snapshot of the primary connected gamepad, safe in headless tests
/// (stays zeroed when no `Gamepad` entities or Linux joystick devices exist).
#[derive(Resource, Default, Debug, Clone)]
pub struct GamepadFrameState {
    pub connected: bool,
    pub left_stick: Vec2,
    pub right_stick: Vec2,
    pub prev_right_stick: Vec2,
    pub right_flick_left: bool,
    pub right_flick_right: bool,
    pub right_flick_up: bool,
    pub right_flick_down: bool,
    pub lt: f32,
    pub rt: f32,
    pub lt_pressed: bool,
    pub rt_pressed: bool,
    pub rt_just_pressed: bool,
    pub south_pressed: bool,
    pub south_just_pressed: bool,
    pub east_just_pressed: bool,
    pub west_just_pressed: bool,
    pub north_just_pressed: bool,
    pub lb_just_pressed: bool,
    pub rb_pressed: bool,
    pub rb_just_pressed: bool,
    pub start_just_pressed: bool,
    pub select_just_pressed: bool,
    pub dpad_up_just: bool,
    pub dpad_down_just: bool,
    pub dpad_left_just: bool,
    pub dpad_right_just: bool,
    pub nav_up: bool,
    pub nav_down: bool,
    pub nav_left: bool,
    pub nav_right: bool,
    nav_repeat_cooldown: f32,
    prev_rt_pressed: bool,
}

/// Zero-dependency Linux `/dev/input/js0` joystick reader so controllers work out of the box
/// on Linux even without `libudev-devel` (`--features gamepad` uses `bevy_gilrs` when installed).
#[derive(Resource, Default)]
struct LinuxJsFallback {
    #[cfg(all(target_os = "linux", not(feature = "gamepad")))]
    file: Option<std::fs::File>,
    #[cfg(all(target_os = "linux", not(feature = "gamepad")))]
    retry_timer: f32,
    #[cfg(all(target_os = "linux", not(feature = "gamepad")))]
    axes: [f32; 8],
    #[cfg(all(target_os = "linux", not(feature = "gamepad")))]
    buttons: [bool; 16],
    #[cfg(all(target_os = "linux", not(feature = "gamepad")))]
    prev_buttons: [bool; 16],
    #[cfg(all(target_os = "linux", not(feature = "gamepad")))]
    prev_dpad: [bool; 4],
}

fn apply_deadzone(v: Vec2, dz: f32) -> Vec2 {
    let len = v.length();
    if len <= dz {
        Vec2::ZERO
    } else {
        let scaled = ((len - dz) / (1.0 - dz)).clamp(0.0, 1.0);
        (v / len) * scaled
    }
}

fn poll_gamepad_frame_state(
    real_time: Res<Time<Real>>,
    gamepads: Query<&Gamepad>,
    mut linux_js: ResMut<LinuxJsFallback>,
    mut state: ResMut<GamepadFrameState>,
) {
    let dt = real_time.delta_secs();
    state.nav_repeat_cooldown = (state.nav_repeat_cooldown - dt).max(0.0);

    // 1. Prefer Bevy native `Gamepad` entities (from `bevy_gilrs` or injected in unit tests!)
    if let Some(gp) = gamepads.iter().next() {
        state.connected = true;
        let raw_l = gp.left_stick();
        let raw_r = gp.right_stick();
        state.left_stick = apply_deadzone(raw_l, 0.16);
        let prev_r = state.right_stick;
        state.prev_right_stick = prev_r;
        state.right_stick = apply_deadzone(raw_r, 0.18);

        let flick_thresh = 0.72;
        let prev_thresh = 0.45;
        state.right_flick_left = state.right_stick.x < -flick_thresh && prev_r.x >= -prev_thresh;
        state.right_flick_right = state.right_stick.x > flick_thresh && prev_r.x <= prev_thresh;
        state.right_flick_up = state.right_stick.y > flick_thresh && prev_r.y <= prev_thresh;
        state.right_flick_down = state.right_stick.y < -flick_thresh && prev_r.y >= -prev_thresh;

        state.lt = gp
            .get(GamepadButton::LeftTrigger2)
            .or_else(|| gp.get(GamepadAxis::LeftZ))
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        state.rt = gp
            .get(GamepadButton::RightTrigger2)
            .or_else(|| gp.get(GamepadAxis::RightZ))
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        state.lt_pressed = state.lt > 0.35 || gp.pressed(GamepadButton::LeftTrigger2);
        state.rt_pressed = state.rt > 0.35 || gp.pressed(GamepadButton::RightTrigger2);
        state.rt_just_pressed = state.rt_pressed && !state.prev_rt_pressed;
        state.prev_rt_pressed = state.rt_pressed;

        state.south_pressed = gp.pressed(GamepadButton::South);
        state.south_just_pressed = gp.just_pressed(GamepadButton::South);
        state.east_just_pressed = gp.just_pressed(GamepadButton::East);
        state.west_just_pressed = gp.just_pressed(GamepadButton::West);
        state.north_just_pressed = gp.just_pressed(GamepadButton::North);
        state.lb_just_pressed = gp.just_pressed(GamepadButton::LeftTrigger);
        state.rb_pressed = gp.pressed(GamepadButton::RightTrigger);
        state.rb_just_pressed = gp.just_pressed(GamepadButton::RightTrigger);
        state.start_just_pressed = gp.just_pressed(GamepadButton::Start);
        state.select_just_pressed = gp.just_pressed(GamepadButton::Select);

        state.dpad_up_just = gp.just_pressed(GamepadButton::DPadUp);
        state.dpad_down_just = gp.just_pressed(GamepadButton::DPadDown);
        state.dpad_left_just = gp.just_pressed(GamepadButton::DPadLeft);
        state.dpad_right_just = gp.just_pressed(GamepadButton::DPadRight);

        update_nav_from_sticks_and_dpad(&mut state);
        return;
    }

    // 2. Zero-dependency Linux `/dev/input/js0` fallback (skipped in cfg!(test)!)
    #[cfg(all(target_os = "linux", not(feature = "gamepad")))]
    if !cfg!(test) {
        if poll_linux_js_device(dt, &mut linux_js, &mut state) {
            update_nav_from_sticks_and_dpad(&mut state);
            return;
        }
    }
    let _ = &mut linux_js;

    // No controller connected -> clear transient edges cleanly
    let prev_rt = state.prev_rt_pressed;
    let nav_cd = state.nav_repeat_cooldown;
    *state = GamepadFrameState::default();
    state.prev_rt_pressed = prev_rt;
    state.nav_repeat_cooldown = nav_cd;
}

fn update_nav_from_sticks_and_dpad(state: &mut GamepadFrameState) {
    let stick_nav = state.nav_repeat_cooldown <= 0.0 && state.left_stick.length() > 0.60;
    state.nav_up = state.dpad_up_just || (stick_nav && state.left_stick.y > 0.55);
    state.nav_down = state.dpad_down_just || (stick_nav && state.left_stick.y < -0.55);
    state.nav_left = state.dpad_left_just || (stick_nav && state.left_stick.x < -0.55);
    state.nav_right = state.dpad_right_just || (stick_nav && state.left_stick.x > 0.55);
    if stick_nav && (state.nav_up || state.nav_down || state.nav_left || state.nav_right) {
        state.nav_repeat_cooldown = 0.22;
    }
}

#[cfg(all(target_os = "linux", not(feature = "gamepad")))]
fn poll_linux_js_device(
    dt: f32,
    js: &mut LinuxJsFallback,
    state: &mut GamepadFrameState,
) -> bool {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;

    if js.file.is_none() {
        js.retry_timer -= dt;
        if js.retry_timer > 0.0 {
            return false;
        }
        js.retry_timer = 1.5;
        // O_NONBLOCK = 0o4000 on Linux
        let opened = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(0o4000)
            .open("/dev/input/js0")
            .ok();
        if let Some(f) = opened {
            js.file = Some(f);
            js.axes = [0.0; 8];
            js.axes[2] = -1.0; // LT resting
            js.axes[5] = -1.0; // RT resting
            js.buttons = [false; 16];
            js.prev_buttons = [false; 16];
            js.prev_dpad = [false; 4];
        } else {
            return false;
        }
    }

    js.prev_buttons = js.buttons;
    let mut disconnected = false;
    if let Some(ref mut f) = js.file {
        let mut buf = [0u8; 8];
        for _ in 0..64 {
            match f.read(&mut buf) {
                Ok(8) => {
                    let value = i16::from_le_bytes([buf[4], buf[5]]);
                    let ev_type = buf[6] & !0x80; // strip JS_EVENT_INIT
                    let number = buf[7] as usize;
                    if ev_type == 1 && number < js.buttons.len() {
                        js.buttons[number] = value != 0;
                    } else if ev_type == 2 && number < js.axes.len() {
                        js.axes[number] = (value as f32 / 32767.0).clamp(-1.0, 1.0);
                    }
                }
                Ok(_) => break,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => {
                    disconnected = true;
                    break;
                }
            }
        }
    }
    if disconnected {
        js.file = None;
        return false;
    }

    // Standard Linux xpad / Xbox / DualSense js0 mapping:
    // Axes: 0=LX, 1=LY(down+), 2=LT(-1..1), 3=RX, 4=RY(down+), 5=RT(-1..1), 6=DpadX, 7=DpadY(down+)
    // Buttons: 0=A, 1=B, 2=X, 3=Y, 4=LB, 5=RB, 6=Select, 7=Start
    state.connected = true;
    state.left_stick = apply_deadzone(Vec2::new(js.axes[0], -js.axes[1]), 0.16);
    let prev_r = state.right_stick;
    state.prev_right_stick = prev_r;
    state.right_stick = apply_deadzone(Vec2::new(js.axes[3], -js.axes[4]), 0.18);

    let flick_thresh = 0.72;
    let prev_thresh = 0.45;
    state.right_flick_left = state.right_stick.x < -flick_thresh && prev_r.x >= -prev_thresh;
    state.right_flick_right = state.right_stick.x > flick_thresh && prev_r.x <= prev_thresh;
    state.right_flick_up = state.right_stick.y > flick_thresh && prev_r.y <= prev_thresh;
    state.right_flick_down = state.right_stick.y < -flick_thresh && prev_r.y >= -prev_thresh;

    state.lt = ((js.axes[2] + 1.0) * 0.5).clamp(0.0, 1.0);
    state.rt = ((js.axes[5] + 1.0) * 0.5).clamp(0.0, 1.0);
    state.lt_pressed = state.lt > 0.35;
    state.rt_pressed = state.rt > 0.35;
    state.rt_just_pressed = state.rt_pressed && !state.prev_rt_pressed;
    state.prev_rt_pressed = state.rt_pressed;

    let jp = |i: usize| js.buttons[i] && !js.prev_buttons[i];
    state.south_pressed = js.buttons[0];
    state.south_just_pressed = jp(0);
    state.east_just_pressed = jp(1);
    state.west_just_pressed = jp(2);
    state.north_just_pressed = jp(3);
    state.lb_just_pressed = jp(4);
    state.rb_pressed = js.buttons[5];
    state.rb_just_pressed = jp(5);
    state.select_just_pressed = jp(6);
    state.start_just_pressed = jp(7);

    let cur_dpad = [
        js.axes[7] < -0.5,
        js.axes[7] > 0.5,
        js.axes[6] < -0.5,
        js.axes[6] > 0.5,
    ];
    state.dpad_up_just = cur_dpad[0] && !js.prev_dpad[0];
    state.dpad_down_just = cur_dpad[1] && !js.prev_dpad[1];
    state.dpad_left_just = cur_dpad[2] && !js.prev_dpad[2];
    state.dpad_right_just = cur_dpad[3] && !js.prev_dpad[3];
    js.prev_dpad = cur_dpad;

    true
}

fn emit_gameplay_rumble_feedback(
    mut ragdoll_reader: MessageReader<ActivateRagdollMessage>,
    mut kick_reader: MessageReader<KickBallMessage>,
    mut flag_reader: MessageReader<PenaltyFlagThrownMessage>,
    mut rumble_writer: MessageWriter<RumbleFeedbackMessage>,
) {
    let mut big_hit = false;
    for msg in ragdoll_reader.read() {
        if msg.impact.is_some() {
            big_hit = true;
        }
    }
    if big_hit {
        rumble_writer.write(RumbleFeedbackMessage {
            strong: 0.78,
            weak: 0.42,
            duration_secs: 0.22,
        });
    }
    if kick_reader.read().count() > 0 {
        rumble_writer.write(RumbleFeedbackMessage {
            strong: 0.45,
            weak: 0.25,
            duration_secs: 0.14,
        });
    }
    if flag_reader.read().count() > 0 {
        rumble_writer.write(RumbleFeedbackMessage {
            strong: 0.25,
            weak: 0.65,
            duration_secs: 0.18,
        });
    }
}

fn dispatch_rumble_requests(
    mut reader: MessageReader<RumbleFeedbackMessage>,
    gamepads: Query<Entity, With<Gamepad>>,
    mut rumble_out: Option<MessageWriter<GamepadRumbleRequest>>,
) {
    let Some(ref mut writer) = rumble_out else {
        reader.clear();
        return;
    };
    for msg in reader.read() {
        for gp_entity in &gamepads {
            writer.write(GamepadRumbleRequest::Add {
                gamepad: gp_entity,
                intensity: GamepadRumbleIntensity {
                    strong_motor: msg.strong.clamp(0.0, 1.0),
                    weak_motor: msg.weak.clamp(0.0, 1.0),
                },
                duration: Duration::from_secs_f32(msg.duration_secs.clamp(0.04, 1.0)),
            });
        }
    }
}
