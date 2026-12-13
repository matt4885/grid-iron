pub mod mesh;
pub mod movement;
pub mod physics;
pub mod ragdoll;

use bevy::animation::animate_targets;
use bevy::prelude::*;
use bevy::transform::TransformSystems;
use gridiron_core::*;

use crate::replay::GamePauseState;

pub struct PlayerPlugin;

impl Plugin for PlayerPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ControlState>()
            .init_resource::<mesh::PlayerVisualAssets>()
            .add_plugins(ragdoll::RagdollPlugin)
            .add_systems(Startup, mesh::init_player_visual_assets)
            .add_systems(
                FixedUpdate,
                (
                    movement::apply_player_locomotion,
                    physics::apply_blocking_and_tackling,
                )
                    .chain(),
            )
            .add_systems(
                Update,
                (
                    mesh::build_player_animation_graph,
                    mesh::sync_team_uniform_materials,
                    mesh::setup_spawned_player_rigs,
                    mesh::drive_player_animations.run_if(in_state(GamePauseState::Running)),
                    mesh::update_player_indicators,
                    mesh::update_first_person_head_visibility,
                )
                    .chain(),
            )
            .add_systems(
                PostUpdate,
                mesh::apply_procedural_motion_polish
                    .after(animate_targets)
                    .before(TransformSystems::Propagate)
                    .run_if(in_state(GamePauseState::Running)),
            );
    }
}

/// Play lifecycle state shared across plugins.
#[derive(States, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PlayPhase {
    #[default]
    MatchSetup,
    SeasonHub,
    PlayCall,
    PreSnap,
    LivePlay,
    PlayDead,
}

/// Which team and player entity (if any) the user currently possesses.
#[derive(Resource)]
pub struct ControlState {
    /// Team locked to the human player (`Some(Home)` / `Some(Away)`), or `None` for Coach Watch (all-AI).
    pub user_team: Option<TeamSide>,
    pub controlled: Option<Entity>,
    /// When true (e.g., in Coach Cam without taking manual control), AI drives all 22 players.
    pub ai_takes_over_controlled: bool,
    /// When false (Player Lock), stays on your current player when you throw/handoff/recover.
    /// When true, automatically switches control to the teammate who receives the ball.
    pub auto_switch_to_receiver: bool,
}

impl Default for ControlState {
    fn default() -> Self {
        Self {
            user_team: Some(TeamSide::Home),
            controlled: None,
            ai_takes_over_controlled: false,
            auto_switch_to_receiver: false,
        }
    }
}

impl ControlState {
    /// True when the human player is actively controlling players on `team`.
    #[inline]
    pub fn controls_team(&self, team: TeamSide) -> bool {
        !self.ai_takes_over_controlled && self.user_team == Some(team)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TurnoverGainKind {
    #[default]
    None,
    Interception,
    FumbleRecovery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiveKind {
    Tackle,
    Catch,
    Yardage,
}

/// Active ball-carrier, open-field defender, or trench pass-rush skill move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillMoveKind {
    JukeLeft,
    JukeRight,
    Spin,
    StiffArm,
    Truck,
    QbSlide,
    HitStick,
    StripAttempt,
    PassRushSwimLeft,
    PassRushSwimRight,
    PassRushBull,
    PassRushRipLeft,
    PassRushRipRight,
    PassRushSpin,
}

impl SkillMoveKind {
    pub fn label(self) -> &'static str {
        match self {
            SkillMoveKind::JukeLeft => "JUKE LEFT",
            SkillMoveKind::JukeRight => "JUKE RIGHT",
            SkillMoveKind::Spin => "SPIN MOVE",
            SkillMoveKind::StiffArm => "STIFF ARM",
            SkillMoveKind::Truck => "TRUCK",
            SkillMoveKind::QbSlide => "QB SLIDE",
            SkillMoveKind::HitStick => "HIT STICK",
            SkillMoveKind::StripAttempt => "STRIP BALL",
            SkillMoveKind::PassRushSwimLeft => "SWIM LEFT",
            SkillMoveKind::PassRushSwimRight => "SWIM RIGHT",
            SkillMoveKind::PassRushBull => "BULL RUSH",
            SkillMoveKind::PassRushRipLeft => "DIP & RIP L",
            SkillMoveKind::PassRushRipRight => "DIP & RIP R",
            SkillMoveKind::PassRushSpin => "SPIN COUNTER",
        }
    }
}

/// Explicit trench-combat action phase so OL and DL NEVER play the same symmetrical clip!
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TrenchActionKind {
    #[default]
    None,
    OlPassPunch,
    OlPassMirror,
    OlAnchorRecoil,
    OlRunDrive,
    OlReachBlock,
    DlBullRush,
    DlHandFight,
    DlSwimLeft,
    DlSwimRight,
    DlRipLeft,
    DlRipRight,
    DlSpinMove,
    Staggered,
}

/// Primary pass-rush plan for a defensive lineman on the current rep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DlRushStyle {
    #[default]
    HandFight,
    PowerBull,
    EdgeDipRip,
    FinesseSwim,
    CounterSpin,
}

/// Cached glTF bone entities for a player so `RagdollPlugin` can spawn an 11-body
/// articulated Avian 3D ragdoll and sync it top-down back into the `SkinnedMesh` skeleton.
#[derive(Component, Clone, Default)]
pub struct RagdollBoneMap {
    pub anim_player: Option<Entity>,
    pub rig_root: Option<Entity>,
    pub hips: Option<Entity>,
    pub spine: Option<Entity>,
    pub chest: Option<Entity>,
    pub neck: Option<Entity>,
    pub head: Option<Entity>,
    pub shoulder_l: Option<Entity>,
    pub upper_arm_l: Option<Entity>,
    pub lower_arm_l: Option<Entity>,
    pub shoulder_r: Option<Entity>,
    pub upper_arm_r: Option<Entity>,
    pub lower_arm_r: Option<Entity>,
    pub upper_leg_l: Option<Entity>,
    pub lower_leg_l: Option<Entity>,
    pub upper_leg_r: Option<Entity>,
    pub lower_leg_r: Option<Entity>,
}

/// Core ECS component for every one of the 22 players on the field.
#[derive(Component)]
pub struct FootballPlayer {
    pub team: TeamSide,
    pub slot_index: usize,
    pub name: String,
    pub position: Position,
    pub jersey: u8,
    pub overall: u8,
    pub is_star: bool,
    pub attributes: PlayerAttributes,
    pub build_scale: Vec3,
    pub assignment: PlayAssignment,
    pub route_waypoint_idx: usize,
    pub start_world_pos: Vec3,
    pub stamina: f32,
    pub stamina_exhausted: bool,
    pub stamina_regen_delay: f32,
    pub knocked_down: bool,
    pub ragdoll_active: bool,
    /// NFL Rule 7 Down-by-Contact flag: true if contacted by an opponent during/before going down.
    pub touched_by_opponent_for_down: bool,
    pub fall_timer: f32,
    pub ragdoll_settle_timer: f32,
    pub getup_timer: f32,
    pub dive_kind: Option<DiveKind>,
    pub dive_timer: f32,
    pub jump_timer: f32,
    pub stagger_timer: f32,
    pub action_cooldown: f32,
    pub facing_yaw: f32,
    pub is_engaged_blocking: bool,
    pub engaged_face_dir: Vec3,
    pub trench_action: TrenchActionKind,
    pub trench_action_timer: f32,
    pub trench_engage_time: f32,
    pub trench_leverage: f32,
    pub trench_impact_timer: f32,
    pub trench_partner: Option<Entity>,
    pub dl_rush_style: DlRushStyle,
    pub shed_timer: f32,
    pub rush_move_timer: f32,
    /// Post-snap visual reaction / stance-uncoil delay (seconds) before AI launches off the ball.
    pub snap_reaction_timer: f32,
    pub is_wrapping_carrier: bool,
    pub has_thrown_or_handed_off: bool,
    /// Brief post-handoff window (`0.85s`) on both QB and RB so their capsules smoothly slip past
    /// each other without snagging in the mesh lane.
    pub handoff_grace_timer: f32,
    pub wrapped_by: Vec<Entity>,
    pub wrap_timer: f32,
    pub best_forward_yard: Option<f32>,
    /// Own-team yard line (`<= 0.0` = own end zone, `0..5` = momentum exception zone) where
    /// a defender/returner gained possession of an interception, kick, or fumble recovery.
    pub possession_gain_own_yard: Option<f32>,
    /// True once a defender/returner who gained possession has stepped out of their own end zone.
    pub exited_own_endzone: bool,
    /// Tracks how this player gained a loose/turnover ball (Interception vs FumbleRecovery)
    /// so fumble recoveries are NEVER misclassified as interceptions!
    pub turnover_gain_kind: TurnoverGainKind,
    pub tracked_target_vel: Vec3,
    pub left_elbow_bone: Option<Entity>,
    pub right_elbow_bone: Option<Entity>,
    pub right_hand_bone: Option<Entity>,
    pub left_hand_bone: Option<Entity>,
    pub kick_anim_timer: f32,
    pub throw_release_timer: f32,
    pub ai_throw_windup_timer: f32,
    pub ai_pending_throw_vel: Option<Vec3>,
    pub active_skill_move: Option<SkillMoveKind>,
    pub skill_move_timer: f32,
    pub skill_move_duration: f32,
    pub skill_move_dir: Vec3,
    pub evasion_window: f32,
    pub qb_slide_active: bool,
}

/// Desired movement and actions produced either by KB/M input (controlled player)
/// or by position AI (other 21 players), consumed by `FixedUpdate` physics systems.
#[derive(Component, Default)]
pub struct PlayerControlIntent {
    pub move_dir: Vec3,
    pub sprint: bool,
    pub look_dir: Vec3,
    pub action_shove_or_tackle: bool,
    pub action_dive: bool,
    pub action_jump: bool,
    pub requested_dive_kind: Option<DiveKind>,
    pub requested_skill_move: Option<SkillMoveKind>,
    pub low_pad_stance: bool,
}

/// Attached to players breaking from the huddle and jogging out to their `PreSnap` formation marks.
#[derive(Component, Debug, Clone)]
pub struct HuddleBreakTarget {
    pub dest: Vec3,
    pub final_yaw: f32,
    pub start_delay: f32,
    pub elapsed: f32,
    pub jog_speed: f32,
    pub arrived: bool,
    /// True for the human-controlled player so they walk/jog to their mark manually with WASD
    /// instead of being moved automatically.
    pub user_controlled: bool,
}

/// True when a Quarterback is operating inside the pocket behind the line of scrimmage
/// (two-handed high-and-tight chest ball carriage, eyes downfield, pocket footwork) rather
/// than sprinting/scrambling as a runner.
#[inline]
pub fn is_qb_pocket_mode(
    player: &FootballPlayer,
    world_z: f32,
    possession: TeamSide,
    los_yd: f32,
    is_carrier: bool,
    is_sprinting: bool,
    horiz_speed: f32,
) -> bool {
    player.position == Position::Qb
        && player.team == possession
        && is_carrier
        && !player.has_thrown_or_handed_off
        && !is_sprinting
        && horiz_speed < 6.4
        && z_to_offense_yard(world_z, possession) <= los_yd + 0.8
        && !matches!(player.assignment, PlayAssignment::Holder)
}

/// Helper: yaw angle (radians) such that `Quat::from_rotation_y(yaw) * Vec3::NEG_Z`
/// aligns with horizontal vector `dir`.
#[inline]
pub fn horizontal_dir_to_yaw(dir: Vec3) -> f32 {
    (-dir.x).atan2(-dir.z)
}

/// Shortest angular difference `target - current` in `[-PI, PI]`.
#[inline]
pub fn angle_diff(current: f32, target: f32) -> f32 {
    let mut d = (target - current) % std::f32::consts::TAU;
    if d > std::f32::consts::PI {
        d -= std::f32::consts::TAU;
    } else if d < -std::f32::consts::PI {
        d += std::f32::consts::TAU;
    }
    d
}
