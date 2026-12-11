#![allow(clippy::too_many_arguments, clippy::type_complexity)]

mod audio;
mod ball;
mod camera;
mod field;
mod hud;
mod input;
mod kicking;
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
    }
}
