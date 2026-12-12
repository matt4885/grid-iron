#![allow(clippy::too_many_arguments, clippy::type_complexity)]

mod audio;
mod ball;
mod camera;
mod field;
mod grass;
mod hud;
mod input;
mod kicking;
mod midfield;
mod officials;
mod officiating;
mod play;
mod player;
mod setup;
mod weather;

use avian3d::prelude::*;
use bevy::prelude::*;
use bevy::window::WindowResolution;

use crate::audio::GridironAudioPlugin;
use crate::ball::BallPlugin;
use crate::camera::CameraPlugin;
use crate::field::FieldPlugin;
use crate::hud::HudPlugin;
use crate::input::InputPlugin;
use crate::kicking::KickingPlugin;
use crate::officials::OfficialsPlugin;
use crate::officiating::OfficiatingPlugin;
use crate::play::PlayPlugin;
use crate::player::{PlayPhase, PlayerPlugin};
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
    App::new()
        .add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: "Grid-Iron — PGFL 11v11".to_string(),
                        resolution: WindowResolution::new(1280, 720),
                        ..default()
                    }),
                    ..default()
                })
                .set(AssetPlugin {
                    file_path: resolve_assets_dir(),
                    ..default()
                }),
        )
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
            CameraPlugin,
            InputPlugin,
            HudPlugin,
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
            CameraPlugin,
            InputPlugin,
            HudPlugin,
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
    }
}
