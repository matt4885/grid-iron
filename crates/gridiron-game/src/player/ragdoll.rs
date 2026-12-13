use std::collections::HashMap;

use avian3d::prelude::*;
use bevy::animation::animate_targets;
use bevy::math::Affine3A;
use bevy::prelude::*;
use bevy::transform::TransformSystems;

use crate::ball::{BallState, GameLayer};
use crate::player::mesh::{apply_procedural_motion_polish, PlayerVisualAssets};
use crate::player::{FootballPlayer, PlayPhase, RagdollBoneMap};
use crate::replay::GamePauseState;

pub struct RagdollPlugin;

impl Plugin for RagdollPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<ActivateRagdollMessage>()
            .add_message::<DeactivateRagdollMessage>()
            .add_systems(OnEnter(PlayPhase::PlayCall), cleanup_all_ragdolls)
            .add_systems(OnEnter(PlayPhase::PreSnap), cleanup_all_ragdolls)
            .add_systems(
                FixedUpdate,
                (
                    handle_activate_ragdoll,
                    tick_ragdoll_recovery,
                    handle_deactivate_ragdoll,
                )
                    .chain()
                    .after(crate::player::physics::apply_blocking_and_tackling),
            )
            .add_systems(
                PostUpdate,
                (sync_ragdoll_to_skeleton, blend_ragdoll_recovery_to_anim)
                    .chain()
                    .after(animate_targets)
                    .before(apply_procedural_motion_polish)
                    .before(TransformSystems::Propagate)
                    .run_if(in_state(GamePauseState::Running)),
            );
    }
}

/// Request to hand a player off from `AnimationGraph` + single capsule into a
/// damped 11-body articulated Avian 3D ragdoll.
#[derive(Message, Debug, Clone)]
pub struct ActivateRagdollMessage {
    pub player: Entity,
    pub initial_vel: Vec3,
    /// Optional `(world_impulse, hit_height_y)` routed to Legs / Pelvis / Chest!
    pub impact: Option<(Vec3, f32)>,
    /// True if opponent contact caused the knockdown (NFL Down-by-Contact rule).
    pub touched_by_opponent: bool,
}

/// Request to cleanly transition a settled ragdolled player back into `GetUp` animation & upright locomotion.
#[derive(Message, Debug, Clone)]
pub struct DeactivateRagdollMessage {
    pub player: Entity,
}

/// Marker on every spawned Avian ragdoll rigidbody and joint entity for instant cleanup.
#[derive(Component)]
pub struct RagdollPart {
    pub owner: Entity,
}

#[derive(Clone, Copy)]
pub struct RagdollBoneLink {
    pub rb_entity: Entity,
    pub bone_entity: Entity,
    pub parent_bone: Option<Entity>,
    pub half_len: f32,
    pub is_hips: bool,
}

/// Attached to a `FootballPlayer` root entity while its articulated ragdoll is live.
#[derive(Component)]
pub struct ActiveRagdoll {
    pub pelvis_rb: Entity,
    pub chest_rb: Entity,
    pub head_rb: Entity,
    pub rig_root: Entity,
    pub anim_player: Entity,
    /// Top-down ordered bone links (`Hips` first, then `Chest`, `Head`, Arms, Legs).
    pub links: Vec<RagdollBoneLink>,
    /// Intermediate non-ragdoll bones (`Spine`, `Neck`, `Shoulder.L/R`) needed for top-down world affine propagation.
    pub intermediate_bones: Vec<(Entity, Entity)>, // (bone, parent_bone)
}

/// Smoothly slerps final ragdoll bone poses into the newly active `GetUp` animation over ~0.22s
/// so recovering players transition organically off the turf instead of snapping upright in 1 frame!
#[derive(Component)]
pub struct RagdollRecoveryBlend {
    pub elapsed: f32,
    pub duration: f32,
    pub bone_snapshots: Vec<(Entity, Quat, Option<Vec3>)>,
}

fn cleanup_all_ragdolls(
    mut commands: Commands,
    parts: Query<Entity, With<RagdollPart>>,
    blends: Query<Entity, With<RagdollRecoveryBlend>>,
) {
    for e in &parts {
        commands.entity(e).despawn();
    }
    for e in &blends {
        commands.entity(e).remove::<RagdollRecoveryBlend>();
    }
}

fn handle_activate_ragdoll(
    mut commands: Commands,
    mut reader: MessageReader<ActivateRagdollMessage>,
    mut players: Query<(&mut FootballPlayer, &RagdollBoneMap, &Transform), Without<ActiveRagdoll>>,
    globals: Query<&GlobalTransform>,
) {
    for msg in reader.read() {
        let Ok((mut fp, map, _root_tf)) = players.get_mut(msg.player) else {
            continue;
        };
        if fp.ragdoll_active {
            continue;
        }

        // Verify all required skeleton bones are cached (gracefully skip in headless unit test if glTF not loaded)
        let (
            Some(anim_player),
            Some(rig_root),
            Some(hips),
            Some(spine),
            Some(chest),
            Some(neck),
            Some(head),
            Some(shoulder_l),
            Some(u_arm_l),
            Some(l_arm_l),
            Some(shoulder_r),
            Some(u_arm_r),
            Some(l_arm_r),
            Some(u_leg_l),
            Some(l_leg_l),
            Some(u_leg_r),
            Some(l_leg_r),
        ) = (
            map.anim_player,
            map.rig_root,
            map.hips,
            map.spine,
            map.chest,
            map.neck,
            map.head,
            map.shoulder_l,
            map.upper_arm_l,
            map.lower_arm_l,
            map.shoulder_r,
            map.upper_arm_r,
            map.lower_arm_r,
            map.upper_leg_l,
            map.lower_leg_l,
            map.upper_leg_r,
            map.lower_leg_r,
        )
        else {
            // Fallback for headless tests without glTF: still mark state cleanly
            fp.knocked_down = true;
            fp.touched_by_opponent_for_down |= msg.touched_by_opponent;
            continue;
        };

        fp.knocked_down = true;
        fp.ragdoll_active = true;
        fp.dive_kind = None;
        fp.fall_timer = 0.0;
        fp.ragdoll_settle_timer = 0.0;
        fp.wrapped_by.clear();
        fp.touched_by_opponent_for_down |= msg.touched_by_opponent;

        // 1. Pause/detach AnimationGraph so bone transforms are driven purely by Avian ragdoll!
        commands.entity(anim_player).remove::<AnimationGraphHandle>();

        // 2. Disable upright locomotion capsule while ragdoll is active
        commands
            .entity(msg.player)
            .insert((RigidBody::Kinematic, Sensor));

        let total_mass = fp.attributes.mass_kg;
        let s_y = fp.build_scale.y;
        let s_xz = (fp.build_scale.x + fp.build_scale.z) * 0.5;

        // Helper to read live bone world pose and spawn an athletic-damped dynamic capsule/sphere
        let spawn_seg = |commands: &mut Commands,
                         bone: Entity,
                         base_len: f32,
                         base_rad: f32,
                         mass_frac: f32,
                         is_sphere: bool|
         -> (Entity, Vec3, Quat, f32) {
            let len = base_len * s_y;
            let rad = (base_rad * s_xz.clamp(0.85, 1.25)).clamp(0.045, 0.19);
            let (_sc, rot, pos) = globals
                .get(bone)
                .map(|g| g.to_scale_rotation_translation())
                .unwrap_or((Vec3::ONE, Quat::IDENTITY, Vec3::Y));
            let half_len = len * 0.5;
            let center = pos + rot * (Vec3::Y * half_len);

            let collider = if is_sphere {
                Collider::sphere(rad * 0.88)
            } else {
                // Trim capsule length slightly inside joint pivots so adjacent limbs never jam on spawn
                let trim_len = (len * 0.78 - 2.0 * rad * 0.85).max(0.02);
                Collider::capsule(rad * 0.85, trim_len)
            };

            let rb_e = commands
                .spawn((
                    RagdollPart { owner: msg.player },
                    RigidBody::Dynamic,
                    collider,
                    CollisionLayers::new(
                        GameLayer::Ragdoll,
                        [
                            GameLayer::World,
                            GameLayer::Player,
                            GameLayer::Ragdoll,
                            GameLayer::Ball,
                        ],
                    ),
                    Mass((total_mass * mass_frac).max(2.0)),
                    LinearVelocity(msg.initial_vel),
                    LinearDamping(0.65),
                    AngularDamping(6.5),
                    Friction::new(0.90),
                    Restitution::new(0.03),
                    Transform::from_translation(center).with_rotation(rot),
                ))
                .id();
            (rb_e, pos, rot, half_len)
        };

        // Spawn 11 articulated bodies seeded directly from live animated bone poses!
        let (pelvis_rb, _pelvis_p, _pelvis_r, pelvis_hl) =
            spawn_seg(&mut commands, hips, 0.24, 0.145, 0.24, false);
        let (chest_rb, chest_p, _chest_r, chest_hl) =
            spawn_seg(&mut commands, chest, 0.34, 0.155, 0.30, false);
        let (head_rb, head_p, _head_r, head_hl) =
            spawn_seg(&mut commands, head, 0.24, 0.130, 0.08, true);

        let (u_arm_l_rb, u_arm_l_p, _u_arm_l_r, u_arm_l_hl) =
            spawn_seg(&mut commands, u_arm_l, 0.27, 0.058, 0.05, false);
        let (l_arm_l_rb, l_arm_l_p, _l_arm_l_r, l_arm_l_hl) =
            spawn_seg(&mut commands, l_arm_l, 0.26, 0.048, 0.04, false);
        let (u_arm_r_rb, u_arm_r_p, _u_arm_r_r, u_arm_r_hl) =
            spawn_seg(&mut commands, u_arm_r, 0.27, 0.058, 0.05, false);
        let (l_arm_r_rb, l_arm_r_p, _l_arm_r_r, l_arm_r_hl) =
            spawn_seg(&mut commands, l_arm_r, 0.26, 0.048, 0.04, false);

        let (u_leg_l_rb, u_leg_l_p, _u_leg_l_r, u_leg_l_hl) =
            spawn_seg(&mut commands, u_leg_l, 0.41, 0.085, 0.09, false);
        let (l_leg_l_rb, l_leg_l_p, _l_leg_l_r, l_leg_l_hl) =
            spawn_seg(&mut commands, l_leg_l, 0.42, 0.068, 0.06, false);
        let (u_leg_r_rb, u_leg_r_p, _u_leg_r_r, u_leg_r_hl) =
            spawn_seg(&mut commands, u_leg_r, 0.41, 0.085, 0.09, false);
        let (l_leg_r_rb, l_leg_r_p, _l_leg_r_r, l_leg_r_hl) =
            spawn_seg(&mut commands, l_leg_r, 0.42, 0.068, 0.06, false);

        // Athletic muscle-tone joint damping so players brace naturally instead of going limp
        let damping = JointDamping {
            linear: 4.0,
            angular: 14.0,
        };

        // Helper for SphericalJoint using TRUE ANATOMICAL REST BASES (`local_basis1` on parent,
        // `local_basis2 = IDENTITY` on child) so limits are always anchored to human anatomy
        // rather than whatever mid-stride pose the player was in when tackled!
        //
        // IMPORTANT (Avian 3D 0.8 quirk): `SphericalJoint`'s XPBD solver sets
        // `swing_axis = twist_axis.any_orthonormal_vector()` as the cone centerline and measures
        // axial twist around `swing_axis` using `twist_axis` as the perpendicular reference.
        // Passing `Vec3::Z` makes `swing_axis = Vec3::Z.any_orthonormal_vector() = +Vec3::Y`
        // (the exact bone length axis!), so swing limits cone the bone and twist limits axial roll!
        let add_spherical = |commands: &mut Commands,
                             b1: Entity,
                             b2: Entity,
                             anchor: Vec3,
                             local_basis1: Quat,
                             swing: f32,
                             twist: f32| {
            commands.spawn((
                RagdollPart { owner: msg.player },
                SphericalJoint::new(b1, b2)
                    .with_anchor(anchor)
                    .with_local_basis1(local_basis1)
                    .with_local_basis2(Quat::IDENTITY)
                    .with_twist_axis(Vec3::Z)
                    .with_swing_limits(-swing, swing)
                    .with_twist_limits(-twist, twist)
                    .with_point_compliance(0.0)
                    .with_swing_compliance(0.00001)
                    .with_twist_compliance(0.00001),
                JointCollisionDisabled,
                damping,
            ));
        };

        // Helper for rigid anatomical 1-axis hinges (elbows & knees!).
        // Both parent and child share the exact same bone rest frame (`local_basis = IDENTITY`),
        // with `hinge_axis = +X` (right) and near-zero compliance so knees/elbows NEVER bend sideways!
        let add_hinge = |commands: &mut Commands,
                         b1: Entity,
                         b2: Entity,
                         anchor: Vec3,
                         min_a: f32,
                         max_a: f32| {
            commands.spawn((
                RagdollPart { owner: msg.player },
                RevoluteJoint::new(b1, b2)
                    .with_anchor(anchor)
                    .with_local_basis1(Quat::IDENTITY)
                    .with_local_basis2(Quat::IDENTITY)
                    .with_hinge_axis(Vec3::X)
                    .with_angle_limits(min_a, max_a)
                    .with_point_compliance(0.0)
                    .with_align_compliance(0.0)
                    .with_limit_compliance(0.00001),
                JointCollisionDisabled,
                damping,
            ));
        };

        // Anatomical rest bases in parent body local space:
        // - Pelvis/Chest/Head all point +Y up (`IDENTITY`)
        // - Limbs point -Y down with +X right (`Quat::from_rotation_x(PI)`), biased slightly
        //   forward (+X rot) and outward (±Z rot) so cone limits match real human range of motion!
        let pi = std::f32::consts::PI;
        let hip_basis_l = Quat::from_rotation_x(pi + 0.34) * Quat::from_rotation_z(0.10);
        let hip_basis_r = Quat::from_rotation_x(pi + 0.34) * Quat::from_rotation_z(-0.10);
        let shldr_basis_l = Quat::from_rotation_x(pi + 0.35) * Quat::from_rotation_z(0.22);
        let shldr_basis_r = Quat::from_rotation_x(pi + 0.35) * Quat::from_rotation_z(-0.22);

        // 6 Spherical + 4 rigid Revolute joints with true human anatomical limits!
        // Spine & Neck: tight natural flex/twist (no folding in half or owl-neck)
        add_spherical(&mut commands, pelvis_rb, chest_rb, chest_p, Quat::IDENTITY, 0.32, 0.24);
        add_spherical(&mut commands, chest_rb, head_rb, head_p, Quat::IDENTITY, 0.30, 0.38);
        // Shoulders & Elbows: +angle around +X curls forearm forward toward chest
        add_spherical(&mut commands, chest_rb, u_arm_l_rb, u_arm_l_p, shldr_basis_l, 0.92, 0.42);
        add_spherical(&mut commands, chest_rb, u_arm_r_rb, u_arm_r_p, shldr_basis_r, 0.92, 0.42);
        add_hinge(&mut commands, u_arm_l_rb, l_arm_l_rb, l_arm_l_p, -0.04, 1.95);
        add_hinge(&mut commands, u_arm_r_rb, l_arm_r_rb, l_arm_r_p, -0.04, 1.95);
        // Hips & Knees: -angle around +X bends shin backward (heel toward glute); never hyperextends!
        add_spherical(&mut commands, pelvis_rb, u_leg_l_rb, u_leg_l_p, hip_basis_l, 0.68, 0.26);
        add_spherical(&mut commands, pelvis_rb, u_leg_r_rb, u_leg_r_p, hip_basis_r, 0.68, 0.26);
        add_hinge(&mut commands, u_leg_l_rb, l_leg_l_rb, l_leg_l_p, -1.95, 0.04);
        add_hinge(&mut commands, u_leg_r_rb, l_leg_r_rb, l_leg_r_p, -1.95, 0.04);

        // Route cohesive, realistic hit-height impact velocity onto the struck zone!
        // Give the whole body partial momentum so impacts tumble the player athletically
        // without trying to tear limbs off the pelvis.
        if let Some((impulse, hit_y)) = msg.impact {
            let dv_scale = 1.0 / total_mass.max(70.0);
            let base_dv = (impulse * dv_scale).clamp_length_max(6.2);
            if hit_y < 0.72 {
                // Low leg-sweep: legs kick back/sideways, torso tumbles forward over them
                let leg_dv = base_dv * 1.25;
                let torso_dv = base_dv * 0.35;
                commands.entity(u_leg_l_rb).insert(LinearVelocity(msg.initial_vel + leg_dv));
                commands.entity(u_leg_r_rb).insert(LinearVelocity(msg.initial_vel + leg_dv));
                commands.entity(l_leg_l_rb).insert(LinearVelocity(msg.initial_vel + leg_dv * 1.1));
                commands.entity(l_leg_r_rb).insert(LinearVelocity(msg.initial_vel + leg_dv * 1.1));
                commands.entity(pelvis_rb).insert(LinearVelocity(msg.initial_vel + torso_dv));
                commands.entity(chest_rb).insert(LinearVelocity(msg.initial_vel + torso_dv * 0.5));
            } else if hit_y > 1.18 {
                // High chest hit-stick: upper body snaps back while hips follow
                let chest_dv = base_dv * 1.20;
                commands.entity(chest_rb).insert(LinearVelocity(msg.initial_vel + chest_dv));
                commands.entity(head_rb).insert(LinearVelocity(msg.initial_vel + chest_dv * 0.9));
                commands.entity(pelvis_rb).insert(LinearVelocity(msg.initial_vel + base_dv * 0.65));
                commands.entity(u_leg_l_rb).insert(LinearVelocity(msg.initial_vel + base_dv * 0.35));
                commands.entity(u_leg_r_rb).insert(LinearVelocity(msg.initial_vel + base_dv * 0.35));
            } else {
                // Mid wrap-up takedown: pelvis & chest driven down together
                commands.entity(pelvis_rb).insert(LinearVelocity(msg.initial_vel + base_dv * 1.10));
                commands.entity(chest_rb).insert(LinearVelocity(msg.initial_vel + base_dv * 0.80));
                commands.entity(u_leg_l_rb).insert(LinearVelocity(msg.initial_vel + base_dv * 0.55));
                commands.entity(u_leg_r_rb).insert(LinearVelocity(msg.initial_vel + base_dv * 0.55));
            }
        }

        // Top-down bone links matching our exact glTF skeleton hierarchy
        let links = vec![
            RagdollBoneLink {
                rb_entity: pelvis_rb,
                bone_entity: hips,
                parent_bone: None,
                half_len: pelvis_hl,
                is_hips: true,
            },
            RagdollBoneLink {
                rb_entity: chest_rb,
                bone_entity: chest,
                parent_bone: Some(spine),
                half_len: chest_hl,
                is_hips: false,
            },
            RagdollBoneLink {
                rb_entity: head_rb,
                bone_entity: head,
                parent_bone: Some(neck),
                half_len: head_hl,
                is_hips: false,
            },
            RagdollBoneLink {
                rb_entity: u_arm_l_rb,
                bone_entity: u_arm_l,
                parent_bone: Some(shoulder_l),
                half_len: u_arm_l_hl,
                is_hips: false,
            },
            RagdollBoneLink {
                rb_entity: l_arm_l_rb,
                bone_entity: l_arm_l,
                parent_bone: Some(u_arm_l),
                half_len: l_arm_l_hl,
                is_hips: false,
            },
            RagdollBoneLink {
                rb_entity: u_arm_r_rb,
                bone_entity: u_arm_r,
                parent_bone: Some(shoulder_r),
                half_len: u_arm_r_hl,
                is_hips: false,
            },
            RagdollBoneLink {
                rb_entity: l_arm_r_rb,
                bone_entity: l_arm_r,
                parent_bone: Some(u_arm_r),
                half_len: l_arm_r_hl,
                is_hips: false,
            },
            RagdollBoneLink {
                rb_entity: u_leg_l_rb,
                bone_entity: u_leg_l,
                parent_bone: Some(hips),
                half_len: u_leg_l_hl,
                is_hips: false,
            },
            RagdollBoneLink {
                rb_entity: l_leg_l_rb,
                bone_entity: l_leg_l,
                parent_bone: Some(u_leg_l),
                half_len: l_leg_l_hl,
                is_hips: false,
            },
            RagdollBoneLink {
                rb_entity: u_leg_r_rb,
                bone_entity: u_leg_r,
                parent_bone: Some(hips),
                half_len: u_leg_r_hl,
                is_hips: false,
            },
            RagdollBoneLink {
                rb_entity: l_leg_r_rb,
                bone_entity: l_leg_r,
                parent_bone: Some(u_leg_r),
                half_len: l_leg_r_hl,
                is_hips: false,
            },
        ];

        let intermediate_bones = vec![
            (spine, hips),
            (neck, chest),
            (shoulder_l, chest),
            (shoulder_r, chest),
        ];

        commands.entity(msg.player).insert(ActiveRagdoll {
            pelvis_rb,
            chest_rb,
            head_rb,
            rig_root,
            anim_player,
            links,
            intermediate_bones,
        });
    }
}

/// During `LivePlay`, allows untouched diving receivers (NFL Rule 7!), missed diving tacklers,
/// and pancaked OL/DL to settle on the turf briefly and scramble back up via `GetUp`!
fn tick_ragdoll_recovery(
    time: Res<Time>,
    phase: Res<State<PlayPhase>>,
    ball_state: Res<BallState>,
    mut deactivate_writer: MessageWriter<DeactivateRagdollMessage>,
    mut players: Query<(Entity, &mut FootballPlayer, &ActiveRagdoll)>,
    rb_vels: Query<(&Transform, &LinearVelocity), With<RagdollPart>>,
) {
    if *phase.get() != PlayPhase::LivePlay {
        return;
    }

    let dt = time.delta_secs();
    let carrier_entity = match *ball_state {
        BallState::Held(e) => Some(e),
        _ => None,
    };

    for (entity, mut fp, ragdoll) in &mut players {
        fp.fall_timer += dt;

        // If this is the ball carrier AND they were contacted by an opponent, they are Down by Contact (do NOT get up!)
        let is_carrier = carrier_entity == Some(entity);
        if is_carrier && fp.touched_by_opponent_for_down {
            continue;
        }

        if let Ok((pelvis_tf, pelvis_vel)) = rb_vels.get(ragdoll.pelvis_rb) {
            let speed = pelvis_vel.0.length();
            let on_turf = pelvis_tf.translation.y < 0.75;
            if on_turf && speed < 1.35 {
                fp.ragdoll_settle_timer += dt;
            }
            // Recover once settled for 0.45s (or after 1.15s max skid)
            if (fp.ragdoll_settle_timer >= 0.45 && fp.fall_timer >= 0.35) || fp.fall_timer >= 1.20 {
                deactivate_writer.write(DeactivateRagdollMessage { player: entity });
            }
        }
    }
}

fn handle_deactivate_ragdoll(
    mut commands: Commands,
    visuals: Res<PlayerVisualAssets>,
    mut reader: MessageReader<DeactivateRagdollMessage>,
    mut players: Query<(
        &mut FootballPlayer,
        &ActiveRagdoll,
        &mut Transform,
        &mut LinearVelocity,
    )>,
    rb_tfs: Query<&Transform, (With<RagdollPart>, Without<FootballPlayer>)>,
    bone_tfs: Query<&Transform, (Without<FootballPlayer>, Without<RagdollPart>)>,
    all_parts: Query<(Entity, &RagdollPart)>,
) {
    for msg in reader.read() {
        let Ok((mut fp, ragdoll, mut root_tf, mut root_vel)) = players.get_mut(msg.player) else {
            continue;
        };

        // Snapshot final ragdoll local bone transforms so we can smoothly slerp into `GetUp`!
        let mut bone_snapshots = Vec::with_capacity(ragdoll.links.len());
        for link in &ragdoll.links {
            if let Ok(btf) = bone_tfs.get(link.bone_entity) {
                bone_snapshots.push((
                    link.bone_entity,
                    btf.rotation,
                    if link.is_hips {
                        Some(btf.translation)
                    } else {
                        None
                    },
                ));
            }
        }

        // Place upright capsule cleanly where the ragdoll pelvis ended up on the grass
        let center_y = 1.88 * fp.build_scale.y * 0.5;
        if let Ok(ptf) = rb_tfs.get(ragdoll.pelvis_rb) {
            root_tf.translation = Vec3::new(ptf.translation.x, center_y, ptf.translation.z);
        }
        root_tf.rotation = Quat::from_rotation_y(fp.facing_yaw);
        root_vel.0 = Vec3::ZERO;

        // Despawn all temporary ragdoll rigidbodies & joints belonging to this player
        for (part_e, part) in &all_parts {
            if part.owner == msg.player {
                commands.entity(part_e).despawn();
            }
        }

        // Re-enable upright locomotion capsule and AnimationGraph (playing GetUp!)
        commands
            .entity(msg.player)
            .remove::<ActiveRagdoll>()
            .remove::<Sensor>()
            .insert((
                RigidBody::Dynamic,
                LockedAxes::ROTATION_LOCKED,
                RagdollRecoveryBlend {
                    elapsed: 0.0,
                    duration: 0.22,
                    bone_snapshots,
                },
            ));

        if let Some(ref graph_handle) = visuals.anim_graph {
            commands
                .entity(ragdoll.anim_player)
                .insert(AnimationGraphHandle(graph_handle.clone()));
        }

        fp.knocked_down = false;
        fp.ragdoll_active = false;
        fp.touched_by_opponent_for_down = false;
        fp.fall_timer = 0.0;
        fp.ragdoll_settle_timer = 0.0;
        fp.getup_timer = 0.45;
    }
}

/// Top-down skeleton synchronization in `PostUpdate` (before `TransformSystems::Propagate`):
/// maps each Avian 3D ragdoll rigidbody back into its glTF bone's local `Transform` while
/// preserving every bone's scale (lineman build + head counter-scale) and keeping `Hand.R` accurate!
fn sync_ragdoll_to_skeleton(
    mut players: Query<(&FootballPlayer, &ActiveRagdoll, &mut Transform), Without<RagdollPart>>,
    rb_query: Query<&Transform, (With<RagdollPart>, Without<FootballPlayer>)>,
    children_query: Query<&Children>,
    mut bone_tfs: Query<&mut Transform, (Without<FootballPlayer>, Without<RagdollPart>)>,
) {
    for (fp, ragdoll, mut root_tf) in &mut players {
        // Keep player root (x, z) tracking the ragdoll pelvis so yardline, TD/OOB, and touch-down checks stay exact!
        let center_y = 1.88 * fp.build_scale.y * 0.5;
        if let Ok(pelvis_tf) = rb_query.get(ragdoll.pelvis_rb) {
            root_tf.translation.x = pelvis_tf.translation.x;
            root_tf.translation.z = pelvis_tf.translation.z;
            root_tf.translation.y = center_y;
        }

        // Compute world affine of `rig_root` (WorldAssetRoot child of `player_root`)
        let root_affine = root_tf.compute_affine();
        let Ok(rig_local) = bone_tfs.get(ragdoll.rig_root).copied() else {
            continue;
        };
        let rig_affine = root_affine * rig_local.compute_affine();

        // Find the glTF Armature parent node above `Hips` (typically 1 child below `rig_root`)
        let mut world_affines: HashMap<Entity, Affine3A> = HashMap::with_capacity(20);
        world_affines.insert(ragdoll.rig_root, rig_affine);

        // Propagate rig_root's immediate children (Armature node) so `Hips`'s parent affine is exact
        let mut hips_parent_affine = rig_affine;
        if let Ok(rig_children) = children_query.get(ragdoll.rig_root) {
            for child in rig_children.iter() {
                if let Ok(ctf) = bone_tfs.get(child).copied() {
                    let c_aff = rig_affine * ctf.compute_affine();
                    world_affines.insert(child, c_aff);
                    if let Ok(grand) = children_query.get(child) {
                        if let Some(hips_link) = ragdoll.links.first() {
                            if grand.contains(&hips_link.bone_entity) {
                                hips_parent_affine = c_aff;
                            }
                        }
                    }
                }
            }
        }

        // Helper to resolve an intermediate bone's world affine once its parent is updated
        let update_intermediates = |world_affines: &mut HashMap<Entity, Affine3A>,
                                    bone_tfs: &Query<
            &mut Transform,
            (Without<FootballPlayer>, Without<RagdollPart>),
        >| {
            for &(ibone, iparent) in &ragdoll.intermediate_bones {
                if !world_affines.contains_key(&ibone) {
                    if let Some(&p_aff) = world_affines.get(&iparent) {
                        if let Ok(itf) = bone_tfs.get(ibone) {
                            world_affines.insert(ibone, p_aff * itf.compute_affine());
                        }
                    }
                }
            }
        };

        // Walk all 11 ragdoll bones strictly top-down!
        for link in &ragdoll.links {
            update_intermediates(&mut world_affines, &bone_tfs);

            let Ok(rb_tf) = rb_query.get(link.rb_entity) else {
                continue;
            };
            let parent_aff = match link.parent_bone {
                None => hips_parent_affine,
                Some(pb) => match world_affines.get(&pb) {
                    Some(&a) => a,
                    None => continue,
                },
            };

            let (_ps, parent_rot, _pt) = parent_aff.to_scale_rotation_translation();
            let rb_rot = rb_tf.rotation;

            if let Ok(mut btf) = bone_tfs.get_mut(link.bone_entity) {
                btf.rotation = parent_rot.inverse() * rb_rot;
                if link.is_hips {
                    let hips_world_pos =
                        rb_tf.translation - rb_rot * (Vec3::Y * link.half_len);
                    btf.translation = parent_aff.inverse().transform_point3(hips_world_pos);
                }
                let updated_aff = parent_aff * btf.compute_affine();
                world_affines.insert(link.bone_entity, updated_aff);
            }
        }
    }
}

/// Blends the final ragdoll pose smoothly into the animated `GetUp` skeleton over `duration`.
fn blend_ragdoll_recovery_to_anim(
    mut commands: Commands,
    time: Res<Time>,
    mut blends: Query<(Entity, &mut RagdollRecoveryBlend), Without<ActiveRagdoll>>,
    mut bone_tfs: Query<&mut Transform, (Without<FootballPlayer>, Without<RagdollPart>)>,
) {
    let dt = time.delta_secs();
    for (entity, mut blend) in &mut blends {
        blend.elapsed += dt;
        let t = (blend.elapsed / blend.duration).clamp(0.0, 1.0);
        // Smoothstep easing so blend starts locked to ragdoll and dissolves seamlessly into GetUp!
        let smooth_t = t * t * (3.0 - 2.0 * t);
        let ragdoll_weight = 1.0 - smooth_t;

        if ragdoll_weight <= 0.005 {
            commands.entity(entity).remove::<RagdollRecoveryBlend>();
            continue;
        }

        for &(bone_e, snap_rot, snap_trans) in &blend.bone_snapshots {
            if let Ok(mut btf) = bone_tfs.get_mut(bone_e) {
                btf.rotation = btf.rotation.slerp(snap_rot, ragdoll_weight);
                if let Some(st) = snap_trans {
                    btf.translation = btf.translation.lerp(st, ragdoll_weight);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spherical_twist_axis_maps_swing_cone_along_bone_y() {
        // Avian 3D 0.8 SphericalJoint sets `swing_axis = twist_axis.any_orthonormal_vector()`.
        // Passing `Vec3::Z` guarantees `swing_axis` aligns with the bone length axis (`±Vec3::Y`)!
        let cone_axis = Vec3::Z.any_orthonormal_vector();
        assert!(
            cone_axis.y.abs() > 0.999,
            "Expected swing cone along bone Y axis, got {cone_axis:?}"
        );
    }

    #[test]
    fn hip_and_shoulder_rest_bases_point_down_forward_and_outward() {
        let pi = std::f32::consts::PI;
        let hip_l = Quat::from_rotation_x(pi + 0.34) * Quat::from_rotation_z(0.10);
        let hip_r = Quat::from_rotation_x(pi + 0.34) * Quat::from_rotation_z(-0.10);

        let dir_l = hip_l * Vec3::Y;
        let dir_r = hip_r * Vec3::Y;

        // Both thighs point down (-Y) and slightly forward (-Z) in Pelvis frame
        assert!(dir_l.y < -0.9 && dir_l.z < -0.25, "left hip dir={dir_l:?}");
        assert!(dir_r.y < -0.9 && dir_r.z < -0.25, "right hip dir={dir_r:?}");
        // Left thigh angles slightly left (-X), right thigh angles slightly right (+X)
        assert!(dir_l.x < -0.05 && dir_r.x > 0.05, "left={dir_l:?} right={dir_r:?}");
    }
}
