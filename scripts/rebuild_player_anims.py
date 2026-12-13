#!/usr/bin/env python3
"""
High-craft procedural NFL animation builder & GLB compiler for Grid-Iron (`assets/models/player.glb`).

Preserves 100% of the mesh, skinning, materials, PBR textures, and 19-bone skeleton from the
source `player.glb`, and replaces/expands the animation library with 41 biomechanically grounded,
asymmetric, full-body NFL animations (30 FPS, exact loop closure, auto-grounded foot contact,
hemisphere-continuous quaternions).

Also supports `--render-sheets <out_dir>` to render 3D-projected contact sheets (including
side-by-side OL vs DL trench battles at realistic engagement spacing) for visual QA.
"""

from __future__ import annotations

import argparse
import copy
import json
import math
import os
import struct
import sys
from typing import Callable, Dict, List, Optional, Tuple

TAU = math.tau
PI = math.pi

# ---------------------------------------------------------------------------
# Quaternion & Vector Math
# ---------------------------------------------------------------------------

def v3_add(a, b):
    return (a[0] + b[0], a[1] + b[1], a[2] + b[2])

def v3_sub(a, b):
    return (a[0] - b[0], a[1] - b[1], a[2] - b[2])

def v3_scale(a, s):
    return (a[0] * s, a[1] * s, a[2] * s)

def v3_dist(a, b):
    return math.sqrt((a[0] - b[0]) ** 2 + (a[1] - b[1]) ** 2 + (a[2] - b[2]) ** 2)

def q_norm(q):
    n = math.sqrt(q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3])
    if n < 1e-12:
        return (0.0, 0.0, 0.0, 1.0)
    return (q[0] / n, q[1] / n, q[2] / n, q[3] / n)

def q_mul(a, b):
    ax, ay, az, aw = a
    bx, by, bz, bw = b
    return (
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    )

def q_dot(a, b):
    return a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]

def q_rot(q, v):
    x, y, z, w = q
    vx, vy, vz = v
    tx = 2.0 * (y * vz - z * vy)
    ty = 2.0 * (z * vx - x * vz)
    tz = 2.0 * (x * vy - y * vx)
    return (
        vx + w * tx + (y * tz - z * ty),
        vy + w * ty + (z * tx - x * tz),
        vz + w * tz + (x * ty - y * tx),
    )

def euler_deg_to_quat(rx_deg: float, ry_deg: float, rz_deg: float) -> Tuple[float, float, float, float]:
    """Intrinsic Z-Y-X / extrinsic X-Y-Z Euler (matching original glTF delta convention)."""
    hx = math.radians(rx_deg) * 0.5
    hy = math.radians(ry_deg) * 0.5
    hz = math.radians(rz_deg) * 0.5
    cx, sx = math.cos(hx), math.sin(hx)
    cy, sy = math.cos(hy), math.sin(hy)
    cz, sz = math.cos(hz), math.sin(hz)
    # q = qz * qy * qx (standard XYZ Euler)
    qx = sx * cy * cz - cx * sy * sz
    qy = cx * sy * cz + sx * cy * sz
    qz = cx * cy * sz - sx * sy * cz
    qw = cx * cy * cz + sx * sy * sz
    return q_norm((qx, qy, qz, qw))

def q_angle_deg(a, b) -> float:
    d = abs(max(-1.0, min(1.0, q_dot(a, b))))
    return math.degrees(2.0 * math.acos(d))

# ---------------------------------------------------------------------------
# Athletic Shaping Curves
# ---------------------------------------------------------------------------

def clamp(x: float, lo: float, hi: float) -> float:
    return lo if x < lo else (hi if x > hi else x)

def lerp(a: float, b: float, t: float) -> float:
    return a + (b - a) * t

def smoothstep(t: float) -> float:
    t = clamp(t, 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)

def smootherstep(t: float) -> float:
    t = clamp(t, 0.0, 1.0)
    return t * t * t * (t * (t * 6.0 - 15.0) + 10.0)

def keyframe_curve(t: float, keys: List[Tuple[float, float]]) -> float:
    """Smoothstep piecewise interpolation over sorted (time_frac, value) pairs."""
    if t <= keys[0][0]:
        return keys[0][1]
    for i in range(len(keys) - 1):
        t0, v0 = keys[i]
        t1, v1 = keys[i + 1]
        if t <= t1:
            u = (t - t0) / max(1e-6, t1 - t0)
            return lerp(v0, v1, smoothstep(u))
    return keys[-1][1]

def strike_env(t: float, peak_t: float = 0.25, hold: float = 0.12) -> float:
    """Explosive fast strike to 1.0 at peak_t, brief contact hold, athletic recovery."""
    if t < peak_t:
        u = clamp(t / max(1e-5, peak_t), 0.0, 1.0)
        return 1.0 - (1.0 - u) ** 3  # snappy ease-out explosion
    elif t < peak_t + hold:
        return 1.0
    else:
        u = clamp((t - peak_t - hold) / max(1e-5, 1.0 - peak_t - hold), 0.0, 1.0)
        return 1.0 - smoothstep(u)

def periodic_pulse(phase: float, center: float, width: float) -> float:
    """Smooth periodic bell pulse on [0, 1) with wraparound."""
    d = abs(((phase - center + 0.5) % 1.0) - 0.5)
    if d >= width:
        return 0.0
    return 0.5 * (1.0 + math.cos(PI * d / width))

# ---------------------------------------------------------------------------
# Skeleton Descriptor & Forward Kinematics
# ---------------------------------------------------------------------------

BONE_NAMES = [
    "Hips", "Spine", "Chest", "Neck", "Head",
    "Shoulder.L", "UpperArm.L", "LowerArm.L", "Hand.L",
    "Shoulder.R", "UpperArm.R", "LowerArm.R", "Hand.R",
    "UpperLeg.L", "LowerLeg.L", "Foot.L",
    "UpperLeg.R", "LowerLeg.R", "Foot.R",
]

MIRROR_BONE_PAIR = {
    "Shoulder.L": "Shoulder.R", "Shoulder.R": "Shoulder.L",
    "UpperArm.L": "UpperArm.R", "UpperArm.R": "UpperArm.L",
    "LowerArm.L": "LowerArm.R", "LowerArm.R": "LowerArm.L",
    "Hand.L": "Hand.R", "Hand.R": "Hand.L",
    "UpperLeg.L": "UpperLeg.R", "UpperLeg.R": "UpperLeg.L",
    "LowerLeg.L": "LowerLeg.R", "LowerLeg.R": "LowerLeg.L",
    "Foot.L": "Foot.R", "Foot.R": "Foot.L",
}

class Skeleton:
    def __init__(self, gltf: dict):
        self.nodes = gltf["nodes"]
        self.name_to_idx: Dict[str, int] = {}
        self.parent: Dict[int, int] = {}
        self.rest_t: Dict[int, Tuple[float, float, float]] = {}
        self.rest_r: Dict[int, Tuple[float, float, float, float]] = {}
        for i, n in enumerate(self.nodes):
            if "name" in n:
                self.name_to_idx[n["name"]] = i
            for c in n.get("children", []):
                self.parent[c] = i
            t = n.get("translation", [0.0, 0.0, 0.0])
            r = n.get("rotation", [0.0, 0.0, 0.0, 1.0])
            self.rest_t[i] = (float(t[0]), float(t[1]), float(t[2]))
            self.rest_r[i] = q_norm((float(r[0]), float(r[1]), float(r[2]), float(r[3])))
        # Precompute parent chains for all 19 bones
        self.chains: Dict[str, List[int]] = {}
        for b in BONE_NAMES:
            idx = self.name_to_idx[b]
            ch = []
            cur = idx
            while cur is not None:
                ch.append(cur)
                cur = self.parent.get(cur)
            ch.reverse()
            self.chains[b] = ch

    def eval_world_positions(
        self,
        hips_offset: Tuple[float, float, float],
        bone_eulers_deg: Dict[str, Tuple[float, float, float]],
    ) -> Dict[str, Tuple[float, float, float]]:
        trans = dict(self.rest_t)
        rots = dict(self.rest_r)
        hips_idx = self.name_to_idx["Hips"]
        rt = self.rest_t[hips_idx]
        trans[hips_idx] = (rt[0] + hips_offset[0], rt[1] + hips_offset[1], rt[2] + hips_offset[2])
        for b, (rx, ry, rz) in bone_eulers_deg.items():
            idx = self.name_to_idx[b]
            rots[idx] = q_norm(q_mul(self.rest_r[idx], euler_deg_to_quat(rx, ry, rz)))

        out: Dict[str, Tuple[float, float, float]] = {}
        for b in BONE_NAMES:
            p = (0.0, 0.0, 0.0)
            q = (0.0, 0.0, 0.0, 1.0)
            for c in self.chains[b]:
                p = v3_add(p, q_rot(q, trans[c]))
                q = q_mul(q, rots[c])
            out[b] = p
        return out

    def ground_hips_y(
        self,
        hips_offset: Tuple[float, float, float],
        bone_eulers_deg: Dict[str, Tuple[float, float, float]],
        target_foot_y: float = 0.055,
        air_lift: float = 0.0,
    ) -> Tuple[float, float, float]:
        """Adjusts hips Y so the lowest ankle sits cleanly at target_foot_y + air_lift."""
        pts = self.eval_world_positions(hips_offset, bone_eulers_deg)
        min_foot_y = min(pts["Foot.L"][1], pts["Foot.R"][1])
        dy = (target_foot_y + air_lift) - min_foot_y
        return (hips_offset[0], hips_offset[1] + dy, hips_offset[2])


def mirror_pose(
    hips_off: Tuple[float, float, float],
    eulers: Dict[str, Tuple[float, float, float]],
) -> Tuple[Tuple[float, float, float], Dict[str, Tuple[float, float, float]]]:
    """Exact left-right mirror of a pose (negates X offset, negates Y & Z rotations, swaps .L/.R)."""
    m_hips = (-hips_off[0], hips_off[1], hips_off[2])
    m_eulers: Dict[str, Tuple[float, float, float]] = {}
    for b, (rx, ry, rz) in eulers.items():
        tb = MIRROR_BONE_PAIR.get(b, b)
        m_eulers[tb] = (rx, -ry, -rz)
    return m_hips, m_eulers


def add_pose(base: Dict[str, Tuple[float, float, float]], delta: Dict[str, Tuple[float, float, float]]) -> Dict[str, Tuple[float, float, float]]:
    out = dict(base)
    for k, (rx, ry, rz) in delta.items():
        bx, by, bz = out.get(k, (0.0, 0.0, 0.0))
        out[k] = (bx + rx, by + ry, bz + rz)
    return out


# ---------------------------------------------------------------------------
# Pose Functions for All 41 NFL Animations
# Each returns (hips_offset_xyz, bone_eulers_deg, auto_ground_params_or_None)
# auto_ground_params = (target_foot_y, air_lift) or None (use raw hips_offset)
# ---------------------------------------------------------------------------

PoseResult = Tuple[Tuple[float, float, float], Dict[str, Tuple[float, float, float]], Optional[Tuple[float, float]]]


def pose_idle(t: float) -> PoseResult:
    """Athletic football ready stance — live breathing, subtle weight shift, alert head scan."""
    s1 = math.sin(TAU * t)
    s2 = math.sin(TAU * t * 2.0)
    c1 = math.cos(TAU * t)
    e = {
        "Hips": (-9.0 + 1.0 * s1, 2.5 * s1, 1.8 * c1),
        "Spine": (-8.0 + 1.8 * s1, -2.0 * s1, -1.2 * c1),
        "Chest": (-6.0 + 2.2 * s1, -2.5 * s1, -1.0 * c1),
        "Neck": (8.0 - 1.5 * s1, 3.5 * c1, 0.0),
        "Head": (10.0 - 1.5 * s1, 8.0 * math.sin(TAU * t + 0.4), 1.5 * s1),
        "Shoulder.L": (0.0, 2.0 * s1, 3.0 + 2.5 * s1),
        "UpperArm.L": (18.0 + 4.0 * s1, 6.0, 15.0 + 2.0 * c1),
        "LowerArm.L": (34.0 + 6.0 * s1, 0.0, -9.0),
        "Hand.L": (6.0 + 3.0 * s1, 0.0, -6.0),
        "Shoulder.R": (0.0, -2.0 * s1, -3.0 - 2.5 * s1),
        "UpperArm.R": (18.0 - 3.0 * s1, -6.0, -15.0 - 2.0 * c1),
        "LowerArm.R": (36.0 - 5.0 * s1, 0.0, 9.0),
        "Hand.R": (6.0 - 3.0 * s1, 0.0, 6.0),
        "UpperLeg.L": (26.0 + 2.5 * c1, 7.0, 10.0 + 1.5 * s1),
        "LowerLeg.L": (-34.0 - 3.0 * c1, 0.0, -5.0),
        "Foot.L": (14.0 + 1.5 * c1, 0.0, -4.0),
        "UpperLeg.R": (22.0 - 2.5 * c1, -7.0, -10.0 - 1.5 * s1),
        "LowerLeg.R": (-30.0 + 3.0 * c1, 0.0, 5.0),
        "Foot.R": (13.0 - 1.5 * c1, 0.0, 4.0),
    }
    return (0.022 * c1, -0.09 + 0.008 * s2, 0.01 * s1), e, (0.055, 0.0)


# ---- PRE-SNAP TRENCH STANCES (Planted hands ON the turf / football, alive breathing, coiled!) ----

def pose_three_point_right(t: float) -> PoseResult:
    """
    Right-hand-down 3-point stance (DL / RG / RT run):
    - Right arm extended firmly down-and-forward under the right shoulder with knuckles/fingertips
      PINNED SQUARELY ON THE TURF (tip.y ~ 0.005..0.012m, z ~ -0.38m, x ~ +0.16m) across ALL frames!
    - Hips low & coiled (~0.56m), back flat & loaded, eyes up locked across the LOS!
    - Left forearm rested athletically on left thigh; subtle head-scan & left-side breathing while
      planted down-hand & cleats NEVER float off the grass!
    """
    br = math.sin(TAU * t)
    scan = math.sin(TAU * t + 0.6)
    e = {
        "Hips": (-55.0, 6.0, -2.0),
        "Spine": (-26.0, -3.0, 1.5),
        "Chest": (-15.0, -4.0, 1.5 + 0.8 * br),
        "Neck": (42.0, 2.0 * scan, 0.0),
        "Head": (48.0 - 1.2 * br, 6.0 * scan, 0.0),
        # Left forearm rested across left thigh, coiled to strike!
        "Shoulder.L": (4.0 + 1.5 * br, 0.0, -4.0),
        "UpperArm.L": (64.0 + 2.0 * br, 10.0, 12.0),
        "LowerArm.L": (84.0 - 2.0 * br, 0.0, -18.0),
        "Hand.L": (-14.0, 0.0, -8.0),
        # Right arm reaches DOWN & FORWARD under right shoulder: knuckles/fingers FLUSH ON THE GRASS (y ~ 0.00m)!
        "Shoulder.R": (-5.0, 0.0, 10.0),
        "UpperArm.R": (102.0, 6.0, -14.0),
        "LowerArm.R": (4.0, 0.0, 0.0),
        "Hand.R": (-52.0, 0.0, 0.0),
        # Deep coiled staggered power base: left foot up, right foot staggered back on toe!
        "UpperLeg.L": (87.0, 12.0, 14.0),
        "LowerLeg.L": (-104.0, 0.0, -6.0),
        "Foot.L": (34.0, 0.0, -4.0),
        "UpperLeg.R": (64.0, -10.0, -14.0),
        "LowerLeg.R": (-88.0, 0.0, 6.0),
        "Foot.R": (16.0, 0.0, 4.0),
    }
    return (0.0, -0.44, 0.24), e, (0.088, 0.0)


def pose_three_point_left(t: float) -> PoseResult:
    ho, e, g = pose_three_point_right(t)
    mho, me = mirror_pose(ho, e)
    return mho, me, g


def pose_ol_center_stance(t: float) -> PoseResult:
    """
    Shotgun Center stance:
    - Wide, low, square athletic base with knees deeply loaded.
    - Right hand reaches cleanly DOWN & DEAD-CENTER onto the football at (0.0, 0.14..0.21, -0.30),
      staying PINNED on the laces across all frames while head scans the MIKE linebacker!
    - Left forearm rested out on left thigh (clear of the football!).
    """
    br = math.sin(TAU * t)
    scan = math.sin(TAU * t + 0.3)
    e = {
        "Hips": (-53.0, 0.0, 0.0),
        "Spine": (-26.0, 0.0, 0.0),
        "Chest": (-15.0, -3.0, 0.6 * br),
        "Neck": (41.0, 3.0 * scan, 0.0),
        "Head": (46.0 - 1.2 * br, 9.0 * scan, 0.0),
        # Left forearm rested out on left thigh (cleanly clear of the football!)
        "Shoulder.L": (4.0 + 1.5 * br, 0.0, -4.0),
        "UpperArm.L": (56.0 + 2.0 * br, 2.0, 22.0),
        "LowerArm.L": (84.0 - 2.0 * br, 0.0, -8.0),
        "Hand.L": (-12.0, 0.0, -6.0),
        # Right hand reaches straight down & centered onto the top/laces of the football at (0, 0.14..0.21, -0.30)!
        "Shoulder.R": (-4.0, 0.0, 16.0),
        "UpperArm.R": (94.0, -10.0, 6.0),
        "LowerArm.R": (18.0, 0.0, 6.0),
        "Hand.R": (-34.0, 0.0, 4.0),
        # Wide square snapping base
        "UpperLeg.L": (84.0, 14.0, 18.0),
        "LowerLeg.L": (-100.0, 0.0, -8.0),
        "Foot.L": (32.0, 0.0, -6.0),
        "UpperLeg.R": (84.0, -14.0, -18.0),
        "LowerLeg.R": (-100.0, 0.0, 8.0),
        "Foot.R": (32.0, 0.0, 6.0),
    }
    return (0.0, -0.42, 0.24), e, (0.088, 0.0)


def pose_ol_two_point_right(t: float) -> PoseResult:
    """Right Tackle 2-point pass-pro stance: deep athletic crouch, inside forearm on thigh, outside hand cocked!"""
    br = math.sin(TAU * t)
    scan = math.sin(TAU * t + 0.8)
    e = {
        "Hips": (-32.0 + 1.0 * br, -8.0, 0.0),
        "Spine": (-18.0 + 1.8 * br, 4.0, 0.0),
        "Chest": (-10.0 + 1.8 * br, 4.0, 0.0),
        "Neck": (24.0 - 1.2 * br, 3.0 * scan, 0.0),
        "Head": (30.0 - 1.5 * br, 7.0 * scan, 0.0),
        # Left (inside) forearm resting lightly on left thigh
        "Shoulder.L": (2.0, 0.0, -6.0),
        "UpperArm.L": (50.0 + 2.0 * br, 14.0, 6.0),
        "LowerArm.L": (76.0 - 2.0 * br, 0.0, -18.0),
        "Hand.L": (-14.0, 0.0, -8.0),
        # Right (outside) hand poised/cocked tight near outside hip ready to punch edge rusher!
        "Shoulder.R": (2.0, 0.0, 6.0),
        "UpperArm.R": (38.0 + 2.0 * br, -10.0, -10.0),
        "LowerArm.R": (84.0 - 2.0 * br, 0.0, 14.0),
        "Hand.R": (-16.0, 0.0, 8.0),
        "UpperLeg.L": (62.0 + 1.2 * br, 10.0, 14.0),
        "LowerLeg.L": (-74.0 - 1.5 * br, 0.0, -6.0),
        "Foot.L": (26.0, 0.0, -4.0),
        "UpperLeg.R": (42.0 + 0.8 * br, -12.0, -16.0),
        "LowerLeg.R": (-66.0 - 1.0 * br, 0.0, 6.0),
        "Foot.R": (18.0, 0.0, 4.0),
    }
    return (0.0, -0.26 + 0.006 * br, 0.14), e, (0.088, 0.0)


def pose_ol_two_point_left(t: float) -> PoseResult:
    ho, e, g = pose_ol_two_point_right(t)
    mho, me = mirror_pose(ho, e)
    return mho, me, g


# ---- TRUE NFL KICK-SLIDE PASS SETS (ZERO frozen bones!) ----

def pose_pass_set_left(t: float) -> PoseResult:
    """
    Left Tackle / Left Guard authentic 45-degree Kick-Slide Pass Set:
    - Phase 0.0..0.45: Left (outside) foot kicks back & left, right leg pushes off.
    - Phase 0.45..1.00: Right (inside) foot slides smoothly back under hip to re-establish wide base.
    - Hips stay low and level ("sitting in the chair"), hands holstered tight at chest ready to punch!
    """
    # Kick phase: left foot steps back-out at 0.25, plants at 0.45; right slides in at 0.72
    kick_l = periodic_pulse(t, 0.26, 0.26)
    slide_r = periodic_pulse(t, 0.74, 0.26)
    s = math.sin(TAU * t)
    c = math.cos(TAU * t)

    # Torso angled slightly open (facing outside rusher at ~22 deg), low knees
    e = {
        "Hips": (-22.0 - 2.5 * kick_l, 16.0 + 4.5 * s, 2.5 * c),
        "Spine": (-12.0 + 2.0 * s, 6.0 - 3.0 * s, -2.0 * c),
        "Chest": (-8.0 + 2.5 * s, 4.0 - 3.5 * s, -1.5 * c),
        "Neck": (18.0 - 1.5 * s, -10.0 + 2.0 * s, 0.0),
        "Head": (22.0 - 1.5 * s, -14.0 + 4.0 * c, 0.0),
        # Hands holstered tight & loaded at chest/ribs, subtle athletic jab rhythm
        "Shoulder.L": (4.0 + 3.0 * kick_l, 6.0, 5.0 + 2.5 * s),
        "UpperArm.L": (44.0 + 10.0 * kick_l - 4.0 * slide_r, 18.0, 14.0),
        "LowerArm.L": (92.0 - 14.0 * kick_l + 6.0 * slide_r, 0.0, -14.0),
        "Hand.L": (-26.0 - 6.0 * kick_l, 0.0, -8.0),
        "Shoulder.R": (4.0 + 3.0 * slide_r, -6.0, -5.0 - 2.5 * s),
        "UpperArm.R": (48.0 + 9.0 * slide_r - 3.0 * kick_l, -18.0, -14.0),
        "LowerArm.R": (88.0 - 12.0 * slide_r + 6.0 * kick_l, 0.0, 14.0),
        "Hand.R": (-26.0 - 6.0 * slide_r, 0.0, 8.0),
        # Left (kick) leg: kicks backward & outward with dynamic knee/ankle flex
        "UpperLeg.L": (46.0 - 16.0 * kick_l + 6.0 * slide_r, 14.0, 18.0 + 14.0 * kick_l),
        "LowerLeg.L": (-64.0 + 16.0 * kick_l - 8.0 * slide_r, 0.0, -8.0),
        "Foot.L": (24.0 - 14.0 * kick_l + 6.0 * slide_r, 0.0, -6.0),
        # Right (post/slide) leg: drives off, then lifts & slides smoothly underneath
        "UpperLeg.R": (50.0 + 10.0 * kick_l - 14.0 * slide_r, -10.0, -14.0 - 10.0 * slide_r),
        "LowerLeg.R": (-62.0 - 10.0 * kick_l + 18.0 * slide_r, 0.0, 8.0),
        "Foot.R": (22.0 + 8.0 * kick_l - 16.0 * slide_r, 0.0, 6.0),
    }
    hips_x = -0.055 * kick_l + 0.035 * slide_r
    hips_z = 0.045 * kick_l - 0.025 * slide_r
    return (hips_x, -0.22 - 0.02 * kick_l, hips_z), e, (0.055, 0.0)


def pose_pass_set_right(t: float) -> PoseResult:
    ho, e, g = pose_pass_set_left(t)
    mho, me = mirror_pose(ho, e)
    return mho, me, g


# ---- NEW AUTHENTIC TRENCH COMBAT ANIMATIONS (NO MORE HOLDING HANDS!) ----

def pose_ol_pass_punch(t: float) -> PoseResult:
    """
    OL Pass Protection VIOLENT INSIDE PUNCH (one-shot, 0.42s):
    Hands start holstered tight at chest/ribs, then EXPLODE UP & FORWARD into defender's
    breastplate (y ~ 1.15-1.26m, wide ~0.34m inside shoulder pads), hips snap forward, then recoil!
    """
    p = strike_env(t, peak_t=0.28, hold=0.18)
    load = periodic_pulse(t * 0.5, 0.06, 0.08)
    e = {
        "Hips": (-20.0 - 6.0 * p + 2.0 * load, -4.0 * p, 0.0),
        "Spine": (-10.0 - 4.0 * p + 3.0 * load, 3.0 * p, 0.0),
        "Chest": (-5.0 - 4.0 * p + 4.0 * load, 4.0 * p, 0.0),
        "Neck": (14.0 + 6.0 * p, 0.0, 0.0),
        "Head": (18.0 + 7.0 * p, -3.0 * p, 0.0),
        # Shoulders protract forward (-rz on L, +rz on R) into shoulder-width breastplate strike (~0.34m apart)!
        "Shoulder.L": (4.0 + 8.0 * p, 0.0, -8.0 * p),
        "UpperArm.L": (62.0 + 62.0 * p - 10.0 * load, -26.0 * p, 14.0),
        "LowerArm.L": (102.0 - 68.0 * p + 10.0 * load, 0.0, 6.0 * p),
        "Hand.L": (-24.0 - 34.0 * p, 0.0, -4.0),
        "Shoulder.R": (4.0 + 8.0 * p, 0.0, 8.0 * p),
        "UpperArm.R": (64.0 + 60.0 * p - 10.0 * load, 26.0 * p, -14.0),
        "LowerArm.R": (100.0 - 66.0 * p + 10.0 * load, 0.0, -6.0 * p),
        "Hand.R": (-24.0 - 34.0 * p, 0.0, 4.0),
        # Power step planting into turf as hands land
        "UpperLeg.L": (54.0 + 10.0 * p, 12.0, 18.0),
        "LowerLeg.L": (-66.0 - 8.0 * p, 0.0, -8.0),
        "Foot.L": (24.0 + 6.0 * p, 0.0, -6.0),
        "UpperLeg.R": (42.0 - 8.0 * p, -12.0, -18.0),
        "LowerLeg.R": (-60.0 + 6.0 * p, 0.0, 8.0),
        "Foot.R": (20.0 - 6.0 * p, 0.0, 6.0),
    }
    return (0.0, -0.22 - 0.02 * p, -0.09 * p + 0.03 * load), e, (0.055, 0.0)


def pose_ol_pass_mirror(t: float) -> PoseResult:
    """
    OL Pass Protection Active Mirror & Independent Hand-Reset (loop, 0.72s):
    Asymmetric alternating punch-and-reset at CHEST HEIGHT (y ~ 1.12-1.26m), wide low chair base,
    active choppy footwork mirroring the rusher's hips — NEVER symmetrical hand-holding!
    """
    s1 = math.sin(TAU * t)
    c1 = math.cos(TAU * t)
    jab_l = periodic_pulse(t, 0.22, 0.22)
    jab_r = periodic_pulse(t, 0.72, 0.22)
    step_l = periodic_pulse(t, 0.25, 0.22)
    step_r = periodic_pulse(t, 0.75, 0.22)

    e = {
        "Hips": (-18.0 - 2.0 * math.sin(TAU * t * 2.0), 8.0 * s1, 3.0 * c1),
        "Spine": (-10.0 + 2.0 * s1, -6.0 * s1, -2.5 * c1),
        "Chest": (-6.0 + 3.0 * s1, -10.0 * s1 + 9.0 * jab_l - 9.0 * jab_r, -2.0 * c1),
        "Neck": (16.0, 5.0 * s1, 0.0),
        "Head": (20.0 - 2.0 * c1, 6.0 * s1, 0.0),
        # Independent alternating inside chest-punches (left posts while right reloads & fires!)
        "Shoulder.L": (4.0 + 6.0 * jab_l, 0.0, -12.0 * jab_l),
        "UpperArm.L": (80.0 + 44.0 * jab_l - 16.0 * jab_r, 8.0, 14.0),
        "LowerArm.L": (86.0 - 52.0 * jab_l + 16.0 * jab_r, 0.0, -10.0),
        "Hand.L": (-28.0 - 28.0 * jab_l, 0.0, -4.0),
        "Shoulder.R": (4.0 + 6.0 * jab_r, 0.0, 12.0 * jab_r),
        "UpperArm.R": (82.0 + 42.0 * jab_r - 18.0 * jab_l, -8.0, -14.0),
        "LowerArm.R": (84.0 - 52.0 * jab_r + 16.0 * jab_l, 0.0, 10.0),
        "Hand.R": (-28.0 - 28.0 * jab_r, 0.0, 4.0),
        # Wide choppy anchor base shifting weight laterally
        "UpperLeg.L": (54.0 + 14.0 * step_l - 8.0 * step_r, 14.0, 20.0 + 5.0 * step_l),
        "LowerLeg.L": (-66.0 - 16.0 * step_l + 8.0 * step_r, 0.0, -8.0),
        "Foot.L": (24.0 - 10.0 * step_l, 0.0, -6.0),
        "UpperLeg.R": (46.0 + 14.0 * step_r - 8.0 * step_l, -14.0, -20.0 - 5.0 * step_r),
        "LowerLeg.R": (-62.0 - 16.0 * step_r + 8.0 * step_l, 0.0, 8.0),
        "Foot.R": (24.0 - 10.0 * step_r, 0.0, 6.0),
    }
    return (0.045 * s1, -0.22, 0.03 * c1 - 0.03 * (jab_l + jab_r)), e, (0.055, 0.0)


def pose_ol_anchor_recoil(t: float) -> PoseResult:
    """
    OL Heavy Bull-Rush Anchor & Recoil (loop, 0.56s):
    Hips dropped ultra-low into the chair, torso bracing upright/back against massive forward force,
    cleats rapidly chopping/digging into turf, arms locked fighting upward under the rusher's chest!
    """
    chop_l = periodic_pulse(t, 0.25, 0.22)
    chop_r = periodic_pulse(t, 0.75, 0.22)
    jolt = math.sin(TAU * t * 2.0)
    s = math.sin(TAU * t)
    e = {
        "Hips": (-14.0 + 3.0 * jolt, 6.0 * s, 3.0 * s),
        "Spine": (-2.0 + 5.0 * jolt, -4.0 * s, -2.0 * s),
        "Chest": (4.0 + 6.0 * jolt, -5.0 * s, -2.0 * s),
        "Neck": (8.0 - 4.0 * jolt, 0.0, 0.0),
        "Head": (10.0 - 5.0 * jolt, 4.0 * s, 0.0),
        # Arms straining hard inside at chest height, elbows jammed in, hands pushing upward!
        "Shoulder.L": (8.0, 0.0, -8.0 + 4.0 * jolt),
        "UpperArm.L": (92.0 - 14.0 * jolt + 10.0 * chop_l, 8.0, 12.0),
        "LowerArm.L": (68.0 + 20.0 * jolt - 14.0 * chop_l, 0.0, -12.0),
        "Hand.L": (-40.0, 0.0, -6.0),
        "Shoulder.R": (8.0, 0.0, 8.0 - 4.0 * jolt),
        "UpperArm.R": (94.0 - 14.0 * jolt + 10.0 * chop_r, -8.0, -12.0),
        "LowerArm.R": (64.0 + 20.0 * jolt - 14.0 * chop_r, 0.0, 12.0),
        "Hand.R": (-40.0, 0.0, 6.0),
        # Deep wide anchor crouch, feet rapidly digging back into turf
        "UpperLeg.L": (66.0 + 16.0 * chop_l - 8.0 * chop_r, 16.0, 22.0),
        "LowerLeg.L": (-82.0 - 14.0 * chop_l + 8.0 * chop_r, 0.0, -10.0),
        "Foot.L": (30.0 - 14.0 * chop_l, 0.0, -8.0),
        "UpperLeg.R": (62.0 + 16.0 * chop_r - 8.0 * chop_l, -16.0, -22.0),
        "LowerLeg.R": (-78.0 - 14.0 * chop_r + 8.0 * chop_l, 0.0, 10.0),
        "Foot.R": (28.0 - 14.0 * chop_r, 0.0, 8.0),
    }
    return (0.03 * s, -0.30, 0.09 + 0.035 * jolt), e, (0.055, 0.0)


def pose_ol_run_drive(t: float) -> PoseResult:
    """
    OL Explosive Run-Blocking Drive Block (loop, 0.56s):
    Low pad level (-42 deg forward lean), head UP & eyes on defender's numbers, tight inside
    forearms driving UPWARD (y ~ 1.12-1.26m) to lift defender off his cleats, violent leg drive!
    """
    drive_l = math.sin(TAU * t)
    drive_r = -drive_l
    lift_l = max(0.0, math.cos(TAU * t))
    lift_r = max(0.0, -math.cos(TAU * t))
    e = {
        "Hips": (-26.0 - 3.0 * math.sin(TAU * t * 2.0), 10.0 * drive_l, 3.5 * drive_l),
        "Spine": (-11.0 - 2.0 * drive_l, -7.0 * drive_l, -2.5 * drive_l),
        "Chest": (-5.0 + 3.0 * math.sin(TAU * t * 2.0), -9.0 * drive_l, -2.0 * drive_l),
        "Neck": (24.0, 4.0 * drive_l, 0.0),
        "Head": (28.0, 4.0 * drive_l, 0.0),
        # Tight inside forearms driving UPWARD under defender's shoulder pads (~0.34m breastplate width)!
        "Shoulder.L": (8.0 + 5.0 * lift_l, 0.0, -8.0),
        "UpperArm.L": (104.0 + 16.0 * lift_l - 8.0 * lift_r, -24.0, 14.0),
        "LowerArm.L": (70.0 - 24.0 * lift_l + 8.0 * lift_r, 0.0, 6.0),
        "Hand.L": (-44.0, 0.0, -4.0),
        "Shoulder.R": (8.0 + 5.0 * lift_r, 0.0, 8.0),
        "UpperArm.R": (106.0 + 16.0 * lift_r - 8.0 * lift_l, 24.0, -14.0),
        "LowerArm.R": (68.0 - 24.0 * lift_r + 8.0 * lift_l, 0.0, -6.0),
        "Hand.R": (-44.0, 0.0, 4.0),
        # Violent chopping sled-drive legs pushing turf backward!
        "UpperLeg.L": (32.0 + 34.0 * drive_l, 8.0, 14.0),
        "LowerLeg.L": (-52.0 - 28.0 * lift_l + 14.0 * max(0.0, -drive_l), 0.0, -6.0),
        "Foot.L": (16.0 - 26.0 * max(0.0, -drive_l) + 12.0 * lift_l, 0.0, -4.0),
        "UpperLeg.R": (32.0 + 34.0 * drive_r, -8.0, -14.0),
        "LowerLeg.R": (-52.0 - 28.0 * lift_r + 14.0 * max(0.0, -drive_r), 0.0, 6.0),
        "Foot.R": (16.0 - 26.0 * max(0.0, -drive_r) + 12.0 * lift_r, 0.0, 4.0),
    }
    return (0.03 * drive_l, -0.24, -0.08 - 0.025 * math.sin(TAU * t * 2.0)), e, (0.055, 0.0)


def pose_ol_reach_block(t: float) -> PoseResult:
    """
    OL Zone Reach / Wash Block (loop, 0.62s):
    Torso & hips rotated ~32 deg laterally to hook & turn the defender out of the rushing lane!
    """
    s = math.sin(TAU * t)
    c = math.cos(TAU * t)
    e = {
        "Hips": (-22.0, -28.0 + 8.0 * s, -4.0 + 3.0 * c),
        "Spine": (-10.0, -10.0 + 5.0 * s, -2.0),
        "Chest": (-5.0, -8.0 + 6.0 * s, -2.0),
        "Neck": (18.0, 20.0 - 4.0 * s, 0.0),
        "Head": (22.0, 22.0 - 4.0 * s, 0.0),
        # Left (playside hook) arm reaches high & across to seal defender's outside shoulder pad!
        "Shoulder.L": (8.0, 0.0, -16.0 - 6.0 * s),
        "UpperArm.L": (118.0 + 14.0 * s, 12.0, 6.0),
        "LowerArm.L": (48.0 - 16.0 * s, 0.0, -16.0),
        "Hand.L": (-36.0, 0.0, -10.0),
        # Right hand punches tight inside ribs to steer & torque hips
        "Shoulder.R": (6.0, 0.0, 10.0 + 6.0 * s),
        "UpperArm.R": (90.0 - 12.0 * s, -12.0, -16.0),
        "LowerArm.R": (82.0 + 14.0 * s, 0.0, 12.0),
        "Hand.R": (-28.0, 0.0, 6.0),
        # Wide lateral crossover reach steps
        "UpperLeg.L": (42.0 + 26.0 * s, 14.0, 22.0 + 10.0 * c),
        "LowerLeg.L": (-58.0 - 20.0 * max(0.0, c), 0.0, -8.0),
        "Foot.L": (20.0 - 12.0 * max(0.0, -s), 0.0, -6.0),
        "UpperLeg.R": (40.0 - 26.0 * s, -12.0, -16.0 - 10.0 * c),
        "LowerLeg.R": (-56.0 - 20.0 * max(0.0, -c), 0.0, 8.0),
        "Foot.R": (20.0 - 12.0 * max(0.0, s), 0.0, 6.0),
    }
    return (0.06 * s, -0.24, -0.05), e, (0.055, 0.0)


def pose_dl_bull_rush(t: float) -> PoseResult:
    """
    DL Violent Power Bull Rush — Classic NFL Long-Arm Stab (loop, 0.56s):
    46-degree aggressive forward lean! Right arm rammed STRAIGHT & LOCKED into OL's sternum
    (y ~ 1.15m!), left arm violently clubbing/ripping OL's elbow downward, massive sled-push drive!
    """
    drive_l = math.sin(TAU * t)
    drive_r = -drive_l
    lift_l = max(0.0, math.cos(TAU * t))
    lift_r = max(0.0, -math.cos(TAU * t))
    rip = periodic_pulse(t, 0.35, 0.25)

    e = {
        "Hips": (-30.0 - 3.0 * math.sin(TAU * t * 2.0), 16.0 + 8.0 * drive_l, -4.0 + 3.0 * drive_l),
        "Spine": (-12.0, 8.0 - 5.0 * drive_l, -3.0),
        "Chest": (-6.0, 14.0 - 6.0 * drive_l, -3.0),
        "Neck": (26.0, -16.0, 0.0),
        "Head": (30.0, -18.0, 0.0),
        # RIGHT ARM: LOCKED LONG-ARM STAB directly into OL's chest/sternum (straight, violent, chest-high!)
        "Shoulder.R": (12.0 + 4.0 * lift_r, 0.0, 22.0),
        "UpperArm.R": (134.0 + 6.0 * lift_r, -6.0, -10.0),
        "LowerArm.R": (12.0 - 6.0 * lift_r, 0.0, 4.0),
        "Hand.R": (-52.0, 0.0, 0.0),
        # LEFT ARM: Violent off-hand club/rip pulling OL's outside arm off balance!
        "Shoulder.L": (6.0 + 8.0 * rip, 0.0, -8.0),
        "UpperArm.L": (76.0 + 44.0 * rip, 16.0, 24.0 - 16.0 * rip),
        "LowerArm.L": (86.0 - 20.0 * rip, 0.0, -22.0),
        "Hand.L": (-16.0, 0.0, -12.0),
        # Deep explosive piston leg drive (45 deg push-off angle!)
        "UpperLeg.L": (24.0 + 38.0 * drive_l, 6.0, 12.0),
        "LowerLeg.L": (-48.0 - 34.0 * lift_l + 18.0 * max(0.0, -drive_l), 0.0, -5.0),
        "Foot.L": (10.0 - 30.0 * max(0.0, -drive_l) + 14.0 * lift_l, 0.0, -4.0),
        "UpperLeg.R": (24.0 + 38.0 * drive_r, -6.0, -12.0),
        "LowerLeg.R": (-48.0 - 34.0 * lift_r + 18.0 * max(0.0, -drive_r), 0.0, 5.0),
        "Foot.R": (10.0 - 30.0 * max(0.0, -drive_r) + 14.0 * lift_r, 0.0, 4.0),
    }
    return (0.03 * drive_l, -0.26, -0.10 - 0.02 * math.sin(TAU * t * 2.0)), e, (0.055, 0.0)


def pose_dl_hand_fight(t: float) -> PoseResult:
    """
    DL Active Hand-Fighting / Stack-and-Peek / Wrist-Chop (loop, 0.68s):
    Violent asymmetric hand combat — NEVER symmetrical palms out!
    - Beat 1 (t ~ 0.24): Right forearm whips violently DOWN & ACROSS to swat/chop OL's outside wrist off!
    - Beat 2 (t ~ 0.68): Left arm posts/stabs HIGH on OL's shoulder pad while head peeks into the gap!
    """
    chop_r = periodic_pulse(t, 0.24, 0.22)
    stab_l = periodic_pulse(t, 0.68, 0.24)
    peek = math.sin(TAU * t)
    c = math.cos(TAU * t)

    e = {
        "Hips": (-24.0 - 4.0 * chop_r, -14.0 + 20.0 * peek, -5.0 * c),
        "Spine": (-10.0, -8.0 + 12.0 * peek, -3.0 * c),
        "Chest": (-5.0 - 4.0 * chop_r, -12.0 + 22.0 * peek + 16.0 * chop_r - 14.0 * stab_l, -4.0 * c),
        "Neck": (20.0, 12.0 - 10.0 * peek, 4.0 * c),
        "Head": (24.0, 16.0 - 14.0 * peek, 5.0 * c),
        # LEFT ARM: High assertive stab/post on OL's shoulder pad (y ~ 1.25m!)
        "Shoulder.L": (8.0 + 10.0 * stab_l, 0.0, -16.0 * stab_l),
        "UpperArm.L": (84.0 + 52.0 * stab_l - 22.0 * chop_r, 12.0, 22.0 - 10.0 * stab_l),
        "LowerArm.L": (82.0 - 58.0 * stab_l + 14.0 * chop_r, 0.0, -16.0),
        "Hand.L": (-24.0 - 24.0 * stab_l, 0.0, -8.0),
        # RIGHT ARM: Violent downward-and-inward forearm chop clearing OL's wrists!
        "Shoulder.R": (6.0 + 10.0 * chop_r, 0.0, 14.0 * chop_r),
        "UpperArm.R": (110.0 - 64.0 * chop_r + 18.0 * stab_l, -22.0 + 36.0 * chop_r, -26.0 + 34.0 * chop_r),
        "LowerArm.R": (64.0 + 34.0 * chop_r - 20.0 * stab_l, 0.0, 22.0 - 12.0 * chop_r),
        "Hand.R": (-16.0 + 28.0 * chop_r, 0.0, 14.0),
        # Aggressive staggered DL fighting stance with active lateral weight transfer
        "UpperLeg.L": (56.0 + 14.0 * stab_l - 10.0 * chop_r, 12.0, 18.0),
        "LowerLeg.L": (-70.0 - 14.0 * stab_l + 10.0 * chop_r, 0.0, -8.0),
        "Foot.L": (26.0 - 10.0 * stab_l, 0.0, -6.0),
        "UpperLeg.R": (42.0 + 18.0 * chop_r - 10.0 * stab_l, -14.0, -18.0),
        "LowerLeg.R": (-58.0 - 16.0 * chop_r + 12.0 * stab_l, 0.0, 8.0),
        "Foot.R": (20.0 - 12.0 * chop_r, 0.0, 6.0),
    }
    return (0.06 * peek, -0.25, -0.04 - 0.04 * chop_r), e, (0.055, 0.0)


def pose_dl_swim_left(t: float) -> PoseResult:
    """
    DL Authentic Swim Move Left (one-shot, 0.52s):
    1. Right hand clubs/swats OL's outside arm down-right (0..0.30).
    2. Torso snaps THIN sideways (-54 deg yaw), LEFT arm arcs HIGH OVERHEAD (y > 1.50m!)
       and chops violently down over OL's right shoulder ("swimming over the top") (0.20..0.68).
    3. Explosive drive step past to the left squaring toward the QB (0.68..1.00)!
    """
    club = keyframe_curve(t, [(0.0, 0.0), (0.22, 1.0), (0.48, 0.2), (1.0, 0.0)])
    swim_up = keyframe_curve(t, [(0.0, 0.0), (0.18, 0.2), (0.42, 1.0), (0.72, 0.15), (1.0, 0.0)])
    swim_chop = keyframe_curve(t, [(0.0, 0.0), (0.40, 0.0), (0.66, 1.0), (1.0, 0.2)])
    thin = keyframe_curve(t, [(0.0, 0.0), (0.25, 0.7), (0.55, 1.0), (0.85, 0.25), (1.0, 0.0)])
    burst = keyframe_curve(t, [(0.0, 0.0), (0.45, 0.2), (0.80, 1.0), (1.0, 0.7)])

    e = {
        "Hips": (-22.0 - 8.0 * burst, -32.0 * thin, 12.0 * thin),
        "Spine": (-10.0, -14.0 * thin, 6.0 * thin),
        "Chest": (-6.0, -22.0 * thin + 12.0 * club, 8.0 * thin),
        "Neck": (18.0, 26.0 * thin, -6.0 * thin),
        "Head": (22.0, 32.0 * thin, -8.0 * thin),
        # LEFT ARM: High OVERHEAD SWIM STROKE arc clearing OL's helmet/shoulder then violent downward chop!
        "Shoulder.L": (22.0 * swim_up + 6.0, 0.0, -16.0 * swim_up),
        "UpperArm.L": (76.0 + 114.0 * swim_up - 46.0 * swim_chop, 10.0 - 22.0 * swim_chop, 22.0 + 18.0 * swim_up - 34.0 * swim_chop),
        "LowerArm.L": (64.0 - 54.0 * swim_up + 38.0 * swim_chop, 0.0, -14.0),
        "Hand.L": (-10.0 - 28.0 * swim_chop, 0.0, -10.0),
        # RIGHT ARM: Violent downward club/swat knocking OL's arm out of the way
        "Shoulder.R": (6.0 + 10.0 * club, 0.0, 14.0 * club),
        "UpperArm.R": (96.0 - 54.0 * club, -20.0 + 36.0 * club, -24.0 + 36.0 * club),
        "LowerArm.R": (64.0 + 32.0 * club, 0.0, 20.0),
        "Hand.R": (10.0 * club, 0.0, 10.0),
        # Explosive lateral-forward step left past the blocker
        "UpperLeg.L": (44.0 + 32.0 * burst - 12.0 * club, 18.0, 24.0 * thin + 10.0),
        "LowerLeg.L": (-60.0 - 28.0 * swim_up + 18.0 * burst, 0.0, -8.0),
        "Foot.L": (18.0 - 16.0 * burst, 0.0, -6.0),
        "UpperLeg.R": (50.0 - 34.0 * burst + 14.0 * club, -10.0, -12.0),
        "LowerLeg.R": (-66.0 + 24.0 * burst, 0.0, 6.0),
        "Foot.R": (20.0 - 28.0 * burst, 0.0, 4.0),
    }
    return (-0.12 * thin, -0.24, -0.09 * burst), e, (0.055, 0.0)


def pose_dl_swim_right(t: float) -> PoseResult:
    ho, e, g = pose_dl_swim_left(t)
    mho, me = mirror_pose(ho, e)
    return mho, me, g


def pose_dl_rip_left(t: float) -> PoseResult:
    """
    DL Speed-Rush Dip & Uppercut Rip around Left Edge (one-shot, 0.52s):
    1. Dramatic inside shoulder DIP (leaning 34 deg sideways right toward the OL, hips ultra-low!)
       so OT's punch whiffs over the shoulder pad!
    2. Inside RIGHT arm explodes in a violent UPPERCUT RIP sweeping straight UP under OT's armpit!
    3. Hips flatten hard around the corner into low sprint drive!
    """
    dip = keyframe_curve(t, [(0.0, 0.0), (0.28, 1.0), (0.62, 0.90), (1.0, 0.15)])
    rip = keyframe_curve(t, [(0.0, 0.0), (0.20, 0.15), (0.50, 1.0), (0.82, 0.65), (1.0, 0.15)])
    drive = keyframe_curve(t, [(0.0, 0.0), (0.45, 0.3), (0.85, 1.0), (1.0, 0.7)])

    e = {
        "Hips": (-28.0 - 6.0 * dip, -18.0 * dip, -22.0 * dip),
        "Spine": (-12.0, -8.0 * dip, -10.0 * dip),
        "Chest": (-6.0, -10.0 * dip + 14.0 * rip, -8.0 * dip),
        "Neck": (22.0, 14.0 * dip, 14.0 * dip),
        "Head": (26.0, 18.0 * dip, 14.0 * dip),
        # INSIDE (RIGHT) ARM: Violent UPPERCUT RIP sweeping forward-and-UP under OT's armpit!
        "Shoulder.R": (14.0 * rip + 4.0, 0.0, 20.0 * rip),
        "UpperArm.R": (54.0 + 102.0 * rip, -8.0 + 6.0 * rip, -14.0 + 10.0 * rip),
        "LowerArm.R": (88.0 - 16.0 * rip, 0.0, 14.0),
        "Hand.R": (-20.0, 0.0, 10.0),
        # OUTSIDE (LEFT) ARM: Low balance/swat arm stabilizing tight edge lean
        "Shoulder.L": (4.0, 0.0, 8.0 * dip),
        "UpperArm.L": (54.0 - 44.0 * rip + 24.0 * drive, 12.0, 26.0 * dip + 12.0),
        "LowerArm.L": (86.0, 0.0, -12.0),
        "Hand.L": (10.0, 0.0, -6.0),
        # Low powerful cornering leg drive
        "UpperLeg.L": (56.0 + 24.0 * drive, 12.0, 20.0),
        "LowerLeg.L": (-76.0 - 18.0 * dip + 22.0 * drive, 0.0, -8.0),
        "Foot.L": (24.0 - 18.0 * drive, 0.0, -6.0),
        "UpperLeg.R": (46.0 - 28.0 * drive + 14.0 * dip, -10.0, -18.0),
        "LowerLeg.R": (-72.0 + 18.0 * drive, 0.0, 8.0),
        "Foot.R": (22.0 - 26.0 * drive, 0.0, 6.0),
    }
    return (-0.08 * dip, -0.32, -0.10 * drive), e, (0.055, 0.0)


def pose_dl_rip_right(t: float) -> PoseResult:
    ho, e, g = pose_dl_rip_left(t)
    mho, me = mirror_pose(ho, e)
    return mho, me, g


def pose_dl_spin_move(t: float) -> PoseResult:
    """
    DL Explosive Counter Spin Move (one-shot, 0.54s):
    Hard plant -> elbows snapped tight to ribs -> explosive 360-degree tight spin off the OL's
    shoulder -> low sprint drive step out the exit!
    """
    # Ease spin smoothly from 0 -> 360 deg between t=0.14 and t=0.84
    spin_u = smootherstep(clamp((t - 0.12) / 0.72, 0.0, 1.0))
    spin_deg = -360.0 * spin_u  # spin inside-left cleanly (wraps smoothly at 0/360)
    tuck = keyframe_curve(t, [(0.0, 0.0), (0.20, 1.0), (0.76, 1.0), (1.0, 0.15)])
    exit_drive = keyframe_curve(t, [(0.0, 0.0), (0.72, 0.0), (0.94, 1.0), (1.0, 0.8)])

    e = {
        "Hips": (-24.0 - 6.0 * exit_drive, spin_deg, 8.0 * tuck),
        "Spine": (-12.0, -14.0 * tuck, 4.0 * tuck),
        "Chest": (-8.0, -18.0 * tuck, 4.0 * tuck),
        "Neck": (18.0, 16.0 * tuck, 0.0),
        "Head": (20.0, 22.0 * tuck, 0.0),
        # Arms snapped tight to chest during spin to reduce rotational inertia & shed hands!
        "Shoulder.L": (6.0, 10.0 * tuck, 4.0),
        "UpperArm.L": (34.0 + 18.0 * tuck, 26.0 * tuck, 12.0 - 8.0 * tuck),
        "LowerArm.L": (96.0 + 22.0 * tuck, 0.0, -28.0 * tuck),
        "Hand.L": (8.0, 0.0, -10.0),
        "Shoulder.R": (6.0, -10.0 * tuck, -4.0),
        "UpperArm.R": (38.0 + 20.0 * tuck, -26.0 * tuck, -12.0 + 8.0 * tuck),
        "LowerArm.R": (96.0 + 22.0 * tuck, 0.0, 28.0 * tuck),
        "Hand.R": (8.0, 0.0, 10.0),
        # Plant foot pivots, trail leg whips around and drives out
        "UpperLeg.L": (46.0 + 26.0 * exit_drive, 12.0, 14.0),
        "LowerLeg.L": (-64.0 - 16.0 * tuck + 14.0 * exit_drive, 0.0, -6.0),
        "Foot.L": (22.0 - 14.0 * exit_drive, 0.0, -4.0),
        "UpperLeg.R": (48.0 + 18.0 * tuck - 28.0 * exit_drive, -10.0, -14.0),
        "LowerLeg.R": (-66.0 - 20.0 * tuck + 22.0 * exit_drive, 0.0, 6.0),
        "Foot.R": (20.0 - 22.0 * exit_drive, 0.0, 4.0),
    }
    return (0.0, -0.22 - 0.04 * tuck, -0.08 * exit_drive), e, (0.055, 0.0)


def pose_trench_stagger(t: float) -> PoseResult:
    """
    Knocked Off-Balance / Shed Reaction (one-shot, 0.48s):
    Violent chest jolt upright & backward, arms fly out for balance, stumbling backstep before
    regaining athletic leverage!
    """
    jolt = keyframe_curve(t, [(0.0, 0.0), (0.20, 1.0), (0.55, 0.65), (1.0, 0.0)])
    step = keyframe_curve(t, [(0.0, 0.0), (0.32, 1.0), (0.72, 0.45), (1.0, 0.0)])
    e = {
        "Hips": (-10.0 + 18.0 * jolt, -18.0 * jolt, 10.0 * jolt),
        "Spine": (-4.0 + 14.0 * jolt, -10.0 * jolt, 6.0 * jolt),
        "Chest": (0.0 + 14.0 * jolt, -12.0 * jolt, 6.0 * jolt),
        "Neck": (-8.0 * jolt, 10.0 * jolt, -6.0 * jolt),
        "Head": (-10.0 * jolt, 14.0 * jolt, -6.0 * jolt),
        # Arms flung wide/high trying to regain balance
        "Shoulder.L": (4.0, -10.0 * jolt, 14.0 * jolt + 4.0),
        "UpperArm.L": (42.0 + 36.0 * jolt, -12.0 * jolt, 38.0 * jolt + 14.0),
        "LowerArm.L": (64.0 - 28.0 * jolt, 0.0, -10.0),
        "Hand.L": (-20.0 * jolt, 0.0, -8.0),
        "Shoulder.R": (4.0, 10.0 * jolt, -14.0 * jolt - 4.0),
        "UpperArm.R": (36.0 + 28.0 * jolt, 14.0 * jolt, -42.0 * jolt - 14.0),
        "LowerArm.R": (68.0 - 30.0 * jolt, 0.0, 10.0),
        "Hand.R": (-20.0 * jolt, 0.0, 8.0),
        # Stumbling backstep with right foot catching weight
        "UpperLeg.L": (36.0 + 24.0 * step, 10.0, 16.0),
        "LowerLeg.L": (-46.0 - 26.0 * step, 0.0, -6.0),
        "Foot.L": (16.0 - 12.0 * step, 0.0, -4.0),
        "UpperLeg.R": (32.0 - 24.0 * step, -12.0, -18.0),
        "LowerLeg.R": (-44.0 - 20.0 * jolt, 0.0, 6.0),
        "Foot.R": (16.0, 0.0, 4.0),
    }
    return (0.05 * jolt, -0.14, 0.14 * jolt), e, (0.055, 0.0)


def pose_block_engage(t: float) -> PoseResult:
    """Upgraded fallback BlockEngage: asymmetric active trench hand-battle (NOT symmetrical hand-holding!)."""
    return pose_ol_pass_mirror(t)


# ---- ATHLETIC LOCOMOTION (Run, Sprint, BallCarry, DbBackpedal) ----

def pose_run(t: float) -> PoseResult:
    """Athletic football stride / route running (loop, 0.80s): dynamic knee drive, hip torsion, crisp arm pump."""
    ph_l = TAU * t
    ph_r = ph_l + PI
    s_l, c_l = math.sin(ph_l), math.cos(ph_l)
    s_r, c_r = math.sin(ph_r), math.cos(ph_r)
    bounce = abs(math.sin(ph_l))  # 2x frequency vertical lift

    # Leg cycle: thigh swings +50 fwd to -28 back; knee folds deeply (-82) during swing recovery!
    ul_l = 12.0 + 38.0 * s_l
    ll_l = -20.0 - 58.0 * max(0.0, c_l) - 18.0 * max(0.0, -s_l)
    ft_l = 12.0 * max(0.0, s_l) - 24.0 * max(0.0, -s_l)

    ul_r = 12.0 + 38.0 * s_r
    ll_r = -20.0 - 58.0 * max(0.0, c_r) - 18.0 * max(0.0, -s_r)
    ft_r = 12.0 * max(0.0, s_r) - 24.0 * max(0.0, -s_r)

    e = {
        "Hips": (-12.0 - 2.0 * bounce, -8.5 * s_l, 3.5 * s_l),
        "Spine": (-7.0, 6.5 * s_l, -2.5 * s_l),
        "Chest": (-5.0, 9.5 * s_l, -2.0 * s_l),
        "Neck": (10.0, -6.5 * s_l, 0.0),
        "Head": (12.0, -8.0 * s_l, 0.0),
        # Arms swing strictly opposite to legs, elbows ~90 deg cheek-to-hip!
        "Shoulder.L": (0.0, -7.0 * s_l, 4.0),
        "UpperArm.L": (6.0 - 44.0 * s_l, 6.0, 12.0),
        "LowerArm.L": (86.0 - 20.0 * s_l, 0.0, -10.0),
        "Hand.L": (6.0, 0.0, -6.0),
        "Shoulder.R": (0.0, -7.0 * s_r, -4.0),
        "UpperArm.R": (6.0 - 44.0 * s_r, -6.0, -12.0),
        "LowerArm.R": (86.0 - 20.0 * s_r, 0.0, 10.0),
        "Hand.R": (6.0, 0.0, 6.0),
        "UpperLeg.L": (ul_l, 3.0, 5.0),
        "LowerLeg.L": (ll_l, 0.0, -2.5),
        "Foot.L": (ft_l, 0.0, 0.0),
        "UpperLeg.R": (ul_r, -3.0, -5.0),
        "LowerLeg.R": (ll_r, 0.0, 2.5),
        "Foot.R": (ft_r, 0.0, 0.0),
    }
    air_lift = 0.035 * max(0.0, bounce - 0.55) / 0.45
    return (0.025 * s_l, -0.06, 0.0), e, (0.055, air_lift)


def pose_sprint(t: float) -> PoseResult:
    """Explosive NFL 4.3-second 40-yard dash sprint (loop, 0.58s): deep forward drive lean, high knee, heel kick!"""
    ph_l = TAU * t
    ph_r = ph_l + PI
    s_l, c_l = math.sin(ph_l), math.cos(ph_l)
    s_r, c_r = math.sin(ph_r), math.cos(ph_r)
    bounce = abs(math.sin(ph_l))

    ul_l = 16.0 + 54.0 * s_l
    ll_l = -18.0 - 82.0 * max(0.0, c_l) - 22.0 * max(0.0, -s_l)
    ft_l = 16.0 * max(0.0, s_l) - 34.0 * max(0.0, -s_l)

    ul_r = 16.0 + 54.0 * s_r
    ll_r = -18.0 - 82.0 * max(0.0, c_r) - 22.0 * max(0.0, -s_r)
    ft_r = 16.0 * max(0.0, s_r) - 34.0 * max(0.0, -s_r)

    e = {
        "Hips": (-18.0 - 3.0 * bounce, -13.0 * s_l, 5.0 * s_l),
        "Spine": (-11.0, 10.0 * s_l, -3.5 * s_l),
        "Chest": (-8.0, 14.0 * s_l, -3.0 * s_l),
        "Neck": (16.0, -9.0 * s_l, 0.0),
        "Head": (18.0, -11.0 * s_l, 0.0),
        # Violent cheek-to-hip sprinter arm pump!
        "Shoulder.L": (2.0, -12.0 * s_l, 5.0),
        "UpperArm.L": (10.0 - 62.0 * s_l, 8.0, 13.0),
        "LowerArm.L": (92.0 - 24.0 * s_l, 0.0, -12.0),
        "Hand.L": (4.0, 0.0, -6.0),
        "Shoulder.R": (2.0, -12.0 * s_r, -5.0),
        "UpperArm.R": (10.0 - 62.0 * s_r, -8.0, -13.0),
        "LowerArm.R": (92.0 - 24.0 * s_r, 0.0, 12.0),
        "Hand.R": (4.0, 0.0, 6.0),
        "UpperLeg.L": (ul_l, 3.0, 5.5),
        "LowerLeg.L": (ll_l, 0.0, -2.5),
        "Foot.L": (ft_l, 0.0, 0.0),
        "UpperLeg.R": (ul_r, -3.0, -5.5),
        "LowerLeg.R": (ll_r, 0.0, 2.5),
        "Foot.R": (ft_r, 0.0, 0.0),
    }
    air_lift = 0.065 * max(0.0, bounce - 0.45) / 0.55
    return (0.032 * s_l, -0.09, 0.0), e, (0.055, air_lift)


def pose_ball_carry(t: float) -> PoseResult:
    """
    NFL Running Back / Ball-Carrier Sprint (loop, 0.60s):
    - Right arm LOCKED HIGH-AND-TIGHT in 5-point ball security (elbow tucked to ribcage, forearm
      angled forward-up across right pec so football cradles cleanly along right forearm!).
    - Left off-arm aggressively pumping/warding for balance & stiff-arm readiness.
    - Lower aggressive pad level (-24 deg) with explosive high-knee RB stride!
    """
    ph_l = TAU * t
    ph_r = ph_l + PI
    s_l, c_l = math.sin(ph_l), math.cos(ph_l)
    s_r, c_r = math.sin(ph_r), math.cos(ph_r)
    bounce = abs(math.sin(ph_l))

    ul_l = 18.0 + 48.0 * s_l
    ll_l = -22.0 - 76.0 * max(0.0, c_l) - 20.0 * max(0.0, -s_l)
    ft_l = 16.0 * max(0.0, s_l) - 30.0 * max(0.0, -s_l)

    ul_r = 18.0 + 48.0 * s_r
    ll_r = -22.0 - 76.0 * max(0.0, c_r) - 20.0 * max(0.0, -s_r)
    ft_r = 16.0 * max(0.0, s_r) - 30.0 * max(0.0, -s_r)

    e = {
        "Hips": (-20.0 - 2.5 * bounce, -10.0 * s_l, 4.5 * s_l),
        "Spine": (-12.0, 8.0 * s_l, -3.0 * s_l),
        "Chest": (-8.0, 10.0 * s_l, -2.5 * s_l),
        "Neck": (18.0, -7.0 * s_l, 0.0),
        "Head": (20.0, -9.0 * s_l, 0.0),
        # LEFT (off-hand) arm: aggressive runner pump!
        "Shoulder.L": (2.0, -10.0 * s_l, 6.0),
        "UpperArm.L": (14.0 - 54.0 * s_l, 10.0, 16.0),
        "LowerArm.L": (90.0 - 22.0 * s_l, 0.0, -12.0),
        "Hand.L": (6.0, 0.0, -6.0),
        # RIGHT (ball-carrying) arm: High-and-tight forearm cradle locked against right chest!
        "Shoulder.R": (4.0, -4.0, -4.0),
        "UpperArm.R": (26.0 + 6.0 * s_l, -14.0, -8.0),
        "LowerArm.R": (110.0 - 6.0 * s_l, 0.0, 26.0),
        "Hand.R": (14.0, 0.0, 14.0),
        "UpperLeg.L": (ul_l, 4.0, 7.0),
        "LowerLeg.L": (ll_l, 0.0, -3.0),
        "Foot.L": (ft_l, 0.0, 0.0),
        "UpperLeg.R": (ul_r, -4.0, -7.0),
        "LowerLeg.R": (ll_r, 0.0, 3.0),
        "Foot.R": (ft_r, 0.0, 0.0),
    }
    air_lift = 0.05 * max(0.0, bounce - 0.50) / 0.50
    return (0.03 * s_l, -0.12, 0.0), e, (0.055, air_lift)


def pose_db_backpedal(t: float) -> PoseResult:
    """
    Authentic DB Smooth Backpedal (loop, 0.68s):
    Low hips (butt down, nose over toes), quick choppy backward strides with active ankle snap,
    tight pumping arms in front of chest, head smoothly reading QB/WR!
    """
    ph_l = TAU * t
    ph_r = ph_l + PI
    s_l, c_l = math.sin(ph_l), math.cos(ph_l)
    s_r, c_r = math.sin(ph_r), math.cos(ph_r)

    # Backpedal: foot reaches BACK (-thigh) while knee bends deeply on recovery
    ul_l = 34.0 - 28.0 * s_l
    ll_l = -48.0 - 34.0 * max(0.0, -c_l) + 12.0 * max(0.0, s_l)
    ft_l = 18.0 - 16.0 * max(0.0, s_l)

    ul_r = 34.0 - 28.0 * s_r
    ll_r = -48.0 - 34.0 * max(0.0, -c_r) + 12.0 * max(0.0, s_r)
    ft_r = 18.0 - 16.0 * max(0.0, s_r)

    e = {
        "Hips": (-24.0 - 2.0 * math.sin(ph_l * 2.0), 7.5 * s_l, 3.0 * s_l),
        "Spine": (-12.0, -5.5 * s_l, -2.0 * s_l),
        "Chest": (-8.0, -7.0 * s_l, -1.5 * s_l),
        "Neck": (18.0, 5.0 * s_l, 0.0),
        "Head": (24.0, 7.0 * s_l, 0.0),
        # Quick tight DB arm pump at ribs/chest
        "Shoulder.L": (2.0, 6.0 * s_l, 5.0),
        "UpperArm.L": (26.0 + 26.0 * s_l, 10.0, 14.0),
        "LowerArm.L": (92.0 + 16.0 * s_l, 0.0, -12.0),
        "Hand.L": (-8.0, 0.0, -6.0),
        "Shoulder.R": (2.0, 6.0 * s_r, -5.0),
        "UpperArm.R": (26.0 + 26.0 * s_r, -10.0, -14.0),
        "LowerArm.R": (92.0 + 16.0 * s_r, 0.0, 12.0),
        "Hand.R": (-8.0, 0.0, 6.0),
        "UpperLeg.L": (ul_l, 6.0, 9.0),
        "LowerLeg.L": (ll_l, 0.0, -4.0),
        "Foot.L": (ft_l, 0.0, -3.0),
        "UpperLeg.R": (ul_r, -6.0, -9.0),
        "LowerLeg.R": (ll_r, 0.0, 4.0),
        "Foot.R": (ft_r, 0.0, 3.0),
    }
    return (0.025 * s_l, -0.18, 0.0), e, (0.055, 0.0)


# ---- QB POCKET FOOTWORK & PASSING (Zero Frozen Upper Bodies!) ----

def _qb_two_hand_upper(pat: float, scan: float, lean_x: float = 0.0, yaw_bias: float = 0.0) -> Dict[str, Tuple[float, float, float]]:
    """
    Tom Brady high-and-tight two-handed chest/numbers ball carriage!
    Keeps Hand.L and Hand.R cupped ~0.20m apart at chest height (y ~ 1.20m, z ~ -0.32m)
    while adding realistic athletic shoulder rhythm, subtle ball pat, and progression head scan!
    """
    return {
        "Spine": (-8.0 + 1.5 * pat, -4.0 + yaw_bias * 0.4, -2.0 * lean_x),
        "Chest": (-5.0 + 1.5 * pat, -6.0 + yaw_bias * 0.6, -2.0 * lean_x),
        "Neck": (7.0, 4.0 + 5.0 * scan - yaw_bias * 0.5, 0.0),
        "Head": (9.0 - 1.5 * pat, 6.0 + 12.0 * scan - yaw_bias * 0.5, 1.5 * scan),
        # Left hand cups left side of football at chest/numbers height (x ~ +0.02, y ~ 1.22, z ~ -0.36)
        "Shoulder.L": (2.0, 0.0, -10.0),
        "UpperArm.L": (46.0 + 3.0 * pat, 20.0, -14.0),
        "LowerArm.L": (106.0 - 4.0 * pat, 0.0, -28.0),
        "Hand.L": (-8.0, 0.0, -14.0),
        # Right hand grips laces cleanly ~0.20m right of Hand.L at chest height!
        "Shoulder.R": (2.0, 0.0, 14.0),
        "UpperArm.R": (56.0 + 3.0 * pat, -36.0, 12.0),
        "LowerArm.R": (96.0 - 3.5 * pat, 0.0, 52.0),
        "Hand.R": (-6.0, 0.0, 14.0),
    }


def pose_qb_shotgun_stance(t: float) -> PoseResult:
    """Shotgun QB ready for snap: hands out open in front of torso, knees coiled, scanning defense."""
    s = math.sin(TAU * t)
    c = math.cos(TAU * t)
    e = {
        "Hips": (-12.0 + 1.2 * s, -4.0, 1.5 * c),
        "Spine": (-8.0 + 1.5 * s, 2.0, -1.0 * c),
        "Chest": (-6.0 + 1.8 * s, 2.0, -1.0 * c),
        "Neck": (10.0, 4.0 * s, 0.0),
        "Head": (12.0, 14.0 * s, 1.5 * c),
        # Open palms clapping/ready for shotgun snap at waist/navel height
        "Shoulder.L": (4.0, 10.0, 4.0 + 1.5 * s),
        "UpperArm.L": (48.0 + 3.0 * s, 18.0, -6.0),
        "LowerArm.L": (72.0 - 5.0 * s, 0.0, -24.0),
        "Hand.L": (-16.0, 0.0, -12.0),
        "Shoulder.R": (4.0, -10.0, -4.0 - 1.5 * s),
        "UpperArm.R": (46.0 + 3.0 * s, -18.0, 6.0),
        "LowerArm.R": (72.0 - 5.0 * s, 0.0, 24.0),
        "Hand.R": (-16.0, 0.0, 12.0),
        "UpperLeg.L": (32.0 + 2.0 * c, 8.0, 12.0),
        "LowerLeg.L": (-40.0 - 2.5 * c, 0.0, -5.0),
        "Foot.L": (16.0, 0.0, -4.0),
        "UpperLeg.R": (24.0 - 2.0 * c, -10.0, -12.0),
        "LowerLeg.R": (-34.0 + 2.5 * c, 0.0, 5.0),
        "Foot.R": (14.0, 0.0, 4.0),
    }
    return (0.015 * c, -0.10, 0.0), e, (0.055, 0.0)


def pose_qb_pocket_idle(t: float) -> PoseResult:
    """Tom Brady pocket bounce & progression read — active cleats, subtle ball pat, eyes scanning!"""
    s = math.sin(TAU * t)
    c = math.cos(TAU * t)
    hop = math.sin(TAU * t * 2.0)
    e = {
        "Hips": (-12.0 + 1.5 * hop, -14.0 + 3.0 * s, 2.0 * c),
        "UpperLeg.L": (30.0 + 6.0 * max(0.0, s), 10.0, 12.0),
        "LowerLeg.L": (-38.0 - 8.0 * max(0.0, s), 0.0, -5.0),
        "Foot.L": (15.0 - 6.0 * max(0.0, s), 0.0, -4.0),
        "UpperLeg.R": (24.0 + 6.0 * max(0.0, -s), -12.0, -13.0),
        "LowerLeg.R": (-34.0 - 8.0 * max(0.0, -s), 0.0, 5.0),
        "Foot.R": (14.0 - 6.0 * max(0.0, -s), 0.0, 4.0),
    }
    e.update(_qb_two_hand_upper(pat=hop, scan=s, lean_x=c * 0.5, yaw_bias=-8.0))
    return (0.02 * c, -0.10 + 0.01 * hop, 0.0), e, (0.055, 0.0)


def pose_qb_dropback(t: float) -> PoseResult:
    """Athletic 3/5-step QB crossover dropback with high-and-tight two-hand carriage & eyes downfield!"""
    ph = TAU * t
    s, c = math.sin(ph), math.cos(ph)
    e = {
        "Hips": (-14.0, -24.0 + 12.0 * s, 3.0 * c),
        "UpperLeg.L": (26.0 - 26.0 * s, 8.0, 10.0),
        "LowerLeg.L": (-38.0 - 30.0 * max(0.0, -c), 0.0, -4.0),
        "Foot.L": (14.0 - 16.0 * max(0.0, s), 0.0, -3.0),
        "UpperLeg.R": (24.0 + 28.0 * s, -10.0, -10.0),
        "LowerLeg.R": (-38.0 - 30.0 * max(0.0, c), 0.0, 4.0),
        "Foot.R": (14.0 - 16.0 * max(0.0, -s), 0.0, 3.0),
    }
    e.update(_qb_two_hand_upper(pat=math.sin(ph * 2.0), scan=c * 0.5, lean_x=0.4 * s, yaw_bias=-16.0))
    return (0.03 * s, -0.11, 0.0), e, (0.055, 0.0)


def pose_qb_pocket_step_up(t: float) -> PoseResult:
    """Climbing up into a clean pocket — bouncy athletic forward steps, ball high-and-tight, eyes downfield!"""
    ph = TAU * t
    s, c = math.sin(ph), math.cos(ph)
    e = {
        "Hips": (-15.0, -14.0 + 8.0 * s, 3.0 * s),
        "UpperLeg.L": (24.0 + 28.0 * s, 8.0, 10.0),
        "LowerLeg.L": (-34.0 - 32.0 * max(0.0, c), 0.0, -4.0),
        "Foot.L": (14.0 - 18.0 * max(0.0, -s), 0.0, -3.0),
        "UpperLeg.R": (24.0 - 28.0 * s, -8.0, -10.0),
        "LowerLeg.R": (-34.0 - 32.0 * max(0.0, -c), 0.0, 4.0),
        "Foot.R": (14.0 - 18.0 * max(0.0, s), 0.0, 3.0),
    }
    e.update(_qb_two_hand_upper(pat=math.sin(ph * 2.0), scan=s * 0.4, lean_x=0.3 * c, yaw_bias=-8.0))
    return (0.025 * s, -0.11, 0.0), e, (0.055, 0.0)


def pose_qb_pocket_slide_l(t: float) -> PoseResult:
    """Agile lateral QB pocket slide left — dynamic knee/ankle flex, high-and-tight ball, eyes downfield!"""
    step_l = periodic_pulse(t, 0.25, 0.25)
    step_r = periodic_pulse(t, 0.75, 0.25)
    s = math.sin(TAU * t)
    e = {
        "Hips": (-15.0, -10.0 + 5.0 * s, 4.0 * step_l - 2.0 * step_r),
        "UpperLeg.L": (34.0 + 12.0 * step_l - 8.0 * step_r, 12.0, 14.0 + 14.0 * step_l),
        "LowerLeg.L": (-44.0 - 18.0 * step_l + 8.0 * step_r, 0.0, -6.0),
        "Foot.L": (16.0 - 14.0 * step_l, 0.0, -5.0),
        "UpperLeg.R": (32.0 + 12.0 * step_r - 8.0 * step_l, -10.0, -12.0 - 12.0 * step_r),
        "LowerLeg.R": (-42.0 - 18.0 * step_r + 8.0 * step_l, 0.0, 6.0),
        "Foot.R": (16.0 - 14.0 * step_r, 0.0, 5.0),
    }
    e.update(_qb_two_hand_upper(pat=s, scan=-0.4, lean_x=-0.6, yaw_bias=-6.0))
    return (-0.05 * step_l + 0.03 * step_r, -0.13, 0.0), e, (0.055, 0.0)


def pose_qb_pocket_slide_r(t: float) -> PoseResult:
    """Agile lateral QB pocket slide right (keeps right-handed QB two-hand grip intact!)."""
    step_r = periodic_pulse(t, 0.25, 0.25)
    step_l = periodic_pulse(t, 0.75, 0.25)
    s = math.sin(TAU * t)
    e = {
        "Hips": (-15.0, -14.0 - 5.0 * s, -4.0 * step_r + 2.0 * step_l),
        "UpperLeg.L": (32.0 + 12.0 * step_l - 8.0 * step_r, 10.0, 12.0 + 12.0 * step_l),
        "LowerLeg.L": (-42.0 - 18.0 * step_l + 8.0 * step_r, 0.0, -6.0),
        "Foot.L": (16.0 - 14.0 * step_l, 0.0, -5.0),
        "UpperLeg.R": (34.0 + 12.0 * step_r - 8.0 * step_l, -12.0, -14.0 - 14.0 * step_r),
        "LowerLeg.R": (-44.0 - 18.0 * step_r + 8.0 * step_l, 0.0, 6.0),
        "Foot.R": (16.0 - 14.0 * step_r, 0.0, 5.0),
    }
    e.update(_qb_two_hand_upper(pat=s, scan=0.4, lean_x=0.6, yaw_bias=-10.0))
    return (0.05 * step_r - 0.03 * step_l, -0.13, 0.0), e, (0.055, 0.0)


def pose_throw_windup(t: float) -> PoseResult:
    """
    Authentic NFL QB Passing Windup (one-shot, 0.55s):
    Weight loads onto back right foot, front left shoulder points downfield at target,
    hips & torso coil back (-38 deg), right arm cocks ball HIGH beside helmet ear!
    """
    u = smootherstep(clamp(t / 0.72, 0.0, 1.0))
    breathe = math.sin(TAU * t) * 0.15
    e = {
        "Hips": (-10.0, -12.0 - 26.0 * u, 4.0 * u),
        "Spine": (-4.0, -14.0 * u, 3.0 * u),
        "Chest": (-2.0 + 6.0 * u, -20.0 * u, 4.0 * u),
        "Neck": (6.0, 22.0 * u, -4.0 * u),
        "Head": (8.0, 28.0 * u, -4.0 * u),
        # Front (left) arm points/balances toward target
        "Shoulder.L": (4.0, 12.0 * u, 6.0),
        "UpperArm.L": (46.0 + 26.0 * u, 22.0 * u, 14.0 + 12.0 * u),
        "LowerArm.L": (88.0 - 26.0 * u, 0.0, -24.0),
        "Hand.L": (-10.0, 0.0, -10.0),
        # Throwing (right) arm cocks HIGH beside helmet ear!
        "Shoulder.R": (6.0 + 10.0 * u, -16.0 * u, -8.0 - 10.0 * u),
        "UpperArm.R": (50.0 + 64.0 * u + 3.0 * breathe, -26.0 * u, -24.0 - 28.0 * u),
        "LowerArm.R": (94.0 + 18.0 * u, 0.0, 20.0),
        "Hand.R": (-24.0 * u, 0.0, 10.0),
        # Lead leg strides toward target, back leg loads power
        "UpperLeg.L": (28.0 + 14.0 * u, 14.0, 12.0),
        "LowerLeg.L": (-34.0 - 10.0 * u, 0.0, -5.0),
        "Foot.L": (14.0, 0.0, -4.0),
        "UpperLeg.R": (26.0 - 10.0 * u, -14.0, -14.0),
        "LowerLeg.R": (-38.0 - 16.0 * u, 0.0, 5.0),
        "Foot.R": (16.0, 0.0, 4.0),
    }
    return (0.04 * u, -0.12, 0.06 * u), e, (0.055, 0.0)


def pose_throw_release(t: float) -> PoseResult:
    """
    Explosive NFL Kinetic-Chain Throw & Follow-Through (one-shot, 0.56s):
    1. Hips whip open FIRST (0..0.30).
    2. Chest whips through SECOND, left elbow pulls down to ribs (0.12..0.42).
    3. Right arm snaps OVER THE TOP with high release at t=0.35, then finishes across left hip!
    """
    hip_whip = keyframe_curve(t, [(0.0, 0.0), (0.28, 1.0), (1.0, 0.85)])
    chest_whip = keyframe_curve(t, [(0.0, 0.0), (0.10, 0.1), (0.42, 1.0), (1.0, 0.85)])
    arm_snap = keyframe_curve(t, [(0.0, 0.0), (0.15, 0.05), (0.38, 0.65), (0.62, 1.0), (1.0, 0.85)])
    high_arc = keyframe_curve(t, [(0.0, 0.0), (0.34, 1.0), (0.62, 0.0), (1.0, 0.0)])

    e = {
        "Hips": (-12.0 - 10.0 * chest_whip, -36.0 + 68.0 * hip_whip, 4.0 - 10.0 * chest_whip),
        "Spine": (-6.0 - 8.0 * chest_whip, -14.0 + 34.0 * chest_whip, 3.0 - 8.0 * chest_whip),
        "Chest": (-2.0 - 10.0 * chest_whip, -20.0 + 48.0 * chest_whip, 4.0 - 10.0 * chest_whip),
        "Neck": (8.0 + 10.0 * chest_whip, 24.0 - 44.0 * hip_whip, 0.0),
        "Head": (10.0 + 12.0 * chest_whip, 30.0 - 52.0 * hip_whip, 0.0),
        # Left arm pulls violently down into left ribcage for rotational torque!
        "Shoulder.L": (4.0, 12.0 - 24.0 * chest_whip, 6.0),
        "UpperArm.L": (70.0 - 88.0 * chest_whip, 20.0, 24.0 - 10.0 * chest_whip),
        "LowerArm.L": (64.0 + 44.0 * chest_whip, 0.0, -20.0),
        "Hand.L": (-8.0, 0.0, -8.0),
        # Right arm whips high over-the-top at release, then finishes cleanly down across left hip!
        "Shoulder.R": (14.0 + 10.0 * high_arc - 12.0 * arm_snap, -16.0 + 36.0 * arm_snap, -16.0 * high_arc),
        "UpperArm.R": (114.0 + 36.0 * high_arc - 94.0 * arm_snap, -26.0 + 58.0 * arm_snap, -48.0 + 66.0 * arm_snap),
        "LowerArm.R": (110.0 - 82.0 * high_arc - 46.0 * arm_snap, 0.0, 18.0 - 30.0 * arm_snap),
        "Hand.R": (-24.0 + 58.0 * arm_snap, 0.0, 10.0),
        # Weight drives forward onto planted front left foot; back foot drags on toe
        "UpperLeg.L": (42.0 + 12.0 * hip_whip, 10.0, 10.0),
        "LowerLeg.L": (-44.0 - 12.0 * hip_whip, 0.0, -4.0),
        "Foot.L": (16.0, 0.0, -3.0),
        "UpperLeg.R": (16.0 - 28.0 * hip_whip, -8.0, -10.0),
        "LowerLeg.R": (-52.0 + 16.0 * hip_whip, 0.0, 4.0),
        "Foot.R": (-24.0 * hip_whip, 0.0, 3.0),
    }
    return (-0.04 * chest_whip, -0.14, -0.12 * hip_whip), e, (0.055, 0.0)


# ---- RECEIVING, TACKLING, DIVING, KICKING, GETUP, CELEBRATE ----

def pose_catch_reach(t: float) -> PoseResult:
    """Dynamic WR/DB Catch Reach in stride — reaching high & forward with open hands, tracking ball!"""
    s = math.sin(TAU * t)
    c = math.cos(TAU * t)
    reach = 0.5 + 0.5 * math.sin(TAU * t - 0.5)
    e = {
        "Hips": (-16.0, -7.0 * s, 3.0 * s),
        "Spine": (-8.0 + 4.0 * reach, 6.0 * s, -2.0 * s),
        "Chest": (-4.0 + 6.0 * reach, 8.0 * s, -2.0 * s),
        "Neck": (16.0 + 8.0 * reach, -5.0 * s, 0.0),
        "Head": (20.0 + 10.0 * reach, -6.0 * s, 0.0),
        # Both arms dynamically extend high & forward forming a diamond catch target!
        "Shoulder.L": (10.0 + 10.0 * reach, 12.0 + 8.0 * reach, 8.0),
        "UpperArm.L": (92.0 + 26.0 * reach, 16.0, 12.0 - 6.0 * reach),
        "LowerArm.L": (42.0 - 22.0 * reach, 0.0, -18.0),
        "Hand.L": (-18.0 - 14.0 * reach, 0.0, -14.0),
        "Shoulder.R": (10.0 + 10.0 * reach, -12.0 - 8.0 * reach, -8.0),
        "UpperArm.R": (94.0 + 26.0 * reach, -16.0, -12.0 + 6.0 * reach),
        "LowerArm.R": (40.0 - 22.0 * reach, 0.0, 18.0),
        "Hand.R": (-18.0 - 14.0 * reach, 0.0, 14.0),
        # Full running stride underneath
        "UpperLeg.L": (16.0 + 40.0 * s, 4.0, 6.0),
        "LowerLeg.L": (-24.0 - 58.0 * max(0.0, c), 0.0, -3.0),
        "Foot.L": (12.0 - 22.0 * max(0.0, -s), 0.0, 0.0),
        "UpperLeg.R": (16.0 - 40.0 * s, -4.0, -6.0),
        "LowerLeg.R": (-24.0 - 58.0 * max(0.0, -c), 0.0, 3.0),
        "Foot.R": (12.0 - 22.0 * max(0.0, s), 0.0, 0.0),
    }
    return (0.02 * s, -0.08, 0.0), e, (0.055, 0.03 * abs(s))


def pose_tackle_wrap(t: float) -> PoseResult:
    """
    Violent NFL Wrap-and-Drive Tackle (loop, 0.56s):
    Explosive low pad level, HEAD UP & slightly across the bow, arms shooting wide then clamping
    TIGHTLY around the ball carrier's hips/thighs while legs violently churn & drive forward!
    """
    clamp_u = periodic_pulse(t, 0.32, 0.34)
    drive_l = math.sin(TAU * t * 2.0)
    drive_r = -drive_l
    lift_l = max(0.0, math.cos(TAU * t * 2.0))
    lift_r = max(0.0, -math.cos(TAU * t * 2.0))

    e = {
        "Hips": (-36.0 - 4.0 * clamp_u, 6.0 * drive_l, 3.0 * drive_l),
        "Spine": (-16.0, -4.0 * drive_l, -2.0 * drive_l),
        "Chest": (-10.0, -5.0 * drive_l, -2.0 * drive_l),
        "Neck": (26.0, 6.0, 0.0),
        "Head": (32.0, 10.0, 4.0),  # Head UP and across the bow (classic form tackle!)
        # Arms shoot wide open then VIOLENTLY clamp inward hugging legs/hips!
        "Shoulder.L": (12.0, 16.0 + 10.0 * clamp_u, 8.0),
        "UpperArm.L": (88.0 + 12.0 * clamp_u, 22.0 + 16.0 * clamp_u, 28.0 - 34.0 * clamp_u),
        "LowerArm.L": (46.0 + 52.0 * clamp_u, 0.0, -24.0 - 18.0 * clamp_u),
        "Hand.L": (14.0 * clamp_u, 0.0, -14.0),
        "Shoulder.R": (12.0, -16.0 - 10.0 * clamp_u, -8.0),
        "UpperArm.R": (88.0 + 12.0 * clamp_u, -22.0 - 16.0 * clamp_u, -28.0 + 34.0 * clamp_u),
        "LowerArm.R": (46.0 + 52.0 * clamp_u, 0.0, 24.0 + 18.0 * clamp_u),
        "Hand.R": (14.0 * clamp_u, 0.0, 14.0),
        # Rapid powerful chopping leg drive pushing through the carrier!
        "UpperLeg.L": (34.0 + 32.0 * drive_l, 8.0, 14.0),
        "LowerLeg.L": (-54.0 - 30.0 * lift_l, 0.0, -6.0),
        "Foot.L": (18.0 - 24.0 * max(0.0, -drive_l), 0.0, -4.0),
        "UpperLeg.R": (34.0 + 32.0 * drive_r, -8.0, -14.0),
        "LowerLeg.R": (-54.0 - 30.0 * lift_r, 0.0, 6.0),
        "Foot.R": (18.0 - 24.0 * max(0.0, -drive_r), 0.0, 4.0),
    }
    return (0.02 * drive_l, -0.28, -0.10 - 0.04 * clamp_u), e, (0.055, 0.0)


def pose_tackle_dive(t: float) -> PoseResult:
    """Explosive full-extension horizontal Tackle Dive (one-shot, 0.56s)."""
    u = smootherstep(clamp(t / 0.45, 0.0, 1.0))
    reach = keyframe_curve(t, [(0.0, 0.0), (0.35, 1.0), (1.0, 0.85)])
    e = {
        "Hips": (-24.0 - 52.0 * u, 4.0 * u, 0.0),
        "Spine": (-8.0 - 8.0 * u, 0.0, 0.0),
        "Chest": (-4.0 + 12.0 * u, 0.0, 0.0),
        "Neck": (20.0 + 18.0 * u, 0.0, 0.0),
        "Head": (24.0 + 22.0 * u, 0.0, 0.0),
        # Arms explode forward wide then grab for ankles/hips!
        "Shoulder.L": (14.0 * reach, 18.0 * reach, 8.0),
        "UpperArm.L": (62.0 + 84.0 * reach, 14.0, 22.0 - 12.0 * u),
        "LowerArm.L": (64.0 - 44.0 * reach, 0.0, -14.0),
        "Hand.L": (-16.0 * reach, 0.0, -8.0),
        "Shoulder.R": (14.0 * reach, -18.0 * reach, -8.0),
        "UpperArm.R": (62.0 + 84.0 * reach, -14.0, -22.0 + 12.0 * u),
        "LowerArm.R": (64.0 - 44.0 * reach, 0.0, 14.0),
        "Hand.R": (-16.0 * reach, 0.0, 8.0),
        # Legs kick straight back behind in full athletic dive extension
        "UpperLeg.L": (34.0 - 52.0 * u, 4.0, 8.0),
        "LowerLeg.L": (-56.0 + 34.0 * u, 0.0, -3.0),
        "Foot.L": (-36.0 * u, 0.0, 0.0),
        "UpperLeg.R": (22.0 - 46.0 * u, -4.0, -8.0),
        "LowerLeg.R": (-42.0 + 18.0 * u, 0.0, 3.0),
        "Foot.R": (-38.0 * u, 0.0, 0.0),
    }
    return (0.0, -0.18 - 0.14 * u, -0.06 - 0.12 * u), e, None


def pose_catch_dive(t: float) -> PoseResult:
    """
    Explosive Full-Extension Layout Catch Dive (one-shot, 0.56s) — WAS 100% FROZEN!
    Leaping horizontally, back slightly arched, BOTH arms stretching fully out & slightly up
    to snatch the football before tucking it into the chest!
    """
    u = smootherstep(clamp(t / 0.42, 0.0, 1.0))
    snatch = keyframe_curve(t, [(0.0, 0.0), (0.55, 0.0), (0.90, 1.0), (1.0, 1.0)])
    e = {
        "Hips": (-20.0 - 54.0 * u, 6.0 * u, -6.0 * u),
        "Spine": (-4.0 + 10.0 * u, -4.0 * u, 3.0 * u),
        "Chest": (0.0 + 16.0 * u, -4.0 * u, 3.0 * u),
        "Neck": (16.0 + 22.0 * u, 0.0, 0.0),
        "Head": (20.0 + 24.0 * u, 0.0, 0.0),
        # Arms rocket full-extension overhead/forward then snatch & tuck ball in!
        "Shoulder.L": (18.0 * u, 16.0 * u, 8.0),
        "UpperArm.L": (72.0 + 88.0 * u - 34.0 * snatch, 14.0, 14.0 - 18.0 * snatch),
        "LowerArm.L": (50.0 - 36.0 * u + 66.0 * snatch, 0.0, -18.0 - 14.0 * snatch),
        "Hand.L": (-24.0 * u + 20.0 * snatch, 0.0, -14.0),
        "Shoulder.R": (18.0 * u, -16.0 * u, -8.0),
        "UpperArm.R": (72.0 + 88.0 * u - 34.0 * snatch, -14.0, -14.0 + 18.0 * snatch),
        "LowerArm.R": (50.0 - 36.0 * u + 66.0 * snatch, 0.0, 18.0 + 14.0 * snatch),
        "Hand.R": (-24.0 * u + 20.0 * snatch, 0.0, 14.0),
        # Trailing legs scissor athletically behind
        "UpperLeg.L": (30.0 - 54.0 * u, 6.0, 8.0),
        "LowerLeg.L": (-52.0 + 22.0 * u, 0.0, -4.0),
        "Foot.L": (-40.0 * u, 0.0, 0.0),
        "UpperLeg.R": (16.0 - 44.0 * u, -6.0, -8.0),
        "LowerLeg.R": (-38.0 + 10.0 * u, 0.0, 4.0),
        "Foot.R": (-40.0 * u, 0.0, 0.0),
    }
    return (0.0, -0.14 - 0.14 * u, -0.05 - 0.14 * u), e, None


def pose_get_up(t: float) -> PoseResult:
    """Athletic scramble up off the turf (one-shot, 0.62s): hands push turf -> knee drive -> upright ready!"""
    u = smootherstep(t)
    push = keyframe_curve(t, [(0.0, 1.0), (0.38, 0.85), (0.75, 0.2), (1.0, 0.0)])
    e = {
        "Hips": (-74.0 * (1.0 - u) - 10.0 * u, 14.0 * (1.0 - u), 0.0),
        "Spine": (-14.0 * push - 8.0 * u, -8.0 * (1.0 - u), 0.0),
        "Chest": (10.0 * push - 6.0 * u, -6.0 * (1.0 - u), 0.0),
        "Neck": (32.0 * push + 8.0 * u, 0.0, 0.0),
        "Head": (36.0 * push + 10.0 * u, 0.0, 0.0),
        "Shoulder.L": (8.0 * push, 10.0 * push, 5.0),
        "UpperArm.L": (88.0 * push + 18.0 * u, 10.0, 16.0),
        "LowerArm.L": (34.0 * push + 34.0 * u, 0.0, -10.0),
        "Hand.L": (-44.0 * push + 6.0 * u, 0.0, -6.0),
        "Shoulder.R": (8.0 * push, -10.0 * push, -5.0),
        "UpperArm.R": (82.0 * push + 18.0 * u, -10.0, -16.0),
        "LowerArm.R": (40.0 * push + 36.0 * u, 0.0, 10.0),
        "Hand.R": (-44.0 * push + 6.0 * u, 0.0, 6.0),
        # Left foot plants early to push up, right leg follows
        "UpperLeg.L": (84.0 * (1.0 - u) + 26.0 * u, 12.0, 14.0),
        "LowerLeg.L": (-98.0 * (1.0 - u) - 34.0 * u, 0.0, -6.0),
        "Foot.L": (32.0 * (1.0 - u) + 14.0 * u, 0.0, -4.0),
        "UpperLeg.R": (56.0 * (1.0 - u) + 22.0 * u, -10.0, -12.0),
        "LowerLeg.R": (-88.0 * (1.0 - u) - 30.0 * u, 0.0, 6.0),
        "Foot.R": (20.0 * (1.0 - u) + 12.0 * u, 0.0, 4.0),
    }
    return (0.0, -0.52 * (1.0 - u) - 0.09 * u, 0.16 * (1.0 - u)), e, (0.055, 0.0)


def pose_holder_kneel(t: float) -> PoseResult:
    """
    Authentic NFL Field Goal / PAT Holder Kneel (loop, 1.40s):
    - Left knee & shin planted cleanly on the turf!
    - Right foot planted flat in front with bent 90-deg knee!
    - Torso leaned forward toward the spot, fingertips reaching down to hold the top of the
      vertical football at (0.0, 0.26..0.30, -0.60), eyes glancing calmly toward the kicker!
    """
    br = math.sin(TAU * t)
    glance = math.sin(TAU * t + 0.4)
    e = {
        "Hips": (-38.0, -4.0, 0.0),
        "Spine": (-18.0, -2.0, 0.0),
        "Chest": (-10.0, -2.0, 0.8 * br),
        "Neck": (22.0, 12.0 + 4.0 * glance, 0.0),
        "Head": (22.0, 18.0 + 8.0 * glance, 0.0),
        # Right fingertip steadies the top tip of the upright football at (0.0, 0.27, -0.58)!
        # Left hand hovers poised beside the ball with subtle live breathing/ready motion.
        "Shoulder.L": (0.0, 0.0, -14.0),
        "UpperArm.L": (72.0 + 3.5 * br, 12.0, -8.0),
        "LowerArm.L": (24.0 - 3.0 * br, 0.0, -14.0),
        "Hand.L": (-16.0, 0.0, -6.0),
        "Shoulder.R": (0.0, 0.0, 14.0),
        "UpperArm.R": (66.0, -10.0, 8.0),
        "LowerArm.R": (20.0, 0.0, 12.0),
        "Hand.R": (-20.0, 0.0, 6.0),
        # Left knee DOWN on the grass, shin resting back along the turf!
        "UpperLeg.L": (42.0, 4.0, 6.0),
        "LowerLeg.L": (-90.0, 0.0, -4.0),
        "Foot.L": (-36.0, 0.0, 0.0),
        # Right foot PLANTED flat in front, knee bent ~90 deg!
        "UpperLeg.R": (126.0, -10.0, -14.0),
        "LowerLeg.R": (-94.0, 0.0, 8.0),
        "Foot.R": (16.0, 0.0, 4.0),
    }
    return (0.0, -0.48, 0.06), e, (0.088, 0.0)


def pose_kick_windup(t: float) -> PoseResult:
    """
    Authentic NFL Kicking Windup (one-shot, 0.48s, holds coiled at peak while charging kick meter):
    - Left plant foot plants firmly beside the ball.
    - Right kicking leg draws far BACK with knee bent deeply (-96 deg) & toe locked down like a spring.
    - Hips & torso coil back (-22 deg yaw), left balance arm reaches out/forward, eyes locked on ball!
    """
    u = smootherstep(clamp(t / 0.78, 0.0, 1.0))
    tension = math.sin(TAU * t) * 0.25 * u
    e = {
        "Hips": (-12.0 - 6.0 * u, -22.0 * u, -5.0 * u),
        "Spine": (-6.0 - 4.0 * u, -12.0 * u, -3.0 * u),
        "Chest": (-4.0 - 4.0 * u, -14.0 * u, -3.0 * u),
        # Head stays locked DOWN on the football on the tee/spot!
        "Neck": (2.0 - 8.0 * u, 16.0 * u, 3.0 * u),
        "Head": (0.0 - 14.0 * u, 20.0 * u, 3.0 * u),
        # Left balance arm sweeps forward & wide for athletic counterbalance
        "Shoulder.L": (4.0 + 4.0 * u, 0.0, -10.0 * u),
        "UpperArm.L": (22.0 + 42.0 * u, 14.0, 14.0 + 18.0 * u),
        "LowerArm.L": (44.0 + 10.0 * u, 0.0, -12.0),
        "Hand.L": (6.0, 0.0, -6.0),
        # Right arm pulls back & slightly wide opposite the coiled right hip
        "Shoulder.R": (2.0, 0.0, 10.0 * u),
        "UpperArm.R": (16.0 - 46.0 * u, -14.0, -16.0 - 16.0 * u),
        "LowerArm.R": (50.0 + 14.0 * u, 0.0, 12.0),
        "Hand.R": (6.0, 0.0, 6.0),
        # Left plant foot firmly grounded beside the ball (slight athletic knee flex)
        "UpperLeg.L": (26.0 + 4.0 * u, 8.0, 10.0),
        "LowerLeg.L": (-32.0 - 4.0 * u, 0.0, -4.0),
        "Foot.L": (12.0 + 4.0 * u, 0.0, -3.0),
        # Right kicking leg draws FAR BACK, knee cocked deeply, ankle locked plantarflexed!
        "UpperLeg.R": (16.0 - 62.0 * u - 3.0 * tension, -8.0, -10.0),
        "LowerLeg.R": (-26.0 - 74.0 * u - 3.0 * tension, 0.0, 4.0),
        "Foot.R": (6.0 - 34.0 * u, 0.0, 0.0),
    }
    return (-0.03 * u, -0.10 - 0.02 * u, 0.04 * u), e, (0.088, 0.0)


def pose_kick(t: float) -> PoseResult:
    """
    Authentic NFL Placekick / Punt Strike & Follow-Through (one-shot, 0.65s):
    Starts directly from the coiled `KickWindup` pose at t=0.0 -> explodes through ball contact
    at t=0.26 -> swings high into full NFL follow-through and athletic balance landing!
    """
    # At t=0.0: whip=0 (matches KickWindup peak!); explodes to whip=1 by t=0.38, settles cleanly by 1.0
    whip = keyframe_curve(t, [(0.0, 0.0), (0.26, 0.78), (0.46, 1.0), (0.78, 0.82), (1.0, 0.25)])
    snap = keyframe_curve(t, [(0.0, 0.0), (0.22, 0.92), (0.48, 1.0), (0.82, 0.72), (1.0, 0.20)])
    hop = keyframe_curve(t, [(0.0, 0.0), (0.24, 0.0), (0.46, 1.0), (0.76, 0.0), (1.0, 0.0)])

    e = {
        "Hips": (-18.0 + 34.0 * whip, -22.0 + 54.0 * whip, -5.0 + 20.0 * whip),
        "Spine": (-10.0 + 22.0 * whip, -12.0 + 30.0 * whip, -3.0 + 13.0 * whip),
        "Chest": (-8.0 + 18.0 * whip, -14.0 + 38.0 * whip, -3.0 + 11.0 * whip),
        "Neck": (-6.0 + 12.0 * whip, 16.0 - 22.0 * whip, 3.0 - 9.0 * whip),
        "Head": (-14.0 + 22.0 * whip, 20.0 - 26.0 * whip, 3.0 - 9.0 * whip),
        # Left balance arm whips sharply back & across for rotational power!
        "Shoulder.L": (8.0 - 4.0 * whip, 0.0, -10.0 + 24.0 * whip),
        "UpperArm.L": (64.0 - 114.0 * whip, 14.0, 32.0 + 10.0 * whip),
        "LowerArm.L": (54.0 - 8.0 * whip, 0.0, -12.0),
        "Hand.L": (6.0, 0.0, -6.0),
        # Right arm swings forward & across chest to counterbalance the high right leg!
        "Shoulder.R": (2.0 + 6.0 * whip, 0.0, 10.0 - 22.0 * whip),
        "UpperArm.R": (-30.0 + 108.0 * whip, -14.0 + 24.0 * whip, -32.0 + 24.0 * whip),
        "LowerArm.R": (64.0 - 10.0 * whip, 0.0, 12.0),
        "Hand.R": (6.0, 0.0, 6.0),
        # Left plant leg locks & pops slightly off turf on big follow-through
        "UpperLeg.L": (30.0 - 16.0 * whip, 8.0, 10.0),
        "LowerLeg.L": (-36.0 + 24.0 * whip, 0.0, -4.0),
        "Foot.L": (16.0 - 30.0 * hop, 0.0, -3.0),
        # Right kicking leg explodes from -46 deg back -> +84 deg HIGH follow-through, knee snapping straight!
        "UpperLeg.R": (-46.0 + 132.0 * whip, -8.0 + 14.0 * whip, -10.0 + 22.0 * whip),
        "LowerLeg.R": (-100.0 + 94.0 * snap, 0.0, 4.0),
        "Foot.R": (-28.0 - 16.0 * whip, 0.0, 0.0),
    }
    return (-0.03 - 0.04 * whip, -0.10, 0.04 - 0.12 * whip), e, (0.088, 0.055 * hop)


def pose_celebrate(t: float) -> PoseResult:
    """High-energy Touchdown Celebration: athletic fist-pump & double-arm flex bounce!"""
    s1 = math.sin(TAU * t)
    s2 = math.sin(TAU * t * 2.0)
    pump = max(0.0, math.sin(TAU * t * 2.0))
    e = {
        "Hips": (-8.0 + 6.0 * pump, 14.0 * s1, 5.0 * s1),
        "Spine": (-4.0 + 8.0 * pump, -8.0 * s1, -3.0 * s1),
        "Chest": (2.0 + 10.0 * pump, -10.0 * s1, -3.0 * s1),
        "Neck": (6.0 + 6.0 * pump, 6.0 * s1, 0.0),
        "Head": (10.0 + 8.0 * pump, 10.0 * s1, 0.0),
        "Shoulder.L": (8.0 + 10.0 * pump, 0.0, 18.0 + 12.0 * pump),
        "UpperArm.L": (92.0 + 52.0 * pump, 10.0, 34.0 + 16.0 * pump),
        "LowerArm.L": (78.0 - 34.0 * pump, 0.0, -14.0),
        "Hand.L": (10.0, 0.0, -8.0),
        "Shoulder.R": (8.0 + 10.0 * pump, 0.0, -18.0 - 12.0 * pump),
        "UpperArm.R": (92.0 + 52.0 * pump, -10.0, -34.0 - 16.0 * pump),
        "LowerArm.R": (78.0 - 34.0 * pump, 0.0, 14.0),
        "Hand.R": (10.0, 0.0, 8.0),
        "UpperLeg.L": (24.0 - 12.0 * pump, 10.0, 12.0),
        "LowerLeg.L": (-34.0 + 22.0 * pump, 0.0, -5.0),
        "Foot.L": (14.0 - 24.0 * pump, 0.0, -4.0),
        "UpperLeg.R": (24.0 - 12.0 * pump, -10.0, -12.0),
        "LowerLeg.R": (-34.0 + 22.0 * pump, 0.0, 5.0),
        "Foot.R": (14.0 - 24.0 * pump, 0.0, 4.0),
    }
    return (0.04 * s1, -0.08, 0.0), e, (0.055, 0.14 * max(0.0, s2))


# ---------------------------------------------------------------------------
# Master Animation Registry (41 Clips: 28 Upgraded Originals + 13 NEW Trench Clips)
# (name, duration_secs, fps, looping, pose_fn)
# ---------------------------------------------------------------------------

ANIM_SPECS: List[Tuple[str, float, int, bool, Callable[[float], PoseResult]]] = [
    # --- Core Locomotion & Idle ---
    ("Idle",             1.60, 30, True,  pose_idle),
    ("Run",              0.80, 30, True,  pose_run),
    ("Sprint",           0.58, 30, True,  pose_sprint),
    ("BallCarry",        0.60, 30, True,  pose_ball_carry),
    ("DbBackpedal",      0.68, 30, True,  pose_db_backpedal),
    # --- Pre-Snap Trench Stances ---
    ("ThreePointStance", 1.20, 30, True,  pose_three_point_right),
    ("OlThreePointLeft", 1.20, 30, True,  pose_three_point_left),
    ("OlTwoPointRight",  1.20, 30, True,  pose_ol_two_point_right),
    ("OlTwoPointLeft",   1.20, 30, True,  pose_ol_two_point_left),
    ("OlCenterStance",   1.20, 30, True,  pose_ol_center_stance),
    # --- Pass Sets (Rebuilt with real kick-slide!) ---
    ("PassSetLeft",      0.68, 30, True,  pose_pass_set_left),
    ("PassSetRight",     0.68, 30, True,  pose_pass_set_right),
    # --- NEW & Upgraded Trench Combat Suite (14 Clips!) ---
    ("BlockEngage",      0.72, 30, True,  pose_block_engage),
    ("OlPassPunch",      0.42, 30, False, pose_ol_pass_punch),
    ("OlPassMirror",     0.72, 30, True,  pose_ol_pass_mirror),
    ("OlAnchorRecoil",   0.56, 30, True,  pose_ol_anchor_recoil),
    ("OlRunDrive",       0.56, 30, True,  pose_ol_run_drive),
    ("OlReachBlock",     0.62, 30, True,  pose_ol_reach_block),
    ("DlBullRush",       0.56, 30, True,  pose_dl_bull_rush),
    ("DlHandFight",      0.68, 30, True,  pose_dl_hand_fight),
    ("DlSwimLeft",       0.52, 30, False, pose_dl_swim_left),
    ("DlSwimRight",      0.52, 30, False, pose_dl_swim_right),
    ("DlRipLeft",        0.52, 30, False, pose_dl_rip_left),
    ("DlRipRight",       0.52, 30, False, pose_dl_rip_right),
    ("DlSpinMove",       0.54, 30, False, pose_dl_spin_move),
    ("TrenchStagger",    0.48, 30, False, pose_trench_stagger),
    # --- Quarterback Pocket & Passing ---
    ("QbShotgunStance",  1.40, 30, True,  pose_qb_shotgun_stance),
    ("QbPocketIdle",     1.10, 30, True,  pose_qb_pocket_idle),
    ("QbDropback",       0.72, 30, True,  pose_qb_dropback),
    ("QbPocketStepUp",   0.68, 30, True,  pose_qb_pocket_step_up),
    ("QbPocketSlideL",   0.68, 30, True,  pose_qb_pocket_slide_l),
    ("QbPocketSlideR",   0.68, 30, True,  pose_qb_pocket_slide_r),
    ("ThrowWindup",      0.55, 30, False, pose_throw_windup),
    ("ThrowRelease",     0.56, 30, False, pose_throw_release),
    # --- Catching, Tackling, Diving, Kicking, Recovery ---
    ("CatchReach",       0.70, 30, True,  pose_catch_reach),
    ("TackleWrap",       0.56, 30, True,  pose_tackle_wrap),
    ("TackleDive",       0.56, 30, False, pose_tackle_dive),
    ("CatchDive",        0.56, 30, False, pose_catch_dive),
    ("GetUp",            0.62, 30, False, pose_get_up),
    ("HolderKneel",      1.40, 30, True,  pose_holder_kneel),
    ("KickWindup",       0.48, 30, False, pose_kick_windup),
    ("Kick",             0.65, 30, False, pose_kick),
    ("Celebrate",        1.10, 30, True,  pose_celebrate),
]


# ---------------------------------------------------------------------------
# GLB Compilation
# ---------------------------------------------------------------------------

def load_glb(path: str) -> Tuple[dict, bytes]:
    with open(path, "rb") as f:
        magic, version, length = struct.unpack("<4sII", f.read(12))
        assert magic == b"glTF" and version == 2, f"Not a valid glTF 2.0 GLB: {path}"
        clen, ctype = struct.unpack("<I4s", f.read(8))
        assert ctype == b"JSON"
        gltf = json.loads(f.read(clen))
        blen, btype = struct.unpack("<I4s", f.read(8))
        assert btype == b"BIN\x00"
        bin_data = f.read(blen)
    return gltf, bin_data


def strip_existing_animations(gltf: dict, bin_data: bytes) -> Tuple[dict, bytearray]:
    """Removes old animation accessors/bufferViews cleanly, keeping all mesh/skin/image data intact."""
    anim_accs = set()
    for a in gltf.get("animations", []):
        for s in a["samplers"]:
            anim_accs.add(s["input"])
            anim_accs.add(s["output"])
    non_anim_accs = sorted(set(range(len(gltf["accessors"]))) - anim_accs)
    assert non_anim_accs == list(range(len(non_anim_accs))), "Expected contiguous non-anim accessors"

    non_anim_bvs = set()
    for i in non_anim_accs:
        if "bufferView" in gltf["accessors"][i]:
            non_anim_bvs.add(gltf["accessors"][i]["bufferView"])
    for img in gltf.get("images", []):
        if "bufferView" in img:
            non_anim_bvs.add(img["bufferView"])
    non_anim_bvs_sorted = sorted(non_anim_bvs)
    assert non_anim_bvs_sorted == list(range(len(non_anim_bvs_sorted))), "Expected contiguous non-anim bufferViews"

    prefix_end = max(
        gltf["bufferViews"][i].get("byteOffset", 0) + gltf["bufferViews"][i]["byteLength"]
        for i in non_anim_bvs_sorted
    )
    # 4-byte align prefix_end
    pad = (4 - (prefix_end % 4)) % 4
    new_bin = bytearray(bin_data[:prefix_end]) + bytearray(pad)

    new_gltf = copy.deepcopy(gltf)
    new_gltf["accessors"] = new_gltf["accessors"][: len(non_anim_accs)]
    new_gltf["bufferViews"] = new_gltf["bufferViews"][: len(non_anim_bvs_sorted)]
    new_gltf["animations"] = []
    return new_gltf, new_bin


def append_accessor(
    gltf: dict,
    bin_buf: bytearray,
    raw_bytes: bytes,
    acc_type: str,
    count: int,
    mins: Optional[List[float]] = None,
    maxs: Optional[List[float]] = None,
) -> int:
    # Ensure 4-byte alignment
    pad = (4 - (len(bin_buf) % 4)) % 4
    if pad:
        bin_buf.extend(b"\x00" * pad)
    offset = len(bin_buf)
    bin_buf.extend(raw_bytes)

    bv_idx = len(gltf["bufferViews"])
    gltf["bufferViews"].append({
        "buffer": 0,
        "byteOffset": offset,
        "byteLength": len(raw_bytes),
    })

    acc = {
        "bufferView": bv_idx,
        "componentType": 5126,  # FLOAT
        "count": count,
        "type": acc_type,
    }
    if mins is not None:
        acc["min"] = mins
    if maxs is not None:
        acc["max"] = maxs
    acc_idx = len(gltf["accessors"])
    gltf["accessors"].append(acc)
    return acc_idx


def compile_animations(
    skel: Skeleton,
    gltf: dict,
    bin_buf: bytearray,
) -> Dict[str, List[Dict[str, Tuple[float, float, float]]]]:
    """
    Compiles all 41 clips into glTF animations + returns sampled world joint frames
    for verification and visual contact-sheet rendering.
    """
    sampled_world_clips: Dict[str, List[Dict[str, Tuple[float, float, float]]]] = {}

    for name, duration, fps, looping, pose_fn in ANIM_SPECS:
        n_steps = max(8, int(round(duration * fps)))
        n_frames = n_steps + 1  # includes t=0.0 and t=duration (exact loop closure!)
        times = [duration * (i / n_steps) for i in range(n_frames)]

        # Shared time accessor for this clip
        time_bytes = struct.pack(f"<{n_frames}f", *times)
        time_acc = append_accessor(
            gltf, bin_buf, time_bytes, "SCALAR", n_frames,
            mins=[times[0]], maxs=[times[-1]],
        )

        # Sample frames
        hips_translations: List[Tuple[float, float, float]] = []
        bone_quats: Dict[str, List[Tuple[float, float, float, float]]] = {b: [] for b in BONE_NAMES}
        world_frames: List[Dict[str, Tuple[float, float, float]]] = []

        for i in range(n_frames):
            # For looping clips, evaluate t=0 at the closing frame so frame[-1] == frame[0] bitwise!
            frac = 0.0 if (looping and i == n_steps) else (i / n_steps)
            hips_off, eulers, ground_spec = pose_fn(frac)
            if ground_spec is not None:
                target_fy, air_lift = ground_spec
                hips_off = skel.ground_hips_y(hips_off, eulers, target_fy, air_lift)

            hips_idx = skel.name_to_idx["Hips"]
            ht = skel.rest_t[hips_idx]
            hips_translations.append((ht[0] + hips_off[0], ht[1] + hips_off[1], ht[2] + hips_off[2]))

            for b in BONE_NAMES:
                idx = skel.name_to_idx[b]
                rx, ry, rz = eulers.get(b, (0.0, 0.0, 0.0))
                q = q_norm(q_mul(skel.rest_r[idx], euler_deg_to_quat(rx, ry, rz)))
                # Enforce hemisphere continuity for smooth SLERP
                if bone_quats[b] and q_dot(bone_quats[b][-1], q) < 0.0:
                    q = (-q[0], -q[1], -q[2], -q[3])
                bone_quats[b].append(q)

            world_frames.append(skel.eval_world_positions(hips_off, eulers))

        sampled_world_clips[name] = world_frames

        samplers = []
        channels = []

        # Hips translation channel
        t_flat = [c for v in hips_translations for c in v]
        t_acc = append_accessor(
            gltf, bin_buf, struct.pack(f"<{len(t_flat)}f", *t_flat), "VEC3", n_frames
        )
        samplers.append({"input": time_acc, "interpolation": "LINEAR", "output": t_acc})
        channels.append({
            "sampler": len(samplers) - 1,
            "target": {"node": skel.name_to_idx["Hips"], "path": "translation"},
        })

        # Rotation channels for all 19 bones
        for b in BONE_NAMES:
            qs = bone_quats[b]
            q_flat = [c for q in qs for c in q]
            q_acc = append_accessor(
                gltf, bin_buf, struct.pack(f"<{len(q_flat)}f", *q_flat), "VEC4", n_frames
            )
            samplers.append({"input": time_acc, "interpolation": "LINEAR", "output": q_acc})
            channels.append({
                "sampler": len(samplers) - 1,
                "target": {"node": skel.name_to_idx[b], "path": "rotation"},
            })

        gltf["animations"].append({
            "name": name,
            "channels": channels,
            "samplers": samplers,
        })

    return sampled_world_clips


def save_glb(path: str, gltf: dict, bin_buf: bytearray) -> None:
    gltf["buffers"][0]["byteLength"] = len(bin_buf)
    json_bytes = json.dumps(gltf, separators=(",", ":")).encode("utf-8")
    json_pad = (4 - (len(json_bytes) % 4)) % 4
    json_bytes += b" " * json_pad

    bin_pad = (4 - (len(bin_buf) % 4)) % 4
    bin_bytes = bytes(bin_buf) + b"\x00" * bin_pad

    total_len = 12 + 8 + len(json_bytes) + 8 + len(bin_bytes)
    with open(path, "wb") as f:
        f.write(struct.pack("<4sII", b"glTF", 2, total_len))
        f.write(struct.pack("<I4s", len(json_bytes), b"JSON"))
        f.write(json_bytes)
        f.write(struct.pack("<I4s", len(bin_bytes), b"BIN\x00"))
        f.write(bin_bytes)


# ---------------------------------------------------------------------------
# Verification & Biomechanical QA Checks
# ---------------------------------------------------------------------------

def verify_clips(sampled: Dict[str, List[Dict[str, Tuple[float, float, float]]]]) -> None:
    print(f"\n=== Biomechanical Verification ({len(sampled)} clips) ===")
    errors = []

    for name, dur, fps, looping, _ in ANIM_SPECS:
        frames = sampled[name]
        # 1. Check loop closure
        if looping:
            max_seam = max(v3_dist(frames[0][b], frames[-1][b]) for b in BONE_NAMES)
            if max_seam > 1e-4:
                errors.append(f"{name}: loop seam error {max_seam:.5f}m")

        # 2. Check motion liveness (ZERO frozen clips!)
        max_joint_disp = max(
            max(v3_dist(frames[0][b], f[b]) for f in frames)
            for b in BONE_NAMES
        )
        if max_joint_disp < 0.008:
            errors.append(f"{name}: appears frozen! max_joint_disp={max_joint_disp:.4f}m")

        # 3. Check ground penetration on grounded animations
        if name not in ("TackleDive", "CatchDive"):
            min_fy = min(min(f["Foot.L"][1], f["Foot.R"][1]) for f in frames)
            if min_fy < 0.01:
                errors.append(f"{name}: foot sinks below turf (min_foot_y={min_fy:.3f})")

    # 4. Specific football geometry assertions
    # BallCarry: Hand.R tucked near right chest/ribs
    bc_hr = sampled["BallCarry"][0]["Hand.R"]
    if not (0.05 <= bc_hr[0] <= 0.42 and 0.90 <= bc_hr[1] <= 1.35 and -0.45 <= bc_hr[2] <= 0.05):
        errors.append(f"BallCarry Hand.R out of chest-cradle zone: {bc_hr}")

    # QbPocketIdle: Hand.L & Hand.R cupped together at chest height
    qpi = sampled["QbPocketIdle"][0]
    hand_gap = v3_dist(qpi["Hand.L"], qpi["Hand.R"])
    if not (0.10 <= hand_gap <= 0.36 and 1.05 <= qpi["Hand.R"][1] <= 1.38):
        errors.append(f"QbPocketIdle hands not cupped at chest: gap={hand_gap:.3f} R={qpi['Hand.R']} L={qpi['Hand.L']}")

    # ThrowWindup peak: Hand.R raised high near helmet ear
    tw_peak = sampled["ThrowWindup"][int(len(sampled["ThrowWindup"]) * 0.75)]["Hand.R"]
    if tw_peak[1] < 1.32:
        errors.append(f"ThrowWindup Hand.R too low at cocked peak: {tw_peak}")

    # OlPassPunch peak: hands at chest/breastplate height (> 1.05m, NOT waist 0.84m!)
    opp = sampled["OlPassPunch"][int(len(sampled["OlPassPunch"]) * 0.30)]
    if opp["Hand.L"][1] < 1.04 or opp["Hand.R"][1] < 1.04:
        errors.append(f"OlPassPunch hands too low (waist hand-holding!): L={opp['Hand.L']} R={opp['Hand.R']}")

    # DlHandFight: must be ASYMMETRIC between Hand.L and Hand.R (no symmetrical hand-holding!)
    dlhf = sampled["DlHandFight"]
    max_asym = max(abs(f["Hand.L"][1] - f["Hand.R"][1]) + abs(f["Hand.L"][2] - f["Hand.R"][2]) for f in dlhf)
    if max_asym < 0.14:
        errors.append(f"DlHandFight too symmetrical (max_asym={max_asym:.3f}m)")

    # 3-Point stances: planted down-hand MUST reach the turf (wrist y <= 0.175m, NOT floating at 0.35m!)
    for stance_name, down_hand in [("ThreePointStance", "Hand.R"), ("OlThreePointLeft", "Hand.L")]:
        max_wy = max(f[down_hand][1] for f in sampled[stance_name])
        if max_wy > 0.175:
            errors.append(f"{stance_name}: {down_hand} wrist floats too high off turf (max_y={max_wy:.3f}m)")

    # Center stance: right snapping hand MUST sit low over the football (wrist y <= 0.24m)
    max_c_wy = max(f["Hand.R"][1] for f in sampled["OlCenterStance"])
    if max_c_wy > 0.24:
        errors.append(f"OlCenterStance: Hand.R floats above football (max_y={max_c_wy:.3f}m)")

    # Print key summaries
    for key_clip in ["ThreePointStance", "OlThreePointLeft", "OlCenterStance", "OlPassPunch", "OlPassMirror", "OlRunDrive", "DlBullRush", "DlHandFight",
                     "DlSwimLeft", "DlRipLeft", "PassSetLeft", "BallCarry", "QbPocketIdle", "ThrowWindup"]:
        f_mid = sampled[key_clip][len(sampled[key_clip]) // 3]
        print(
            f"  {key_clip:16s} | Hips.y={f_mid['Hips'][1]:.2f} "
            f"Hand.L=({f_mid['Hand.L'][0]:+.2f},{f_mid['Hand.L'][1]:.2f},{f_mid['Hand.L'][2]:+.2f}) "
            f"Hand.R=({f_mid['Hand.R'][0]:+.2f},{f_mid['Hand.R'][1]:.2f},{f_mid['Hand.R'][2]:+.2f}) "
            f"FootMinY={min(f_mid['Foot.L'][1], f_mid['Foot.R'][1]):.3f}"
        )

    if errors:
        print("\nVERIFICATION FAILED:")
        for err in errors:
            print("  ERROR:", err)
        sys.exit(1)
    print(f"All {len(sampled)} clips passed biomechanical verification!")


# ---------------------------------------------------------------------------
# 3D-Projected Visual Contact Sheet Renderer (PIL)
# ---------------------------------------------------------------------------

SKELETON_EDGES = [
    ("Hips", "Spine"), ("Spine", "Chest"), ("Chest", "Neck"), ("Neck", "Head"),
    ("Chest", "Shoulder.L"), ("Shoulder.L", "UpperArm.L"), ("UpperArm.L", "LowerArm.L"), ("LowerArm.L", "Hand.L"),
    ("Chest", "Shoulder.R"), ("Shoulder.R", "UpperArm.R"), ("UpperArm.R", "LowerArm.R"), ("LowerArm.R", "Hand.R"),
    ("Hips", "UpperLeg.L"), ("UpperLeg.L", "LowerLeg.L"), ("LowerLeg.L", "Foot.L"),
    ("Hips", "UpperLeg.R"), ("UpperLeg.R", "LowerLeg.R"), ("LowerLeg.R", "Foot.R"),
]

def render_contact_sheets(
    sampled: Dict[str, List[Dict[str, Tuple[float, float, float]]]],
    out_dir: str,
) -> None:
    from PIL import Image, ImageDraw

    os.makedirs(out_dir, exist_ok=True)

    def proj(p, cx, cy, scale, yaw_deg, pitch_deg=14.0):
        x, y, z = p
        ry = math.radians(yaw_deg)
        rp = math.radians(pitch_deg)
        # Rotate around Y
        x1 = x * math.cos(ry) - z * math.sin(ry)
        z1 = x * math.sin(ry) + z * math.cos(ry)
        # Pitch around X
        y2 = y * math.cos(rp) - z1 * math.sin(rp)
        return (cx + x1 * scale, cy - y2 * scale)

    def draw_player(draw, frame, offset_xyz, face_yaw_deg, cam_yaw, cx, cy, scale, body_col, accent_col):
        ry = math.radians(face_yaw_deg)
        def xform(pt):
            x, y, z = pt
            rx = x * math.cos(ry) - z * math.sin(ry)
            rz = x * math.sin(ry) + z * math.cos(ry)
            return (rx + offset_xyz[0], y + offset_xyz[1], rz + offset_xyz[2])

        pts = {b: xform(frame[b]) for b in BONE_NAMES}
        # Draw shadow ellipse on turf y=0
        hp = pts["Hips"]
        s0 = proj((hp[0] - 0.25, 0.0, hp[2] - 0.25), cx, cy, scale, cam_yaw)
        s1 = proj((hp[0] + 0.25, 0.0, hp[2] + 0.25), cx, cy, scale, cam_yaw)
        draw.ellipse([min(s0[0], s1[0]), min(s0[1], s1[1]) - 4, max(s0[0], s1[0]), max(s0[1], s1[1]) + 4], fill=(22, 65, 32))

        for a, b in SKELETON_EDGES:
            pa = proj(pts[a], cx, cy, scale, cam_yaw)
            pb = proj(pts[b], cx, cy, scale, cam_yaw)
            w = 5 if a in ("Hips", "Spine", "Chest") else 4
            col = accent_col if (".R" in b or b == "Head") else body_col
            draw.line([pa, pb], fill=col, width=w)
        # Helmet circle
        hd = proj(pts["Head"], cx, cy, scale, cam_yaw)
        draw.ellipse([hd[0] - 8, hd[1] - 10, hd[0] + 8, hd[1] + 6], fill=accent_col, outline=(255, 255, 255), width=1)
        # Hands dots
        for hb in ("Hand.L", "Hand.R"):
            p = proj(pts[hb], cx, cy, scale, cam_yaw)
            draw.ellipse([p[0] - 4, p[1] - 4, p[0] + 4, p[1] + 4], fill=(255, 230, 120))

    # Sheet 1: HEAD-TO-HEAD TRENCH BATTLES (OL vs DL at 0.95m spacing across 5 time frames!)
    matchups = [
        ("Pass Punch vs Bull Rush",  "OlPassPunch",    "DlBullRush",   0.98),
        ("Pass Mirror vs HandFight", "OlPassMirror",   "DlHandFight",  0.96),
        ("Anchor Recoil vs Bull",    "OlAnchorRecoil", "DlBullRush",   0.94),
        ("Run Drive vs HandFight",   "OlRunDrive",     "DlHandFight",  0.92),
        ("Pass Mirror vs Swim Left", "OlPassMirror",   "DlSwimLeft",   0.96),
        ("Pass Set L vs Rip Left",   "PassSetLeft",    "DlRipLeft",    1.02),
    ]
    cw, ch = 220, 190
    cols = 5
    img = Image.new("RGB", (cw * cols + 180, ch * len(matchups) + 40), (18, 28, 22))
    draw = ImageDraw.Draw(img)
    draw.text((16, 10), "TRENCH MATCHUPS (Blue=OL facing right, Red=DL facing left, 3/4 Sideline View, dist ~0.95m)", fill=(240, 240, 240))

    for row_i, (title, ol_anim, dl_anim, dist) in enumerate(matchups):
        y0 = 40 + row_i * ch
        draw.line([(0, y0), (img.width, y0)], fill=(50, 75, 58), width=1)
        draw.text((10, y0 + 70), title, fill=(235, 235, 235))
        draw.text((10, y0 + 90), f"OL: {ol_anim}", fill=(120, 195, 255))
        draw.text((10, y0 + 106), f"DL: {dl_anim}", fill=(255, 130, 120))
        ol_fs = sampled[ol_anim]
        dl_fs = sampled[dl_anim]
        for col_i in range(cols):
            frac = col_i / max(1, cols - 1)
            f_ol = ol_fs[int(frac * (len(ol_fs) - 1))]
            f_dl = dl_fs[int(frac * (len(dl_fs) - 1))]
            cx = 180 + col_i * cw + cw // 2
            cy = y0 + ch - 26
            # Turf line
            g0 = proj((-1.2, 0.0, 0.0), cx, cy, 76, 22)
            g1 = proj((1.2, 0.0, 0.0), cx, cy, 76, 22)
            draw.line([g0, g1], fill=(55, 110, 65), width=2)
            # OL on left facing +X (face_yaw = +90), DL on right facing -X (face_yaw = -90) — FACE-TO-FACE!
            draw_player(draw, f_ol, (-dist * 0.5, 0.0, 0.0), 90.0, 18.0, cx, cy, 76, (70, 165, 255), (150, 215, 255))
            draw_player(draw, f_dl, (dist * 0.5, 0.0, 0.0), -90.0, 18.0, cx, cy, 76, (235, 75, 65), (255, 155, 135))
            draw.text((180 + col_i * cw + 8, y0 + 6), f"t={int(frac*100)}%", fill=(180, 200, 185))

    p1 = os.path.join(out_dir, "trench_matchups.png")
    img.save(p1)
    print(f"Rendered {p1}")

    # Sheet 2: CORE ATHLETIC ANIMATIONS (Side & 3/4 view strips)
    showcase = [
        ("PassSetLeft (Kick-Slide)", "PassSetLeft", 55.0),
        ("DlSpinMove (360 Counter)", "DlSpinMove",  45.0),
        ("TrenchStagger (Recoil)",   "TrenchStagger", 55.0),
        ("Sprint (4.3 Speed)",       "Sprint",      75.0),
        ("BallCarry (High & Tight)", "BallCarry",   55.0),
        ("QbPocketIdle (Two-Hand)",  "QbPocketIdle", 35.0),
        ("ThrowWindup (Cocked)",     "ThrowWindup", 45.0),
        ("ThrowRelease (Kinetic)",   "ThrowRelease",45.0),
        ("CatchDive (Layout)",       "CatchDive",   75.0),
    ]
    img2 = Image.new("RGB", (cw * cols + 180, ch * len(showcase) + 40), (18, 24, 32))
    draw2 = ImageDraw.Draw(img2)
    draw2.text((16, 10), "ATHLETIC ANIMATION STRIPS (5 frames across cycle, 3/4 & Side views)", fill=(240, 240, 240))
    for row_i, (title, anim_name, cam_yaw) in enumerate(showcase):
        y0 = 40 + row_i * ch
        draw2.line([(0, y0), (img2.width, y0)], fill=(50, 62, 80), width=1)
        draw2.text((10, y0 + 78), title, fill=(235, 235, 235))
        fs = sampled[anim_name]
        for col_i in range(cols):
            frac = col_i / max(1, cols - 1)
            f = fs[int(frac * (len(fs) - 1))]
            cx = 180 + col_i * cw + cw // 2
            cy = y0 + ch - 26
            g0 = proj((-0.8, 0.0, 0.0), cx, cy, 74, cam_yaw)
            g1 = proj((0.8, 0.0, 0.0), cx, cy, 74, cam_yaw)
            draw2.line([g0, g1], fill=(55, 110, 65), width=2)
            draw_player(draw2, f, (0.0, 0.0, 0.0), 0.0, cam_yaw, cx, cy, 74, (90, 200, 255), (255, 210, 90))
            draw2.text((180 + col_i * cw + 8, y0 + 6), f"t={int(frac*100)}%", fill=(180, 195, 210))

    p2 = os.path.join(out_dir, "athletic_strips.png")
    img2.save(p2)
    print(f"Rendered {p2}")


def main():
    parser = argparse.ArgumentParser(description="Rebuild Grid-Iron player.glb animations")
    parser.add_argument("--input", default="assets/models/player.glb", help="Source player.glb")
    parser.add_argument("--output", default="assets/models/player.glb", help="Output player.glb")
    parser.add_argument("--render-sheets", default="", help="Optional directory for PNG QA contact sheets")
    args = parser.parse_args()

    gltf, bin_data = load_glb(args.input)
    skel = Skeleton(gltf)
    clean_gltf, clean_bin = strip_existing_animations(gltf, bin_data)
    sampled = compile_animations(skel, clean_gltf, clean_bin)
    if args.render_sheets:
        render_contact_sheets(sampled, args.render_sheets)
    verify_clips(sampled)
    save_glb(args.output, clean_gltf, clean_bin)
    sz = os.path.getsize(args.output)
    print(f"Wrote {args.output} ({sz / 1024:.1f} KB, {len(clean_gltf['animations'])} animations)")


if __name__ == "__main__":
    main()
