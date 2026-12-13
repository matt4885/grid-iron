#![allow(clippy::too_many_arguments, clippy::type_complexity)]

mod audio;
mod ball;
mod camera;
mod field;
mod gamepad;
mod grass;
mod hud;
mod input;
mod kicking;
mod midfield;
mod officials;
mod officiating;
mod play;
mod player;
mod replay;
mod season_ui;
mod settings;
mod setup;
mod weather;

use avian3d::prelude::*;
use bevy::prelude::*;

use crate::audio::GridironAudioPlugin;
use crate::ball::BallPlugin;
use crate::camera::CameraPlugin;
use crate::field::FieldPlugin;
use crate::gamepad::GamepadInputPlugin;
use crate::hud::HudPlugin;
use crate::input::InputPlugin;
use crate::kicking::KickingPlugin;
use crate::officials::OfficialsPlugin;
use crate::officiating::OfficiatingPlugin;
use crate::play::PlayPlugin;
use crate::player::{PlayPhase, PlayerPlugin};
use crate::replay::PauseReplayPlugin;
use crate::season_ui::SeasonPlugin;
use crate::settings::{GameSettings, SettingsPlugin};
use crate::setup::MatchSetupPlugin;
use crate::weather::WeatherPlugin;

fn resolve_assets_dir() -> String {
    if std::path::Path::new("assets").is_dir() {
        std::fs::canonicalize("assets")
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "assets".to_string())
    } else {
        "../../assets".to_string()
    }
}

fn main() {
    let initial_settings = GameSettings::load_or_default();
    let initial_window = initial_settings.initial_window();

    App::new()
        .add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(initial_window),
                    ..default()
                })
                .set(AssetPlugin {
                    file_path: resolve_assets_dir(),
                    ..default()
                }),
        )
        .insert_resource(initial_settings)
        .add_plugins(PhysicsPlugins::default())
        .init_state::<PlayPhase>()
        .add_plugins((
            FieldPlugin,
            WeatherPlugin,
            GridironAudioPlugin,
            PlayerPlugin,
            BallPlugin,
            KickingPlugin,
            OfficiatingPlugin,
            OfficialsPlugin,
            PlayPlugin,
        ))
        .add_plugins((
            CameraPlugin,
            GamepadInputPlugin,
            InputPlugin,
            HudPlugin,
            PauseReplayPlugin,
            SettingsPlugin,
            SeasonPlugin,
            MatchSetupPlugin,
        ))
        .run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::play::SnapBallMessage;
    use bevy::gizmos::GizmoPlugin;
    use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
    use bevy::state::app::StatesPlugin;
    use bevy::window::CursorOptions;
    use gridiron_core::{GameRulesState, TeamSide};

    /// Verifies all plugins initialize cleanly across MatchSetup -> PreSnap (Kickoff & Scrimmage) -> LivePlay
    /// with zero ECS query conflicts or missing resources.
    #[test]
    fn app_schedules_initialize_and_tick_cleanly() {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            bevy::transform::TransformPlugin,
            StatesPlugin,
            bevy::diagnostic::DiagnosticsPlugin,
            AssetPlugin::default(),
            GizmoPlugin,
            PhysicsPlugins::default(),
        ))
        .init_asset::<Mesh>()
        .init_asset::<StandardMaterial>()
        .init_asset::<WorldAsset>()
        .init_asset::<Gltf>()
        .init_asset::<AnimationGraph>()
        .init_asset::<AnimationClip>()
        .init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>()
        .init_resource::<ClearColor>()
        .init_resource::<GlobalAmbientLight>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<AccumulatedMouseMotion>()
        .init_resource::<AccumulatedMouseScroll>()
        .init_state::<PlayPhase>()
        .add_plugins((
            FieldPlugin,
            WeatherPlugin,
            GridironAudioPlugin,
            PlayerPlugin,
            BallPlugin,
            KickingPlugin,
            OfficiatingPlugin,
            OfficialsPlugin,
            PlayPlugin,
        ))
        .add_plugins((
            CameraPlugin,
            GamepadInputPlugin,
            InputPlugin,
            HudPlugin,
            PauseReplayPlugin,
            SettingsPlugin,
            SeasonPlugin,
            MatchSetupPlugin,
        ));

        app.world_mut().spawn(CursorOptions::default());
        app.finish();
        app.cleanup();

        // 1. Tick MatchSetup
        app.update();
        app.update();

        // 2. Enter PreSnap on Opening Kickoff
        app.world_mut()
            .resource_mut::<NextState<PlayPhase>>()
            .set(PlayPhase::PreSnap);
        app.update();
        app.update();

        // 3. Switch to Scrimmage and Snap -> LivePlay!
        app.world_mut().resource_mut::<crate::field::MatchState>().rules =
            GameRulesState::scrimmage_at(TeamSide::Home, 25.0);
        // 5. Exercise OfficiatingEngine double-forward-pass flag path!
        app.world_mut()
            .write_message(crate::officiating::OfficiatingEventMessage(
                gridiron_core::PlayEvent::PassThrown {
                    thrower_team: TeamSide::Home,
                    from_offense_yard: 22.0,
                    is_forward: true,
                    play_time: 1.0,
                    world_pos: [0.0, 1.5, -20.0],
                    ol_max_yard_past_los: 0.3,
                },
            ));
        app.world_mut()
            .write_message(crate::officiating::OfficiatingEventMessage(
                gridiron_core::PlayEvent::PassThrown {
                    thrower_team: TeamSide::Home,
                    from_offense_yard: 24.0,
                    is_forward: true,
                    play_time: 2.0,
                    world_pos: [2.0, 1.5, -18.0],
                    ol_max_yard_past_los: 0.3,
                },
            ));
        app.update();
        assert!(
            app.world()
                .resource::<crate::officiating::OfficiatingState>()
                .ledger
                .has_live_flags(),
            "Double forward pass must throw an officiating flag"
        );

        app.world_mut().write_message(crate::play::ResetFormationMessage);
        app.update();
        app.world_mut().write_message(SnapBallMessage);
        for _ in 0..5 {
            app.update();
        }

        // 4. Exercise ActivateRagdollMessage -> DeactivateRagdollMessage -> ResetFormationMessage!
        if let Some(ctrl) = app.world().resource::<crate::player::ControlState>().controlled {
            app.world_mut()
                .write_message(crate::player::ragdoll::ActivateRagdollMessage {
                    player: ctrl,
                    initial_vel: Vec3::new(0.0, 0.0, 5.0),
                    impact: Some((Vec3::new(0.0, 40.0, -400.0), 0.55)),
                    touched_by_opponent: false,
                });
            app.update();
            app.world_mut()
                .write_message(crate::player::ragdoll::DeactivateRagdollMessage { player: ctrl });
            app.update();
        }
        // 5. Exercise OfficiatingEngine double-forward-pass flag path!
        app.world_mut()
            .write_message(crate::officiating::OfficiatingEventMessage(
                gridiron_core::PlayEvent::PassThrown {
                    thrower_team: TeamSide::Home,
                    from_offense_yard: 22.0,
                    is_forward: true,
                    play_time: 1.0,
                    world_pos: [0.0, 1.5, -20.0],
                    ol_max_yard_past_los: 0.3,
                },
            ));
        app.world_mut()
            .write_message(crate::officiating::OfficiatingEventMessage(
                gridiron_core::PlayEvent::PassThrown {
                    thrower_team: TeamSide::Home,
                    from_offense_yard: 24.0,
                    is_forward: true,
                    play_time: 2.0,
                    world_pos: [2.0, 1.5, -18.0],
                    ol_max_yard_past_los: 0.3,
                },
            ));
        app.update();
        assert!(
            app.world()
                .resource::<crate::officiating::OfficiatingState>()
                .ledger
                .has_live_flags(),
            "Double forward pass must throw an officiating flag"
        );

        app.world_mut().write_message(crate::play::ResetFormationMessage);
        app.update();

        // 6. Verify single-team defense lock, CPU pre-snap cadence (no instant snap!), & First-Person rig hiding!
        app.world_mut().resource_mut::<crate::field::MatchState>().rules =
            GameRulesState::scrimmage_at(TeamSide::Away, 35.0);
        app.world_mut()
            .resource_mut::<NextState<PlayPhase>>()
            .set(PlayPhase::PreSnap);
        app.update();
        app.update();

        let ctrl_e = app
            .world()
            .resource::<crate::player::ControlState>()
            .controlled
            .expect("user should control a Home defender when Away has possession");
        let ctrl_player = app
            .world()
            .get::<crate::player::FootballPlayer>(ctrl_e)
            .expect("controlled entity should be a FootballPlayer");
        assert_eq!(
            ctrl_player.team,
            TeamSide::Home,
            "User locked to Home must stay on Home (Defense) when Away has possession"
        );
        assert!(
            !ctrl_player.name.is_empty() && ctrl_player.overall >= 70,
            "Spawned players must receive real PGFL names and overall ratings"
        );
        assert_eq!(
            *app.world().resource::<State<PlayPhase>>().get(),
            PlayPhase::PreSnap,
            "CPU offense must NOT snap immediately on frame 0 while defender is getting set"
        );
        assert!(
            app.world()
                .resource::<crate::play::CpuCoordinatorState>()
                .snap_timer
                > 3.0,
            "CPU offense should give the human defender a full pre-snap cadence window"
        );

        // Switch into First-Person and verify the controlled player's rig hides cleanly
        app.world_mut().resource_mut::<crate::camera::CameraRig>().mode =
            crate::camera::CameraMode::FirstPerson;
        app.update();
        let ctrl_rig_vis = app
            .world_mut()
            .query::<(&crate::player::mesh::FirstPersonPlayerRig, &Visibility)>()
            .iter(app.world())
            .find(|(rig, _)| rig.owner == ctrl_e)
            .map(|(_, vis)| *vis)
            .expect("controlled player should have a FirstPersonPlayerRig child");
        assert_eq!(
            ctrl_rig_vis,
            Visibility::Hidden,
            "Controlled player's rig must hide in First-Person mode so eyes/helmet never clip"
        );

        // Switch back to Third-Person and verify rig immediately reappears
        app.world_mut().resource_mut::<crate::camera::CameraRig>().mode =
            crate::camera::CameraMode::ThirdPerson;
        app.update();
        let ctrl_rig_vis_3p = app
            .world_mut()
            .query::<(&crate::player::mesh::FirstPersonPlayerRig, &Visibility)>()
            .iter(app.world())
            .find(|(rig, _)| rig.owner == ctrl_e)
            .map(|(_, vis)| *vis)
            .unwrap();
        assert_eq!(
            ctrl_rig_vis_3p,
            Visibility::Inherited,
            "Controlled player's rig must restore in Third-Person mode"
        );

        // 7. Exercise PlayCall huddle (3rd-Person huddle dock + 1st-Person QB Wrist Coach!) -> Break Huddle -> PreSnap!
        app.world_mut().resource_mut::<crate::field::MatchState>().rules =
            GameRulesState::scrimmage_at(TeamSide::Home, 35.0);
        app.world_mut().resource_mut::<crate::camera::CameraRig>().mode =
            crate::camera::CameraMode::ThirdPerson;
        app.world_mut()
            .resource_mut::<NextState<PlayPhase>>()
            .set(PlayPhase::PlayCall);
        app.update();
        app.update();

        // In 3rd Person PlayCall: 22 players spawned in huddle, dock UI active, 3D wrist arm hidden
        let huddle_count = app
            .world_mut()
            .query::<&crate::player::FootballPlayer>()
            .iter(app.world())
            .count();
        assert_eq!(huddle_count, 22, "PlayCall must spawn all 22 players into their huddles");
        let is_fp_ui_3p = app
            .world_mut()
            .query::<&crate::hud::playbook_ui::PlayCallUiRoot>()
            .single(app.world())
            .expect("PlayCall UI root should spawn in 3rd Person")
            .layout_is_first_person;
        assert!(!is_fp_ui_3p, "3rd Person PlayCall should use the huddle dock layout");
        let wrist_arm_vis_3p = *app
            .world_mut()
            .query_filtered::<&Visibility, With<crate::camera::FirstPersonWristCoachRig>>()
            .single(app.world())
            .unwrap();
        assert_eq!(wrist_arm_vis_3p, Visibility::Hidden);

        // Switch to First-Person right inside the huddle -> QB Wrist Coach UI + 3D forearm appear!
        app.world_mut().resource_mut::<crate::camera::CameraRig>().mode =
            crate::camera::CameraMode::FirstPerson;
        app.update();
        app.update();
        let is_fp_ui_1p = app
            .world_mut()
            .query::<&crate::hud::playbook_ui::PlayCallUiRoot>()
            .single(app.world())
            .expect("PlayCall UI root should rebuild for First-Person Wrist Coach")
            .layout_is_first_person;
        assert!(is_fp_ui_1p, "First-Person PlayCall should display the QB Wrist Coach layout");
        let wrist_arm_vis_1p = *app
            .world_mut()
            .query_filtered::<&Visibility, With<crate::camera::FirstPersonWristCoachRig>>()
            .single(app.world())
            .unwrap();
        assert_eq!(
            wrist_arm_vis_1p,
            Visibility::Inherited,
            "3D QB forearm + wrist coach rig must be visible in First-Person PlayCall"
        );

        // Select play & break the huddle -> players receive HuddleBreakTarget and jog to positions!
        app.world_mut()
            .resource_mut::<crate::play::HuddleBreakState>()
            .pending_break_from_huddle = true;
        app.world_mut()
            .resource_mut::<NextState<PlayPhase>>()
            .set(PlayPhase::PreSnap);
        app.update();
        app.update();
        assert!(
            app.world()
                .resource::<crate::play::HuddleBreakState>()
                .active,
            "Selecting a play from the huddle must start the break-the-huddle jog to formation"
        );
        let break_targets: Vec<(Entity, bool)> = app
            .world_mut()
            .query::<(Entity, &crate::player::HuddleBreakTarget)>()
            .iter(app.world())
            .map(|(e, bt)| (e, bt.user_controlled))
            .collect();
        assert_eq!(break_targets.len(), 22, "All 22 players must have huddle break targets");
        let ctrl_e_huddle = app
            .world()
            .resource::<crate::player::ControlState>()
            .controlled
            .expect("QB must be controlled when breaking the huddle");
        assert!(
            break_targets
                .iter()
                .any(|&(e, user_ctrl)| e == ctrl_e_huddle && user_ctrl),
            "Human-controlled player must walk manually (user_controlled = true)"
        );
        assert_eq!(
            break_targets.iter().filter(|&&(_, uc)| !uc).count(),
            21,
            "All 21 AI players must jog automatically to their spots"
        );

        // Verify the human player is NOT auto-moved when no WASD input is pressed
        let qb_pos_before = app
            .world()
            .get::<Transform>(ctrl_e_huddle)
            .unwrap()
            .translation;
        for _ in 0..4 {
            app.update();
        }
        let qb_pos_after = app
            .world()
            .get::<Transform>(ctrl_e_huddle)
            .unwrap()
            .translation;
        assert!(
            qb_pos_before.distance(qb_pos_after) < 0.05,
            "Human-controlled player must NOT be moved automatically after breaking the huddle"
        );

        // Hold W to walk forward out of the huddle, then settle while W is STILL held ->
        // intent & velocity must clear cleanly so the offensive player does NOT keep walking!
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyW);
        app.update();
        let intent_walking = app
            .world()
            .get::<crate::player::PlayerControlIntent>(ctrl_e_huddle)
            .unwrap()
            .move_dir;
        assert!(
            intent_walking.length() > 0.5,
            "Holding W during huddle break must produce non-zero movement intent"
        );

        // Skip-to-set while W is still pressed settles everyone cleanly onto their marks
        app.world_mut()
            .write_message(crate::play::SkipHuddleBreakMessage);
        app.update();
        assert!(
            !app.world()
                .resource::<crate::play::HuddleBreakState>()
                .active,
            "SkipHuddleBreakMessage must finish the huddle break immediately"
        );
        // Release W and run FixedUpdate + Update ticks: QB must remain stationary (no runaway walk!)
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::KeyW);
        for _ in 0..4 {
            app.world_mut().run_schedule(FixedUpdate);
            app.update();
        }
        let intent_after_skip = app
            .world()
            .get::<crate::player::PlayerControlIntent>(ctrl_e_huddle)
            .unwrap()
            .move_dir;
        let vel_after_skip = app
            .world()
            .get::<LinearVelocity>(ctrl_e_huddle)
            .unwrap()
            .0;
        assert!(
            intent_after_skip.length() < 0.01 && Vec2::new(vel_after_skip.x, vel_after_skip.z).length() < 0.05,
            "Offensive player must stop cleanly after SkipHuddleBreak while W was held: intent={intent_after_skip:?} vel={vel_after_skip:?}"
        );

        // Now test natural arrival: re-enter PlayCall -> break huddle -> walk into arrival radius
        // while holding W with AI already settled -> character must plant and NOT keep walking!
        app.world_mut()
            .resource_mut::<NextState<PlayPhase>>()
            .set(PlayPhase::PlayCall);
        app.update();
        app.update();
        app.world_mut()
            .resource_mut::<crate::play::HuddleBreakState>()
            .pending_break_from_huddle = true;
        app.world_mut()
            .resource_mut::<NextState<PlayPhase>>()
            .set(PlayPhase::PreSnap);
        app.update();
        app.update();

        let ctrl_e_arrive = app
            .world()
            .resource::<crate::player::ControlState>()
            .controlled
            .expect("QB must be controlled on second huddle break");
        // Mark all AI players arrived and place user inside the 0.85m arrival ring while holding W
        let user_dest = app
            .world()
            .get::<crate::player::HuddleBreakTarget>(ctrl_e_arrive)
            .unwrap()
            .dest;
        {
            let mut q = app
                .world_mut()
                .query::<(Entity, &mut crate::player::HuddleBreakTarget)>();
            for (e, mut bt) in q.iter_mut(app.world_mut()) {
                if e != ctrl_e_arrive {
                    bt.arrived = true;
                }
            }
        }
        {
            let mut tf = app.world_mut().get_mut::<Transform>(ctrl_e_arrive).unwrap();
            tf.translation.x = user_dest.x;
            tf.translation.z = user_dest.z;
        }
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyW);
        app.update();
        app.world_mut().run_schedule(FixedUpdate);
        app.update();
        assert!(
            !app.world()
                .resource::<crate::play::HuddleBreakState>()
                .active,
            "Huddle break must complete once user enters their mark and all AI have arrived"
        );
        // Even if W is STILL held on the arrival frame, then released, QB must not walk forward!
        for _ in 0..4 {
            app.world_mut().run_schedule(FixedUpdate);
            app.update();
        }
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::KeyW);
        for _ in 0..4 {
            app.world_mut().run_schedule(FixedUpdate);
            app.update();
        }
        let intent_after_arrive = app
            .world()
            .get::<crate::player::PlayerControlIntent>(ctrl_e_arrive)
            .unwrap()
            .move_dir;
        let vel_after_arrive = app
            .world()
            .get::<LinearVelocity>(ctrl_e_arrive)
            .unwrap()
            .0;
        assert!(
            intent_after_arrive.length() < 0.01
                && Vec2::new(vel_after_arrive.x, vel_after_arrive.z).length() < 0.05,
            "Offensive player must NOT keep walking forward after arriving at their mark while holding W: intent={intent_after_arrive:?} vel={vel_after_arrive:?}"
        );

        // Verify switching defenders mid-walk in PreSnap clears the previous defender's intent
        app.world_mut().resource_mut::<crate::field::MatchState>().rules =
            GameRulesState::scrimmage_at(TeamSide::Away, 35.0);
        app.world_mut().write_message(crate::play::ResetFormationMessage);
        app.update();
        app.update();
        let def_a = app
            .world()
            .resource::<crate::player::ControlState>()
            .controlled
            .expect("User must control a defender when Away has possession");
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyW);
        app.update();
        assert!(
            app.world()
                .get::<crate::player::PlayerControlIntent>(def_a)
                .unwrap()
                .move_dir
                .length()
                > 0.5,
            "Controlled defender must respond to W during PreSnap shift"
        );
        // Switch to another defender while W is still pressed
        let def_b = app
            .world_mut()
            .query::<(Entity, &crate::player::FootballPlayer)>()
            .iter(app.world())
            .find(|(e, p)| *e != def_a && p.team == TeamSide::Home)
            .map(|(e, _)| e)
            .expect("Another Home defender must exist");
        app.world_mut()
            .resource_mut::<crate::player::ControlState>()
            .controlled = Some(def_b);
        app.update();
        assert!(
            app.world()
                .get::<crate::player::PlayerControlIntent>(def_a)
                .unwrap()
                .move_dir
                .length()
                < 0.01,
            "Previously controlled defender must immediately stop walking after switching players in PreSnap"
        );
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::KeyW);

        // 8. Exercise PostGame broadcast screen
        app.world_mut()
            .resource_mut::<crate::field::MatchState>()
            .rules
            .snap_kind = gridiron_core::SnapKind::GameOver;
        app.update();
        app.update();

        // 9. Exercise Pre-Snap Chess (Flip Play, Hot Route, Motion, Defense Adjust, Audible)
        app.world_mut().resource_mut::<crate::field::MatchState>().rules =
            GameRulesState::scrimmage_at(TeamSide::Home, 30.0);
        app.world_mut().write_message(crate::play::ResetFormationMessage);
        app.update();
        app.update();
        app.world_mut().write_message(crate::play::FlipPlayMessage);
        app.update();
        assert!(
            app.world()
                .resource::<crate::field::MatchState>()
                .play_flipped,
            "FlipPlayMessage must toggle MatchState.play_flipped"
        );
        app.world_mut().write_message(crate::play::SkipHuddleBreakMessage);
        app.update();
        app.world_mut()
            .write_message(crate::play::ApplyHotRouteMessage {
                slot_index: 8,
                route: gridiron_core::HotRouteKind::Slant,
            });
        app.world_mut()
            .write_message(crate::play::TriggerMotionMessage);
        app.world_mut()
            .write_message(crate::play::ApplyDefenseAdjustMessage {
                kind: crate::play::DefenseAdjustKind::Press,
            });
        app.update();
        app.update();

        // 10. Exercise LivePlay Skill Moves + Instant Replay Capture + Pause/Restore Cycle!
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(40),
        ));
        app.world_mut().write_message(SnapBallMessage);
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<PlayPhase>>().get(),
            PlayPhase::LivePlay,
            "SnapBallMessage must transition to PlayPhase::LivePlay"
        );
        if let Some(qb) = app.world().resource::<crate::player::ControlState>().controlled {
            if let Some(mut intent) = app
                .world_mut()
                .get_mut::<crate::player::PlayerControlIntent>(qb)
            {
                intent.requested_skill_move = Some(crate::player::SkillMoveKind::JukeLeft);
            }
        }
        // Advance several 40ms frames to populate ReplayBuffer and run FixedUpdate skill move
        for _ in 0..8 {
            app.update();
        }
        assert!(
            app.world()
                .resource::<crate::replay::ReplayBuffer>()
                .is_available(),
            "ReplayBuffer must capture live frames during LivePlay"
        );
        // Transition Running -> Paused -> InstantReplay -> Running cleanly!
        // First set FirstPerson mode so we verify the controlled player's rig becomes visible in replay.
        app.world_mut().resource_mut::<crate::camera::CameraRig>().mode =
            crate::camera::CameraMode::FirstPerson;
        app.world_mut()
            .resource_mut::<NextState<crate::replay::GamePauseState>>()
            .set(crate::replay::GamePauseState::Paused);
        app.update();
        assert!(app.world().resource::<Time<Virtual>>().is_paused());
        app.world_mut()
            .resource_mut::<NextState<crate::replay::GamePauseState>>()
            .set(crate::replay::GamePauseState::InstantReplay);
        app.update();
        app.update();
        {
            let mut rigs = app
                .world_mut()
                .query::<(&crate::player::mesh::FirstPersonPlayerRig, &Visibility)>();
            for (_, vis) in rigs.iter(app.world()) {
                assert_eq!(
                    *vis,
                    Visibility::Inherited,
                    "All 22 player rigs (including controlled FP player) must be visible during Instant Replay"
                );
            }
        }
        app.world_mut()
            .resource_mut::<NextState<crate::replay::GamePauseState>>()
            .set(crate::replay::GamePauseState::Running);
        app.update();
        assert!(!app.world().resource::<Time<Virtual>>().is_paused());

        // 10b. Verify Instant Replay STILL places all 22 players after PlayCall despawns & respawns them
        // 40 yards downfield, and restores them cleanly on exit!
        let recorded_frame0_positions: Vec<Vec3> = app
            .world()
            .resource::<crate::replay::ReplayBuffer>()
            .frames
            .front()
            .expect("ReplayBuffer still holds last play frames")
            .players
            .iter()
            .map(|p| p.root_tf.translation)
            .collect();
        let recorded_old_entities: std::collections::HashSet<Entity> = app
            .world()
            .resource::<crate::replay::ReplayBuffer>()
            .frames
            .front()
            .unwrap()
            .players
            .iter()
            .map(|p| p.entity)
            .collect();
        assert_eq!(recorded_frame0_positions.len(), 22);

        app.world_mut().resource_mut::<crate::field::MatchState>().rules =
            GameRulesState::scrimmage_at(TeamSide::Home, 65.0);
        app.world_mut()
            .resource_mut::<NextState<PlayPhase>>()
            .set(PlayPhase::PlayCall);
        app.update();
        app.update();
        app.world_mut()
            .resource_mut::<NextState<PlayPhase>>()
            .set(PlayPhase::PreSnap);
        app.update();
        app.update();

        // Confirm all 22 live players are brand-new entities (the original entities were despawned!)
        let presnap_positions: std::collections::HashMap<Entity, Vec3> = {
            let mut q = app
                .world_mut()
                .query_filtered::<(Entity, &Transform), With<crate::player::FootballPlayer>>();
            let map: std::collections::HashMap<Entity, Vec3> = q
                .iter(app.world())
                .map(|(e, tf)| (e, tf.translation))
                .collect();
            assert_eq!(map.len(), 22);
            for e in map.keys() {
                assert!(
                    !recorded_old_entities.contains(e),
                    "PlayCall must have respawned fresh player entities"
                );
            }
            map
        };

        // Enter Instant Replay from PreSnap and pause at frame 0 so positions are deterministic
        app.world_mut()
            .resource_mut::<NextState<crate::replay::GamePauseState>>()
            .set(crate::replay::GamePauseState::InstantReplay);
        app.update();
        app.world_mut()
            .resource_mut::<crate::replay::ReplayPlaybackState>()
            .paused = true;
        app.world_mut()
            .resource_mut::<crate::replay::ReplayPlaybackState>()
            .cursor_secs = 0.0;
        app.update();

        assert_eq!(
            app.world()
                .resource::<crate::replay::ReplayPlaybackState>()
                .player_bindings
                .len(),
            22,
            "All 22 respawned players must bind to the recorded replay"
        );
        {
            let mut q = app.world_mut().query_filtered::<(
                &Transform,
                &GlobalTransform,
                &avian3d::prelude::Position,
            ), With<crate::player::FootballPlayer>>();
            let live_replay_gtfs: Vec<Vec3> = q
                .iter(app.world())
                .map(|(tf, gtf, phys_pos)| {
                    assert!(
                        tf.translation.distance(gtf.translation()) < 0.01,
                        "GlobalTransform must reflect replay Transform: tf={:?}, gtf={:?}",
                        tf.translation,
                        gtf.translation()
                    );
                    assert!(
                        tf.translation.distance(phys_pos.0) < 0.01,
                        "Avian Position must stay synced with replay Transform: tf={:?}, pos={:?}",
                        tf.translation,
                        phys_pos.0
                    );
                    gtf.translation()
                })
                .collect();
            assert_eq!(live_replay_gtfs.len(), 22);
            for rec_pos in &recorded_frame0_positions {
                assert!(
                    live_replay_gtfs
                        .iter()
                        .any(|live_p| live_p.distance(*rec_pos) < 0.05),
                    "Recorded replay player at {rec_pos:?} must be rendered on the field!"
                );
            }
        }

        // Exit Instant Replay and verify all 22 live players return cleanly to their PreSnap spots!
        app.world_mut()
            .resource_mut::<NextState<crate::replay::GamePauseState>>()
            .set(crate::replay::GamePauseState::Running);
        app.update();
        {
            let mut q = app
                .world_mut()
                .query_filtered::<(Entity, &Transform, &avian3d::prelude::Position), With<crate::player::FootballPlayer>>();
            for (e, tf, phys_pos) in q.iter(app.world()) {
                let expected = presnap_positions[&e];
                assert!(
                    tf.translation.distance(expected) < 0.25,
                    "Player {e:?} must restore to PreSnap pos {expected:?}, got {:?}",
                    tf.translation
                );
                assert!(
                    phys_pos.0.distance(expected) < 0.25,
                    "Player {e:?} Avian Position must restore to PreSnap pos {expected:?}, got {:?}",
                    phys_pos.0
                );
            }
        }

        // 11. Exercise PGFL SeasonHub -> Season Match -> PostGame Commit -> SeasonHub!
        app.world_mut()
            .resource_mut::<NextState<PlayPhase>>()
            .set(PlayPhase::SeasonHub);
        app.update();
        app.update();
        let league_clone = app
            .world()
            .resource::<crate::field::MatchState>()
            .league
            .clone();
        let season = gridiron_core::SeasonState::new(
            &league_clone,
            league_clone.teams[0].id.clone(),
            gridiron_core::MatchConfig::default(),
            777,
        );
        {
            let mut sess = app
                .world_mut()
                .resource_mut::<crate::season_ui::ActiveSeasonSession>();
            sess.season = Some(season);
            sess.in_season_match = Some(crate::season_ui::SeasonMatchContext {
                game_idx: 0,
                committed: false,
            });
            sess.dirty = true;
        }
        app.update();
        // Finish season game in PreSnap GameOver -> PostGame commits score & advances Week 1 -> Week 2!
        app.world_mut()
            .resource_mut::<NextState<PlayPhase>>()
            .set(PlayPhase::PreSnap);
        {
            let mut ms = app.world_mut().resource_mut::<crate::field::MatchState>();
            ms.rules.home_score = 24;
            ms.rules.away_score = 24; // Regular-season tie!
            ms.rules.snap_kind = gridiron_core::SnapKind::GameOver;
        }
        app.update();
        app.update();
        let sess = app
            .world()
            .resource::<crate::season_ui::ActiveSeasonSession>();
        assert!(
            sess.in_season_match.as_ref().is_some_and(|c| c.committed),
            "Season PostGame must automatically commit match result"
        );
        assert_eq!(
            sess.season.as_ref().unwrap().current_week,
            1,
            "Season must advance from Week 1 (idx 0) to Week 2 (idx 1) after Week 1 completes"
        );
    }

    fn build_headless_sim_app() -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            bevy::transform::TransformPlugin,
            StatesPlugin,
            bevy::diagnostic::DiagnosticsPlugin,
            AssetPlugin::default(),
            GizmoPlugin,
            PhysicsPlugins::default(),
        ))
        .init_asset::<Mesh>()
        .init_asset::<StandardMaterial>()
        .init_asset::<WorldAsset>()
        .init_asset::<Gltf>()
        .init_asset::<AnimationGraph>()
        .init_asset::<AnimationClip>()
        .init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>()
        .init_resource::<ClearColor>()
        .init_resource::<GlobalAmbientLight>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<AccumulatedMouseMotion>()
        .init_resource::<AccumulatedMouseScroll>()
        .init_state::<PlayPhase>()
        .add_plugins((
            FieldPlugin,
            WeatherPlugin,
            GridironAudioPlugin,
            PlayerPlugin,
            BallPlugin,
            KickingPlugin,
            OfficiatingPlugin,
            OfficialsPlugin,
            PlayPlugin,
        ))
        .add_plugins((
            CameraPlugin,
            GamepadInputPlugin,
            InputPlugin,
            HudPlugin,
            PauseReplayPlugin,
            SettingsPlugin,
            SeasonPlugin,
            MatchSetupPlugin,
        ));
        app.world_mut().spawn(CursorOptions::default());
        app.finish();
        app.cleanup();
        app
    }

    fn advance_sim_frame(app: &mut App, dt_secs: f32) {
        let dur = std::time::Duration::from_secs_f32(dt_secs);
        // Manually step Time<Real> via ManualDuration so FixedUpdate & Avian3D advance deterministically!
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(dur));
        app.update();
    }

    #[test]
    fn pass_play_forms_horseshoe_pocket_and_runs_asymmetric_trench_combat() {
        use crate::player::{FootballPlayer, TrenchActionKind};
        use gridiron_core::{drive_direction, Position};
        use std::collections::HashSet;

        let mut app = build_headless_sim_app();
        app.world_mut()
            .resource_mut::<crate::player::ControlState>()
            .ai_takes_over_controlled = true;
        {
            let mut ms = app.world_mut().resource_mut::<crate::field::MatchState>();
            ms.rules = GameRulesState::scrimmage_at(TeamSide::Home, 35.0);
            ms.offensive_play_idx = ms
                .playbooks
                .scrimmage_offense_index_by_id("four_verticals")
                .expect("four_verticals must exist");
            ms.defensive_play_idx = ms
                .playbooks
                .scrimmage_defense_index_by_id("cover_2_zone")
                .expect("cover_2_zone must exist");
        }
        app.world_mut()
            .resource_mut::<NextState<PlayPhase>>()
            .set(PlayPhase::PreSnap);
        app.update();
        app.update();
        {
            let mut ms = app.world_mut().resource_mut::<crate::field::MatchState>();
            ms.offensive_play_idx = ms
                .playbooks
                .scrimmage_offense_index_by_id("four_verticals")
                .expect("four_verticals must exist");
            ms.defensive_play_idx = ms
                .playbooks
                .scrimmage_defense_index_by_id("cover_2_zone")
                .expect("cover_2_zone must exist");
        }
        app.world_mut()
            .resource_mut::<crate::play::CpuCoordinatorState>()
            .play_called_for_snap = true;
        app.world_mut()
            .write_message(crate::play::ResetFormationMessage);
        app.update();

        // Record OL Tackle starting Z before snap
        let drive_z = drive_direction(TeamSide::Home);
        let tackle_starts: Vec<(Entity, f32)> = {
            let mut q = app.world_mut().query::<(Entity, &FootballPlayer, &Transform)>();
            q.iter(app.world())
                .filter(|(_, p, _)| {
                    p.team == TeamSide::Home && matches!(p.position, Position::Lt | Position::Rt)
                })
                .map(|(e, _, tf)| (e, tf.translation.z))
                .collect()
        };
        assert_eq!(tackle_starts.len(), 2, "Must have LT and RT on pass play");

        // Snap the ball into LivePlay and simulate 2.4s at 60Hz!
        app.world_mut().write_message(SnapBallMessage);
        app.update();

        let mut ol_actions: HashSet<TrenchActionKind> = HashSet::new();
        let mut dl_actions: HashSet<TrenchActionKind> = HashSet::new();
        let mut max_tackle_drop_m = 0.0_f32;
        let mut min_ol_dl_dist = f32::MAX;
        let mut impact_count = 0usize;

        for _ in 0..144 {
            advance_sim_frame(&mut app, 1.0 / 60.0);
            if *app.world().resource::<State<PlayPhase>>().get() != PlayPhase::LivePlay {
                break;
            }
            let mut ol_pts = Vec::new();
            let mut dl_pts = Vec::new();
            let mut q = app.world_mut().query::<(Entity, &FootballPlayer, &Transform)>();
            for (e, p, tf) in q.iter(app.world()) {
                if p.position.is_offensive_line() {
                    ol_pts.push(tf.translation);
                    if p.trench_action != TrenchActionKind::None {
                        ol_actions.insert(p.trench_action);
                    }
                    if p.trench_impact_timer > 0.0 {
                        impact_count += 1;
                    }
                    if let Some(&(_, start_z)) = tackle_starts.iter().find(|&&(te, _)| te == e) {
                        let drop = (start_z - tf.translation.z) * drive_z;
                        max_tackle_drop_m = max_tackle_drop_m.max(drop);
                    }
                } else if p.position.is_defensive_line() {
                    dl_pts.push(tf.translation);
                    if p.trench_action != TrenchActionKind::None {
                        dl_actions.insert(p.trench_action);
                    }
                }
            }
            for o in &ol_pts {
                for d in &dl_pts {
                    let dist = Vec2::new(o.x - d.x, o.z - d.z).length();
                    min_ol_dl_dist = min_ol_dl_dist.min(dist);
                }
            }
        }

        // 1. Tackles genuinely kick-slide backward into horseshoe pocket depth (NOT lunging forward!)
        assert!(
            max_tackle_drop_m > 1.20,
            "Tackles must kick-slide back into horseshoe pocket depth (>1.20m), got {max_tackle_drop_m:.2}m"
        );
        // 2. OL must execute authentic pass-pro strikes/mirroring, NEVER DL moves!
        assert!(
            ol_actions.contains(&TrenchActionKind::OlPassPunch)
                || ol_actions.contains(&TrenchActionKind::OlPassMirror)
                || ol_actions.contains(&TrenchActionKind::OlAnchorRecoil),
            "OL must execute pass-pro combat actions, saw: {ol_actions:?}"
        );
        // 3. DL must execute authentic pass-rush moves (Bull/HandFight/Swim/Rip/Spin), NEVER OL moves!
        assert!(
            dl_actions.iter().any(|a| matches!(
                a,
                TrenchActionKind::DlBullRush
                    | TrenchActionKind::DlHandFight
                    | TrenchActionKind::DlSwimLeft
                    | TrenchActionKind::DlSwimRight
                    | TrenchActionKind::DlRipLeft
                    | TrenchActionKind::DlRipRight
                    | TrenchActionKind::DlSpinMove
            )),
            "DL must execute authentic pass-rush combat actions, saw: {dl_actions:?}"
        );
        // 4. OL and DL action sets are strictly disjoint (no shared symmetrical hand-holding!)
        let shared: Vec<_> = ol_actions
            .intersection(&dl_actions)
            .filter(|a| **a != TrenchActionKind::Staggered)
            .collect();
        assert!(
            shared.is_empty(),
            "OL and DL must NEVER share identical blocking animations! Shared={shared:?}"
        );
        // 5. Pad separation prevents magnetic clumping / capsule merging
        assert!(
            min_ol_dl_dist > 0.55,
            "Linemen must keep physical shoulder-pad spacing (>0.55m), got {min_ol_dl_dist:.2}m"
        );
        assert!(impact_count > 0, "Initial trench punches/clashes must trigger pad-pop impact feel");
    }

    #[test]
    fn run_play_drives_defenders_and_uses_run_blocking_trench_actions() {
        use crate::player::{FootballPlayer, TrenchActionKind};
        use std::collections::HashSet;

        let mut app = build_headless_sim_app();
        app.world_mut()
            .resource_mut::<crate::player::ControlState>()
            .ai_takes_over_controlled = true;
        {
            let mut ms = app.world_mut().resource_mut::<crate::field::MatchState>();
            ms.rules = GameRulesState::scrimmage_at(TeamSide::Home, 35.0);
            ms.offensive_play_idx = ms
                .playbooks
                .scrimmage_offense_index_by_id("inside_zone")
                .expect("inside_zone must exist");
            ms.defensive_play_idx = ms
                .playbooks
                .scrimmage_defense_index_by_id("cover_2_zone")
                .expect("cover_2_zone must exist");
        }
        app.world_mut()
            .resource_mut::<NextState<PlayPhase>>()
            .set(PlayPhase::PreSnap);
        app.update();
        app.update();
        {
            let mut ms = app.world_mut().resource_mut::<crate::field::MatchState>();
            ms.offensive_play_idx = ms
                .playbooks
                .scrimmage_offense_index_by_id("inside_zone")
                .expect("inside_zone must exist");
            ms.defensive_play_idx = ms
                .playbooks
                .scrimmage_defense_index_by_id("cover_2_zone")
                .expect("cover_2_zone must exist");
        }
        app.world_mut()
            .resource_mut::<crate::play::CpuCoordinatorState>()
            .play_called_for_snap = true;
        app.world_mut()
            .write_message(crate::play::ResetFormationMessage);
        app.update();

        app.world_mut().write_message(SnapBallMessage);
        app.update();

        let mut ol_actions: HashSet<TrenchActionKind> = HashSet::new();
        let mut dl_actions: HashSet<TrenchActionKind> = HashSet::new();
        for _ in 0..110 {
            advance_sim_frame(&mut app, 1.0 / 60.0);
            if *app.world().resource::<State<PlayPhase>>().get() != PlayPhase::LivePlay {
                break;
            }
            let mut q = app.world_mut().query::<&FootballPlayer>();
            for p in q.iter(app.world()) {
                if p.position.is_offensive_line() && p.trench_action != TrenchActionKind::None {
                    ol_actions.insert(p.trench_action);
                } else if p.position.is_defensive_line() && p.trench_action != TrenchActionKind::None
                {
                    dl_actions.insert(p.trench_action);
                }
            }
        }

        assert!(
            ol_actions.contains(&TrenchActionKind::OlRunDrive)
                || ol_actions.contains(&TrenchActionKind::OlReachBlock),
            "Run play OL must execute OlRunDrive / OlReachBlock, saw: {ol_actions:?}"
        );
        assert!(
            dl_actions.contains(&TrenchActionKind::DlHandFight)
                || dl_actions.contains(&TrenchActionKind::DlBullRush)
                || dl_actions.contains(&TrenchActionKind::DlSwimLeft)
                || dl_actions.contains(&TrenchActionKind::DlSwimRight),
            "Run play DL must execute stack/hand-fight/shed actions, saw: {dl_actions:?}"
        );
    }

    #[test]
    fn field_goal_snap_releases_defense_immediately_before_kick_impact() {
        use crate::player::FootballPlayer;
        use gridiron_core::SnapKind;

        let mut app = build_headless_sim_app();
        app.world_mut()
            .resource_mut::<NextState<PlayPhase>>()
            .set(PlayPhase::PreSnap);
        app.update();
        {
            let mut ms = app.world_mut().resource_mut::<crate::field::MatchState>();
            ms.rules.snap_kind = SnapKind::FieldGoal;
            ms.rules.possession = TeamSide::Home;
            ms.rules.line_of_scrimmage_yd = 75.0;
        }
        app.world_mut()
            .resource_mut::<crate::play::CpuCoordinatorState>()
            .play_called_for_snap = true;
        app.world_mut()
            .write_message(crate::play::ResetFormationMessage);
        app.update();

        // Trigger CPU FG snap cleanly via ai_timer <= 0
        {
            let mut ctrl = app.world_mut().resource_mut::<crate::player::ControlState>();
            ctrl.ai_takes_over_controlled = true;
        }
        app.world_mut()
            .resource_mut::<crate::kicking::KickMeterState>()
            .ai_timer = 0.0;

        // Snapshot defensive rusher positions right before the snap
        let def_starts: Vec<(Entity, Vec3)> = {
            let mut q = app.world_mut().query::<(Entity, &FootballPlayer, &Transform)>();
            q.iter(app.world())
                .filter(|(_, p, _)| p.team == TeamSide::Away)
                .map(|(e, _, tf)| (e, tf.translation))
                .collect()
        };
        assert_eq!(def_starts.len(), 11);

        // First tick triggers the snap -> MUST enter PlayPhase::LivePlay IMMEDIATELY while pending_kick is still running!
        advance_sim_frame(&mut app, 1.0 / 60.0);
        advance_sim_frame(&mut app, 1.0 / 60.0);
        assert_eq!(
            *app.world().resource::<State<PlayPhase>>().get(),
            PlayPhase::LivePlay,
            "Field Goal snap must enter LivePlay immediately so defense can rush on the snap!"
        );
        assert!(
            app.world()
                .resource::<crate::kicking::KickMeterState>()
                .pending_kick
                .is_some(),
            "Kick approach / snap-hold must still be in progress right after snap"
        );

        // Step ~0.35s (during snap & hold, BEFORE foot impact at 0.72s): defense MUST already be moving/rushing!
        for _ in 0..20 {
            advance_sim_frame(&mut app, 1.0 / 60.0);
        }
        assert!(
            app.world()
                .resource::<crate::kicking::KickMeterState>()
                .pending_kick
                .is_some(),
            "Ball should not yet be kicked at ~0.37s"
        );
        let max_def_disp = {
            let mut q = app.world_mut().query::<&Transform>();
            def_starts
                .iter()
                .filter_map(|(e, start)| q.get(app.world(), *e).ok().map(|tf| tf.translation.distance(*start)))
                .fold(0.0_f32, f32::max)
        };
        assert!(
            max_def_disp > 0.25,
            "Defenders must actively rush as soon as the FG ball is snapped (before kick impact), max disp={max_def_disp:.3}m"
        );

        // Step through the rest of the 0.72s snap-hold-kick -> ball must launch into KickInFlight!
        for _ in 0..35 {
            advance_sim_frame(&mut app, 1.0 / 60.0);
        }
        assert!(
            matches!(
                *app.world().resource::<crate::ball::BallState>(),
                crate::ball::BallState::KickInFlight {
                    kind: crate::kicking::KickKind::FieldGoal,
                    ..
                }
            ),
            "Field goal must launch cleanly into KickInFlight after snap, hold, and run-up"
        );
    }

    #[test]
    fn pass_play_pocket_gives_qb_authentic_nfl_read_window() {
        let mut app = build_headless_sim_app();
        // Keep user control on the QB with zero input so the QB holds the ball in the pocket.
        app.world_mut()
            .resource_mut::<crate::player::ControlState>()
            .ai_takes_over_controlled = false;
        {
            let mut ms = app.world_mut().resource_mut::<crate::field::MatchState>();
            ms.rules = GameRulesState::scrimmage_at(TeamSide::Home, 35.0);
            ms.offensive_play_idx = ms
                .playbooks
                .scrimmage_offense_index_by_id("four_verticals")
                .expect("four_verticals must exist");
            ms.defensive_play_idx = ms
                .playbooks
                .scrimmage_defense_index_by_id("cover_2_zone")
                .expect("cover_2_zone must exist");
        }
        app.world_mut()
            .resource_mut::<NextState<PlayPhase>>()
            .set(PlayPhase::PreSnap);
        app.update();
        app.update();
        app.world_mut()
            .resource_mut::<crate::play::CpuCoordinatorState>()
            .play_called_for_snap = true;
        app.world_mut()
            .write_message(crate::play::ResetFormationMessage);
        app.update();

        app.world_mut().write_message(SnapBallMessage);
        app.update();

        // Advance 2.0 full seconds (120 frames at 60Hz): an authentic NFL 4-man rush vs 5-man
        // pass protection must NOT insta-sack the QB before 2.0 seconds!
        for frame in 0..120 {
            advance_sim_frame(&mut app, 1.0 / 60.0);
            let cur_phase = *app.world().resource::<State<PlayPhase>>().get();
            assert_eq!(
                cur_phase,
                PlayPhase::LivePlay,
                "Pass protection collapsed way too early at {:.2}s (phase={cur_phase:?})",
                (frame + 1) as f32 / 60.0
            );
        }
    }

    #[test]
    fn settings_menu_applies_audio_graphics_fullscreen_and_escape_isolation() {
        let mut app = build_headless_sim_app();
        // Spawn a PrimaryWindow so display/fullscreen/vsync updates can be asserted directly
        let win_entity = app
            .world_mut()
            .spawn((Window::default(), bevy::window::PrimaryWindow))
            .id();
        app.update();

        // 1. Open Settings via F10 on MatchSetup and cycle through all 4 tabs
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::F10);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();
        assert!(
            app.world()
                .resource::<crate::settings::SettingsMenuState>()
                .open,
            "Pressing F10 must open the Settings modal"
        );
        assert_eq!(
            app.world_mut()
                .query::<&crate::hud::settings_menu::SettingsModalRoot>()
                .iter(app.world())
                .count(),
            1,
            "SettingsModalRoot must spawn when Settings is open"
        );

        for tab in crate::settings::SettingsTab::ALL {
            app.world_mut()
                .resource_mut::<crate::settings::SettingsMenuState>()
                .active_tab = tab;
            app.update();
            assert_eq!(
                app.world_mut()
                    .query::<&crate::hud::settings_menu::SettingsModalRoot>()
                    .iter(app.world())
                    .count(),
                1,
                "Switching to tab {tab:?} must keep exactly one SettingsModalRoot"
            );
        }

        // Pressing Space while Settings is open on MatchSetup must NOT start the match!
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Space);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();
        assert_eq!(
            *app.world().resource::<State<PlayPhase>>().get(),
            PlayPhase::MatchSetup,
            "Settings modal must block underlying MatchSetup hotkeys"
        );

        // 2. Apply GraphicsPreset::Low + custom audio volumes + Fullscreen toggle
        {
            let mut s = app.world_mut().resource_mut::<GameSettings>();
            s.apply_graphics_preset(crate::settings::GraphicsPreset::Low);
            s.master_volume = 0.40;
            s.crowd_volume = 0.25;
            s.sfx_volume = 0.85;
            s.weather_volume = 0.15;
            s.toggle_fullscreen();
            s.vsync = crate::settings::VsyncMode::Off;
            s.show_fps = true;
        }
        app.update();
        app.update();

        // Verify AudioEngine synced
        let audio = app.world().resource::<crate::audio::AudioEngine>();
        assert!((audio.master_volume() - 0.40).abs() < 1e-3);
        let (crowd, sfx, wx) = audio.channel_volumes();
        assert!((crowd - 0.25).abs() < 1e-3);
        assert!((sfx - 0.85).abs() < 1e-3);
        assert!((wx - 0.15).abs() < 1e-3);

        // Verify Window fullscreen & VSync synced
        let win = app.world().get::<Window>(win_entity).unwrap();
        assert!(matches!(
            win.mode,
            bevy::window::WindowMode::BorderlessFullscreen(_)
        ));
        assert_eq!(win.present_mode, bevy::window::PresentMode::AutoNoVsync);

        // Verify Camera MSAA Off & Bloom removed
        let (cam_msaa, cam_bloom) = app
            .world_mut()
            .query_filtered::<(
                &Msaa,
                Option<&bevy::post_process::bloom::Bloom>,
            ), With<crate::camera::MainGameCamera>>()
            .single(app.world())
            .unwrap();
        assert_eq!(*cam_msaa, Msaa::Off);
        assert!(cam_bloom.is_none(), "Low preset must remove Bloom from camera");

        // Verify Sun shadows disabled (and stay disabled after weather lighting pass!)
        let sun = app
            .world_mut()
            .query_filtered::<&DirectionalLight, With<crate::field::StadiumSunLight>>()
            .single(app.world())
            .unwrap();
        assert!(
            !sun.shadow_maps_enabled,
            "ShadowQuality::Off must disable StadiumSunLight shadows"
        );

        // 3. ESC isolation inside Pause Menu: closing Settings with ESC must keep game Paused!
        app.world_mut()
            .resource_mut::<crate::settings::SettingsMenuState>()
            .open = false;
        app.world_mut()
            .resource_mut::<NextState<PlayPhase>>()
            .set(PlayPhase::PreSnap);
        app.update();
        app.world_mut()
            .resource_mut::<NextState<crate::replay::GamePauseState>>()
            .set(crate::replay::GamePauseState::Paused);
        app.update();
        app.world_mut()
            .resource_mut::<crate::settings::SettingsMenuState>()
            .open = true;
        app.update();

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Escape);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();
        app.update();

        assert!(
            !app.world()
                .resource::<crate::settings::SettingsMenuState>()
                .open,
            "ESC must close Settings modal"
        );
        assert_eq!(
            *app.world()
                .resource::<State<crate::replay::GamePauseState>>()
                .get(),
            crate::replay::GamePauseState::Paused,
            "Closing Settings via ESC must NOT also unpause the Pause Menu"
        );
    }
}
