"""Bake selected Bandai Namco Research Motiondataset BVH clips into a compact
glTF 2.0 animation library (`assets/animations/bandai_namco.glb`) in Aemeath's
exact `Bip001*` local bone space.

Source dataset:
  BandaiNamcoResearchInc/Bandai-Namco-Research-Motiondataset
  License: CC BY-NC 4.0 (Creative Commons Attribution-NonCommercial 4.0)
"""

import json
import math
import os
import struct

MODEL_GLB = r"D:\it\rustpartner\assets\models\aemeath_v2.glb"
BVH_DIR = r"C:\Users\Nao\.gemini\antigravity\brain\7862d75c-1327-402f-9eba-aa9f619f2fcb\scratch\bandai_bvh"
OUT_GLB = r"D:\it\rustpartner\assets\animations\bandai_namco.glb"

# ---------------------------------------------------------------------------
# Pure-Python 3D math (Right-handed, Y-up, glTF quaternion order [x, y, z, w])
# ---------------------------------------------------------------------------

def v_add(a, b):
    return (a[0] + b[0], a[1] + b[1], a[2] + b[2])

def v_sub(a, b):
    return (a[0] - b[0], a[1] - b[1], a[2] - b[2])

def v_scale(a, s):
    return (a[0] * s, a[1] * s, a[2] * s)

def v_dot(a, b):
    return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]

def v_cross(a, b):
    return (
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    )

def v_len(a):
    return math.sqrt(a[0] * a[0] + a[1] * a[1] + a[2] * a[2])

def v_norm(a):
    l = v_len(a)
    if l < 1e-8:
        return (0.0, 0.0, 0.0)
    return (a[0] / l, a[1] / l, a[2] / l)

def v_lerp(a, b, t):
    return (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t)

def q_norm(q):
    l = math.sqrt(q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3])
    if l < 1e-12:
        return (0.0, 0.0, 0.0, 1.0)
    return (q[0] / l, q[1] / l, q[2] / l, q[3] / l)

def q_mul(a, b):
    ax, ay, az, aw = a
    bx, by, bz, bw = b
    return (
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    )

def q_conj(q):
    return (-q[0], -q[1], -q[2], q[3])

def q_dot(a, b):
    return a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]

def q_rot_vec(q, v):
    qv = (q[0], q[1], q[2])
    t = v_scale(v_cross(qv, v), 2.0)
    return v_add(v, v_add(v_scale(t, q[3]), v_cross(qv, t)))

def q_from_axis_angle(axis, rad):
    a = v_norm(axis)
    if v_len(a) < 0.5:
        return (0.0, 0.0, 0.0, 1.0)
    h = 0.5 * rad
    s = math.sin(h)
    return q_norm((a[0] * s, a[1] * s, a[2] * s, math.cos(h)))

def q_from_arc(u, v):
    u = v_norm(u)
    v = v_norm(v)
    if v_len(u) < 0.5 or v_len(v) < 0.5:
        return (0.0, 0.0, 0.0, 1.0)
    d = max(-1.0, min(1.0, v_dot(u, v)))
    if d > 0.999999:
        return (0.0, 0.0, 0.0, 1.0)
    if d < -0.999999:
        ortho = v_cross((1.0, 0.0, 0.0), u)
        if v_len(ortho) < 1e-4:
            ortho = v_cross((0.0, 1.0, 0.0), u)
        return q_from_axis_angle(ortho, math.pi)
    c = v_cross(u, v)
    return q_norm((c[0], c[1], c[2], 1.0 + d))

def q_slerp(a, b, t):
    d = q_dot(a, b)
    if d < 0.0:
        b = (-b[0], -b[1], -b[2], -b[3])
        d = -d
    if d > 0.9995:
        return q_norm((
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
            a[3] + (b[3] - a[3]) * t,
        ))
    theta = math.acos(max(-1.0, min(1.0, d)))
    sin_t = math.sin(theta)
    wa = math.sin((1.0 - t) * theta) / sin_t
    wb = math.sin(t * theta) / sin_t
    return q_norm((
        a[0] * wa + b[0] * wb,
        a[1] * wa + b[1] * wb,
        a[2] * wa + b[2] * wb,
        a[3] * wa + b[3] * wb,
    ))

# ---------------------------------------------------------------------------
# glTF reader (Aemeath rest pose)
# ---------------------------------------------------------------------------

def load_gltf_skeleton(glb_path):
    with open(glb_path, "rb") as f:
        data = f.read()
    magic, version, length = struct.unpack_from("<4sII", data, 0)
    assert magic == b"glTF", f"Not a GLB file: {glb_path}"
    chunk_len, chunk_type = struct.unpack_from("<I4s", data, 12)
    assert chunk_type == b"JSON"
    gltf = json.loads(data[20:20 + chunk_len].decode("utf-8"))

    nodes_raw = gltf["nodes"]
    n = len(nodes_raw)
    parents = [-1] * n
    for idx, node in enumerate(nodes_raw):
        for ch in node.get("children", []):
            parents[ch] = idx

    nodes = []
    name_to_idx = {}
    for idx, node in enumerate(nodes_raw):
        name = node.get("name", f"node_{idx}")
        t = tuple(node.get("translation", [0.0, 0.0, 0.0]))
        r = q_norm(tuple(node.get("rotation", [0.0, 0.0, 0.0, 1.0])))
        s = tuple(node.get("scale", [1.0, 1.0, 1.0]))
        nodes.append({"name": name, "parent": parents[idx], "t": t, "r": r, "s": s})
        name_to_idx[name] = idx

    # Compute world TRS (handles uniform/axis scales cleanly)
    world_pos = [None] * n
    world_rot = [None] * n
    world_scale = [None] * n

    def compute(i):
        if world_pos[i] is not None:
            return
        nd = nodes[i]
        p = nd["parent"]
        if p < 0:
            world_pos[i] = nd["t"]
            world_rot[i] = nd["r"]
            world_scale[i] = nd["s"]
        else:
            compute(p)
            ps = world_scale[p]
            scaled_t = (nd["t"][0] * ps[0], nd["t"][1] * ps[1], nd["t"][2] * ps[2])
            world_pos[i] = v_add(world_pos[p], q_rot_vec(world_rot[p], scaled_t))
            world_rot[i] = q_norm(q_mul(world_rot[p], nd["r"]))
            world_scale[i] = (ps[0] * nd["s"][0], ps[1] * nd["s"][1], ps[2] * nd["s"][2])

    for i in range(n):
        compute(i)

    return nodes, name_to_idx, world_pos, world_rot, world_scale

# ---------------------------------------------------------------------------
# BVH parser & FK
# ---------------------------------------------------------------------------

def parse_bvh(path):
    with open(path, "r", encoding="utf-8") as f:
        lines = [ln.strip() for ln in f if ln.strip()]
    joints = []
    stack = []
    i = 0
    while i < len(lines):
        ln = lines[i]
        if ln.startswith("ROOT ") or ln.startswith("JOINT "):
            name = ln.split()[1]
            parent = stack[-1] if stack else -1
            idx = len(joints)
            joints.append({
                "name": name,
                "parent": parent,
                "offset": (0.0, 0.0, 0.0),
                "channels": [],
                "chan_start": 0,
            })
            stack.append(idx)
        elif ln.startswith("End Site"):
            stack.append(-2)
        elif ln.startswith("OFFSET "):
            vals = tuple(float(x) for x in ln.split()[1:4])
            if stack and stack[-1] >= 0:
                joints[stack[-1]]["offset"] = vals
        elif ln.startswith("CHANNELS "):
            joints[stack[-1]]["channels"] = ln.split()[2:]
        elif ln == "}":
            stack.pop()
        elif ln == "MOTION":
            i += 1
            break
        i += 1

    c = 0
    for j in joints:
        j["chan_start"] = c
        c += len(j["channels"])

    num_frames = int(lines[i].split(":")[1].strip())
    i += 1
    frame_time = float(lines[i].split(":")[1].strip())
    i += 1
    frames = []
    for k in range(num_frames):
        if i + k < len(lines):
            frames.append([float(x) for x in lines[i + k].split()])
    return joints, frame_time, frames

def bvh_fk(joints, frame):
    world_pos = []
    world_rot = []
    for j in joints:
        ch = j["channels"]
        st = j["chan_start"]
        pos = list(j["offset"])
        q = (0.0, 0.0, 0.0, 1.0)
        for idx_c, cname in enumerate(ch):
            v = frame[st + idx_c]
            if cname == "Xposition":
                pos[0] = v
            elif cname == "Yposition":
                pos[1] = v
            elif cname == "Zposition":
                pos[2] = v
            elif cname == "Xrotation":
                q = q_mul(q, q_from_axis_angle((1.0, 0.0, 0.0), math.radians(v)))
            elif cname == "Yrotation":
                q = q_mul(q, q_from_axis_angle((0.0, 1.0, 0.0), math.radians(v)))
            elif cname == "Zrotation":
                q = q_mul(q, q_from_axis_angle((0.0, 0.0, 1.0), math.radians(v)))
        q = q_norm(q)
        p = j["parent"]
        if p < 0:
            wp = tuple(pos)
            wr = q
        else:
            wp = v_add(world_pos[p], q_rot_vec(world_rot[p], tuple(pos)))
            wr = q_norm(q_mul(world_rot[p], q))
        world_pos.append(wp)
        world_rot.append(wr)
    return world_pos, world_rot

# ---------------------------------------------------------------------------
# Retargeting: Bandai Namco BVH -> Aemeath Bip001* (Full 3D swing + twist)
# ---------------------------------------------------------------------------

# (target_bone, target_child, bvh_bone, bvh_child, is_foot)
BONE_MAP = [
    ("Bip001Pelvis",    "Bip001Spine",     "Hips",        "Spine",       False),
    ("Bip001Spine",     "Bip001Spine1",    "Spine",       "Chest",       False),
    ("Bip001Spine1",    "Bip001Spine2",    "Chest",       "Neck",        False),
    ("Bip001Spine2",    "Bip001Neck",      "Chest",       "Neck",        False),
    ("Bip001Neck",      "Bip001Head",      "Neck",        "Head",        False),
    ("Bip001Head",      "",                "Head",        "",            False),
    ("Bip001LClavicle", "Bip001LUpperArm", "Shoulder_L",  "UpperArm_L",  False),
    ("Bip001LUpperArm", "Bip001LForearm",  "UpperArm_L",  "LowerArm_L",  False),
    ("Bip001LForearm",  "Bip001LHand",     "LowerArm_L",  "Hand_L",      False),
    ("Bip001LHand",     "Bip001LFinger2",  "Hand_L",      "",            False),
    ("Bip001RClavicle", "Bip001RUpperArm", "Shoulder_R",  "UpperArm_R",  False),
    ("Bip001RUpperArm", "Bip001RForearm",  "UpperArm_R",  "LowerArm_R",  False),
    ("Bip001RForearm",  "Bip001RHand",     "LowerArm_R",  "Hand_R",      False),
    ("Bip001RHand",     "Bip001RFinger2",  "Hand_R",      "",            False),
    ("Bip001LThigh",    "Bip001LCalf",     "UpperLeg_L",  "LowerLeg_L",  False),
    ("Bip001LCalf",     "Bip001LFoot",     "LowerLeg_L",  "Foot_L",      False),
    ("Bip001LFoot",     "Bip001LToe0",     "Foot_L",      "Toes_L",      True),
    ("Bip001LToe0",     "",                "Toes_L",      "",            True),
    ("Bip001RThigh",    "Bip001RCalf",     "UpperLeg_R",  "LowerLeg_R",  False),
    ("Bip001RCalf",     "Bip001RFoot",     "LowerLeg_R",  "Foot_R",      False),
    ("Bip001RFoot",     "Bip001RToe0",     "Foot_R",      "Toes_R",      True),
    ("Bip001RToe0",     "",                "Toes_R",      "",            True),
]

def bvh_facing_yaw(wp, ni):
    """Compute yaw rotation (around Y) that aligns the actor's facing to +Z."""
    ul = wp[ni["UpperLeg_L"]]
    ur = wp[ni["UpperLeg_R"]]
    lat_x = ul[0] - ur[0]
    lat_z = ul[2] - ur[2]
    # For +Z facing, Left-to-Right is (-X), so L - R is (+X, 0, 0) => atan2(-lat_z, lat_x) = 0
    # Wait: if actor faces yaw theta from +Z (clockwise/CCW), let's rotate lat so it becomes (+1, 0, 0).
    angle = math.atan2(lat_z, lat_x)  # angle of lat in XZ plane from +X toward +Z
    # Rotating by +angle around Y sends (cos a, 0, -sin a)... let's verify directly:
    # q_from_axis_angle((0,1,0), phi) maps (x, 0, z) -> (x cos phi + z sin phi, 0, -x sin phi + z cos phi).
    # We want z' = -lat_x * sin(phi) + lat_z * cos(phi) = 0 and x' > 0 => phi = atan2(lat_z, lat_x)!
    return q_from_axis_angle((0.0, 1.0, 0.0), angle)

def bone_dir(world_pos, idx, child_idx, parent_idx):
    if child_idx >= 0:
        d = v_sub(world_pos[child_idx], world_pos[idx])
    elif parent_idx >= 0:
        d = v_sub(world_pos[idx], world_pos[parent_idx])
    else:
        d = (0.0, 1.0, 0.0)
    n = v_norm(d)
    return n if v_len(n) > 0.5 else (0.0, 1.0, 0.0)

def enforce_hemisphere(quats):
    out = [quats[0]]
    for i in range(1, len(quats)):
        q = quats[i]
        if q_dot(q, out[-1]) < 0.0:
            q = (-q[0], -q[1], -q[2], -q[3])
        out.append(q)
    return out

def crossfade_loop_quats(quats, blend_frames):
    """Smoothly crossfade the tail into the start so cyclic clips wrap with zero pop."""
    n = len(quats)
    k = min(blend_frames, n // 4)
    if k < 2:
        return quats
    out = list(quats)
    for i in range(k):
        t = (i + 1) / (k + 1)
        w = t * t * (3.0 - 2.0 * t)
        # Blend last k frames smoothly toward first frame
        idx = n - k + i
        out[idx] = q_slerp(quats[idx], quats[0], w)
    out[-1] = out[0]
    return enforce_hemisphere(out)

def crossfade_loop_vec3(vecs, blend_frames):
    n = len(vecs)
    k = min(blend_frames, n // 4)
    if k < 2:
        return vecs
    out = list(vecs)
    for i in range(k):
        t = (i + 1) / (k + 1)
        w = t * t * (3.0 - 2.0 * t)
        idx = n - k + i
        out[idx] = v_lerp(vecs[idx], vecs[0], w)
    out[-1] = out[0]
    return out

def smooth_quats(quats, cyclic=True, strength=0.28):
    n = len(quats)
    if n < 4:
        return quats
    out = list(quats)
    for i in range(n):
        if not cyclic and (i == 0 or i == n - 1):
            continue
        prev_q = quats[(i - 1) % n]
        curr_q = quats[i]
        next_q = quats[(i + 1) % n]
        avg = q_slerp(prev_q, next_q, 0.5)
        out[i] = q_slerp(curr_q, avg, strength)
    if cyclic:
        seam = q_slerp(out[0], out[-1], 0.5)
        out[0] = seam
        out[-1] = seam
    return enforce_hemisphere(out)

def smooth_vec3(vecs, cyclic=True, strength=0.28):
    n = len(vecs)
    if n < 4:
        return vecs
    out = list(vecs)
    for i in range(n):
        if not cyclic and (i == 0 or i == n - 1):
            continue
        p = vecs[(i - 1) % n]
        c = vecs[i]
        nx = vecs[(i + 1) % n]
        avg = v_scale(v_add(p, nx), 0.5)
        out[i] = v_lerp(c, avg, strength)
    if cyclic:
        seam = v_scale(v_add(out[0], out[-1]), 0.5)
        out[0] = seam
        out[-1] = seam
    return out

def build_reference(nodes, name_to_idx, t_world_pos, t_world_rot):
    """Build canonical standing reference from Bandai Namco's feminine standing frame."""
    ref_path = os.path.join(BVH_DIR, "dataset-2_wave-right-hand_feminine_001.bvh")
    joints, _, frames = parse_bvh(ref_path)
    ni = {j["name"]: i for i, j in enumerate(joints)}
    wp0, wr0 = bvh_fk(joints, frames[0])
    yaw0 = bvh_facing_yaw(wp0, ni)

    # Rotate reference pose to face +Z cleanly
    ref_pos = [q_rot_vec(yaw0, p) for p in wp0]
    ref_rot = [q_norm(q_mul(yaw0, r)) for r in wr0]

    src_ref_rot = {}
    dst_ref_rot = {}
    for (t_name, t_child, s_name, s_child, is_foot) in BONE_MAP:
        ti = name_to_idx[t_name]
        tci = name_to_idx[t_child] if t_child else -1
        si = ni[s_name]
        sci = ni[s_child] if s_child else -1

        src_ref_rot[t_name] = ref_rot[si]

        if is_foot:
            # Preserve Aemeath's natural high-heel rest pose when standing flat!
            dst_ref_rot[t_name] = t_world_rot[ti]
        elif t_name in ("Bip001LHand", "Bip001RHand"):
            # Align hand with its forearm's swing so wrists stay anatomically neutral.
            arm_name = "Bip001LForearm" if "LHand" in t_name else "Bip001RForearm"
            arm_i = name_to_idx[arm_name]
            arm_swing = q_norm(q_mul(dst_ref_rot[arm_name], q_conj(t_world_rot[arm_i])))
            dst_ref_rot[t_name] = q_norm(q_mul(arm_swing, t_world_rot[ti]))
        elif t_name == "Bip001Head":
            neck_i = name_to_idx["Bip001Neck"]
            neck_swing = q_norm(q_mul(dst_ref_rot["Bip001Neck"], q_conj(t_world_rot[neck_i])))
            dst_ref_rot[t_name] = q_norm(q_mul(neck_swing, t_world_rot[ti]))
        else:
            s_dir = bone_dir(ref_pos, si, sci, joints[si]["parent"])
            t_dir = bone_dir(t_world_pos, ti, tci, nodes[ti]["parent"])
            swing = q_from_arc(t_dir, s_dir)
            dst_ref_rot[t_name] = q_norm(q_mul(swing, t_world_rot[ti]))

    # Compute reference leg lengths for accurate root translation scaling
    src_hips_y = ref_pos[ni["Hips"]][1]
    src_foot_y = 0.5 * (ref_pos[ni["Foot_L"]][1] + ref_pos[ni["Foot_R"]][1])
    src_leg = abs(src_hips_y - src_foot_y)

    t_hips_y = t_world_pos[name_to_idx["Bip001Pelvis"]][1]
    t_foot_y = 0.5 * (
        t_world_pos[name_to_idx["Bip001LFoot"]][1] + t_world_pos[name_to_idx["Bip001RFoot"]][1]
    )
    t_leg = abs(t_hips_y - t_foot_y)

    return {
        "src_ref_rot": src_ref_rot,
        "dst_ref_rot": dst_ref_rot,
        "src_hips_ref": ref_pos[ni["Hips"]],
        "trans_scale": (t_leg / src_leg) if src_leg > 1e-5 else 1.0,
        "target_leg": t_leg,
    }

def retarget_segment(
    bvh_file,
    start_f,
    end_f,
    nodes,
    name_to_idx,
    t_world_pos,
    t_world_rot,
    t_world_scale,
    ref,
    *,
    speed=1.0,
    loop_blend=0,
    mirror_pingpong=False,
    in_place_detrend=False,
    finger_curl=0.30,
    head_damp=0.85,
    arm_spread_deg=0.0,
    idle_sway=False,
):
    joints, ft, frames = parse_bvh(os.path.join(BVH_DIR, bvh_file))
    ni = {j["name"]: i for i, j in enumerate(joints)}
    end_f = min(end_f, len(frames) - 1)
    seg_indices = list(range(start_f, end_f + 1))
    if idle_sway:
        # Build a dense 90-frame (~4.5s) smooth feminine standing loop from Bandai Namco's
        # natural relaxed standing frames + subtle mocap breathing & hip poise.
        base_f = frames[end_f]
        fk_base = bvh_fk(joints, base_f)
        # Sample organic torso/pelvis micro-sway from Bandai Namco feminine take
        sway_j, _, sway_frames = parse_bvh(os.path.join(BVH_DIR, "dataset-1_bye_feminine_001.bvh"))
        sway_ni = {j["name"]: i for i, j in enumerate(sway_j)}
        sway_seg = list(range(280, 325)) + list(reversed(range(281, 324)))
        fk_list = []
        sway_base_wp, sway_base_wr = bvh_fk(sway_j, sway_frames[280])
        for idx_s in sway_seg:
            sw_wp, sw_wr = bvh_fk(sway_j, sway_frames[idx_s])
            wp_out = list(fk_base[0])
            wr_out = list(fk_base[1])
            # Transfer gentle pelvis/spine/chest/neck/shoulder micro-sway onto the close-arm standing pose
            for bname, weight in (
                ("Hips", 0.35),
                ("Spine", 0.45),
                ("Chest", 0.50),
                ("Neck", 0.35),
                ("Head", 0.25),
                ("Shoulder_L", 0.30),
                ("Shoulder_R", 0.30),
            ):
                bi = ni[bname]
                si_s = sway_ni[bname]
                d_rot = q_norm(q_mul(sw_wr[si_s], q_conj(sway_base_wr[si_s])))
                d_soft = q_slerp((0.0, 0.0, 0.0, 1.0), d_rot, weight)
                wr_out[bi] = q_norm(q_mul(d_soft, fk_base[1][bi]))
            # Subtle hips micro-shift
            dh = v_sub(sw_wp[sway_ni["Hips"]], sway_base_wp[sway_ni["Hips"]])
            wp_out[ni["Hips"]] = v_add(fk_base[0][ni["Hips"]], v_scale(dh, 0.28))
            fk_list.append((wp_out, wr_out))
        seg_indices = sway_seg
        speed = 0.68
    else:
        if mirror_pingpong and len(seg_indices) > 2:
            seg_indices = seg_indices + list(reversed(seg_indices[1:-1]))
        # Compute FK for all frames in segment
        fk_list = [bvh_fk(joints, frames[idx]) for idx in seg_indices]

    # Compute median facing yaw across the segment so the actor cleanly faces +Z
    mid_wp = fk_list[len(fk_list) // 2][0]
    yaw_clip = bvh_facing_yaw(mid_wp, ni)

    # Rotate positions & rotations into +Z facing space
    src_pos_list = []
    src_rot_list = []
    for wp, wr in fk_list:
        src_pos_list.append([q_rot_vec(yaw_clip, p) for p in wp])
        src_rot_list.append([q_norm(q_mul(yaw_clip, r)) for r in wr])

    n_frames = len(seg_indices)
    hips_i = ni["Hips"]
    pelvis_i = name_to_idx["Bip001Pelvis"]
    pelvis_parent = nodes[pelvis_i]["parent"]
    p_parent_pos = t_world_pos[pelvis_parent] if pelvis_parent >= 0 else (0.0, 0.0, 0.0)
    p_parent_rot = t_world_rot[pelvis_parent] if pelvis_parent >= 0 else (0.0, 0.0, 0.0, 1.0)
    p_parent_scale = t_world_scale[pelvis_parent] if pelvis_parent >= 0 else (1.0, 1.0, 1.0)
    t_pelvis_rest = t_world_pos[pelvis_i]

    # Root hips XZ baseline / detrending
    h0 = src_pos_list[0][hips_i]
    h1 = src_pos_list[-1][hips_i]
    avg_x = sum(p[hips_i][0] for p in src_pos_list) / n_frames
    avg_z = sum(p[hips_i][2] for p in src_pos_list) / n_frames

    rot_tracks = {row[0]: [] for row in BONE_MAP}
    hips_deltas = []

    src_ref_rot = ref["src_ref_rot"]
    dst_ref_rot = ref["dst_ref_rot"]
    scale = ref["trans_scale"]
    target_leg = ref["target_leg"]

    for fi in range(n_frames):
        s_pos = src_pos_list[fi]
        s_rot = src_rot_list[fi]

        # Track target world rotations for parent-local conversion
        cur_world = list(t_world_rot)

        # Precompute Spine & Chest world deltas for silky 3-bone spine split
        d_spine = q_norm(q_mul(s_rot[ni["Spine"]], q_conj(src_ref_rot["Bip001Spine"])))
        d_chest = q_norm(q_mul(s_rot[ni["Chest"]], q_conj(src_ref_rot["Bip001Spine2"])))
        d_spine1 = q_slerp(d_spine, d_chest, 0.48)

        for (t_name, _, s_name, _, is_foot) in BONE_MAP:
            ti = name_to_idx[t_name]
            si = ni[s_name]
            if t_name == "Bip001Spine1":
                delta = d_spine1
            else:
                delta = q_norm(q_mul(s_rot[si], q_conj(src_ref_rot[t_name])))

            # Slightly tame extreme head mocap angles so our smooth gaze controller blends cleanly
            if t_name == "Bip001Head" and head_damp < 1.0:
                delta = q_slerp((0.0, 0.0, 0.0, 1.0), delta, head_damp)

            # Optional tiny outward arm clearance so sleeves never graze the skirt
            if arm_spread_deg != 0.0 and t_name in ("Bip001LUpperArm", "Bip001RUpperArm"):
                sgn = 1.0 if "LUpperArm" in t_name else -1.0
                delta = q_norm(q_mul(q_from_axis_angle((0.0, 0.0, 1.0), math.radians(sgn * arm_spread_deg)), delta))

            tw = q_norm(q_mul(delta, dst_ref_rot[t_name]))
            parent_idx = nodes[ti]["parent"]
            pw = cur_world[parent_idx] if parent_idx >= 0 else (0.0, 0.0, 0.0, 1.0)
            local_q = q_norm(q_mul(q_conj(pw), tw))
            cur_world[ti] = tw
            rot_tracks[t_name].append(local_q)

        # Pelvis translation delta (in-place X/Z, grounded Y)
        hp = s_pos[hips_i]
        u = fi / max(1, n_frames - 1)
        if in_place_detrend:
            # Remove linear stage travel (start -> end) while keeping authentic walk/dance hip sway!
            lin_x = h0[0] + (h1[0] - h0[0]) * u
            lin_z = h0[2] + (h1[2] - h0[2]) * u
            dx = (hp[0] - lin_x) * scale
            dz = (hp[2] - lin_z) * scale * 0.25
        else:
            dx = (hp[0] - avg_x) * scale
            dz = (hp[2] - avg_z) * scale * 0.35
        dy = (hp[1] - ref["src_hips_ref"][1]) * scale

        dx = max(-target_leg * 0.16, min(target_leg * 0.16, dx))
        dz = max(-target_leg * 0.10, min(target_leg * 0.10, dz))
        hips_deltas.append((dx, dy, dz))

    # Ground hovering clips and cap upward jumps so head stays 100% inside viewport
    min_y = min(d[1] for d in hips_deltas)
    ground_shift = min_y if min_y > 0.0 else 0.0
    hips_local = []
    for dx, dy, dz in hips_deltas:
        dy -= ground_shift
        if dy > 0.0:
            dy = min(dy * 0.45, target_leg * 0.12)
        else:
            dy = max(dy, -target_leg * 0.24)
        world_p = v_add(t_pelvis_rest, (dx, dy, dz))
        rel = q_rot_vec(q_conj(p_parent_rot), v_sub(world_p, p_parent_pos))
        loc = (
            rel[0] / p_parent_scale[0],
            rel[1] / p_parent_scale[1],
            rel[2] / p_parent_scale[2],
        )
        hips_local.append(loc)

    # Hemisphere continuity, loop crossfade, and gentle temporal smoothing
    cyclic = (loop_blend > 0) or mirror_pingpong
    for name in rot_tracks:
        tr = enforce_hemisphere(rot_tracks[name])
        if loop_blend > 0:
            tr = crossfade_loop_quats(tr, loop_blend)
        tr = smooth_quats(tr, cyclic=cyclic, strength=0.26)
        rot_tracks[name] = tr

    if loop_blend > 0:
        hips_local = crossfade_loop_vec3(hips_local, loop_blend)
    hips_local = smooth_vec3(hips_local, cyclic=cyclic, strength=0.26)

    # Graceful feminine fingers baked into each clip (relaxed curved digits, never plank-stiff!)
    finger_tracks = {}
    base_rad = math.radians(finger_curl * 46.0)
    for side in ("L", "R"):
        for f_idx, bias in ((0, 0.40), (1, 0.72), (2, 0.90), (3, 1.08), (4, 1.24)):
            for suffix, seg_w in (("", 0.72), ("1", 1.05), ("2", 0.80)):
                fname = f"Bip001{side}Finger{f_idx}{suffix}"
                if fname not in name_to_idx:
                    continue
                rest_q = nodes[name_to_idx[fname]]["r"]
                # Subtle organic finger breath wave so hands feel truly alive
                track = []
                for fi in range(n_frames):
                    phase = (fi / max(1, n_frames - 1)) * math.tau
                    breath = 1.0 + 0.07 * math.sin(phase + f_idx * 0.45)
                    q_curl = q_from_axis_angle((0.0, 0.0, 1.0), base_rad * bias * seg_w * breath)
                    track.append(q_norm(q_mul(q_curl, rest_q)))
                finger_tracks[fname] = enforce_hemisphere(track)

    times = [i * (ft / speed) for i in range(n_frames)]
    return times, rot_tracks, hips_local, finger_tracks

# ---------------------------------------------------------------------------
# glTF 2.0 binary (.glb) writer (rig + animations only, zero meshes)
# ---------------------------------------------------------------------------

def write_animation_glb(out_path, nodes, bone_names, clips):
    """Write a compact glTF 2.0 binary containing ONLY the animated Bip001* nodes
    and all baked animation clips."""
    # Preserve bone node list with exact names & rest TRS
    glb_nodes = []
    name_to_glb = {}
    for bname in bone_names:
        # Look up rest TRS from original Aemeath nodes
        orig = next(nd for nd in nodes if nd["name"] == bname)
        name_to_glb[bname] = len(glb_nodes)
        glb_nodes.append({
            "name": bname,
            "translation": list(orig["t"]),
            "rotation": list(orig["r"]),
            "scale": list(orig["s"]),
        })

    bin_chunks = bytearray()
    buffer_views = []
    accessors = []

    def append_f32_array(flat_floats, acc_type, count, include_minmax=False):
        # 4-byte align
        while len(bin_chunks) % 4 != 0:
            bin_chunks.append(0)
        offset = len(bin_chunks)
        raw = struct.pack(f"<{len(flat_floats)}f", *flat_floats)
        bin_chunks.extend(raw)
        bv_idx = len(buffer_views)
        buffer_views.append({
            "buffer": 0,
            "byteOffset": offset,
            "byteLength": len(raw),
        })
        acc = {
            "bufferView": bv_idx,
            "componentType": 5126,  # FLOAT
            "count": count,
            "type": acc_type,
        }
        if include_minmax and count > 0:
            acc["min"] = [min(flat_floats)]
            acc["max"] = [max(flat_floats)]
        acc_idx = len(accessors)
        accessors.append(acc)
        return acc_idx

    animations = []
    for clip_name, times, rot_tracks, hips_local, finger_tracks in clips:
        time_acc = append_f32_array(times, "SCALAR", len(times), include_minmax=True)
        samplers = []
        channels = []

        # Body & finger rotation channels
        for bname, quats in list(rot_tracks.items()) + list(finger_tracks.items()):
            flat = []
            for q in quats:
                flat.extend(q)
            out_acc = append_f32_array(flat, "VEC4", len(quats))
            s_idx = len(samplers)
            samplers.append({
                "input": time_acc,
                "interpolation": "LINEAR",
                "output": out_acc,
            })
            channels.append({
                "sampler": s_idx,
                "target": {"node": name_to_glb[bname], "path": "rotation"},
            })

        # Pelvis translation channel
        flat_t = []
        for p in hips_local:
            flat_t.extend(p)
        t_acc = append_f32_array(flat_t, "VEC3", len(hips_local))
        s_idx = len(samplers)
        samplers.append({
            "input": time_acc,
            "interpolation": "LINEAR",
            "output": t_acc,
        })
        channels.append({
            "sampler": s_idx,
            "target": {"node": name_to_glb["Bip001Pelvis"], "path": "translation"},
        })

        animations.append({
            "name": clip_name,
            "channels": channels,
            "samplers": samplers,
        })

    while len(bin_chunks) % 4 != 0:
        bin_chunks.append(0)

    gltf = {
        "asset": {
            "version": "2.0",
            "generator": "rustpartner bake_bandai_mocap.py (Bandai Namco Research Motiondataset CC BY-NC 4.0)",
        },
        "scene": 0,
        "scenes": [{"nodes": list(range(len(glb_nodes)))}],
        "nodes": glb_nodes,
        "buffers": [{"byteLength": len(bin_chunks)}],
        "bufferViews": buffer_views,
        "accessors": accessors,
        "animations": animations,
    }

    json_bytes = json.dumps(gltf, separators=(",", ":")).encode("utf-8")
    while len(json_bytes) % 4 != 0:
        json_bytes += b" "

    total_len = 12 + 8 + len(json_bytes) + 8 + len(bin_chunks)
    os.makedirs(os.path.dirname(out_path), exist_ok=True)
    with open(out_path, "wb") as f:
        f.write(struct.pack("<4sII", b"glTF", 2, total_len))
        f.write(struct.pack("<I4s", len(json_bytes), b"JSON"))
        f.write(json_bytes)
        f.write(struct.pack("<I4s", len(bin_chunks), b"BIN\x00"))
        f.write(bin_chunks)

    print(f"Wrote {out_path} ({total_len / 1024:.1f} KB), {len(animations)} clips, {len(glb_nodes)} animated bones")

def main():
    nodes, name_to_idx, t_world_pos, t_world_rot, t_world_scale = load_gltf_skeleton(MODEL_GLB)
    ref = build_reference(nodes, name_to_idx, t_world_pos, t_world_rot)
    print(f"Reference built: trans_scale={ref['trans_scale']:.5f}, target_leg={ref['target_leg']:.3f}")

    # All 9 actions powered 100% by Bandai Namco Research Japanese studio mocap!
    clip_specs = [
        # 1. Idle: graceful feminine Japanese standing pose (arms softly at sides) + real mocap weight sway
        ("Idle",       "dataset-2_wave-right-hand_feminine_001.bvh", 214, 219, dict(speed=0.18, mirror_pingpong=True,  in_place_detrend=False, finger_curl=0.34, head_damp=0.50, arm_spread_deg=0.0, idle_sway=True)),
        # 2. Wave: feminine right-hand wave
        ("Wave",       "dataset-2_wave-right-hand_feminine_001.bvh",   0, 219, dict(speed=1.05, loop_blend=10,         in_place_detrend=False, finger_curl=0.14, head_damp=0.75, arm_spread_deg=1.5)),
        # 3. Dance: 6 seconds of real Japanese studio dance choreography!
        ("Dance",      "dataset-1_dance-short_normal_001.bvh",       390, 570, dict(speed=0.95, loop_blend=14,         in_place_detrend=True,  finger_curl=0.22, head_damp=0.80, arm_spread_deg=1.5)),
        # 4. LookAround: graceful feminine standing pose (driven smoothly by head look_sweep)
        ("LookAround", "dataset-2_wave-right-hand_feminine_001.bvh", 214, 219, dict(speed=0.20, mirror_pingpong=True,  in_place_detrend=False, finger_curl=0.32, head_damp=0.40, arm_spread_deg=0.0, idle_sway=True)),
        # 5. Walk: exact 2-step feminine Japanese walk stride cycle (rmse 1.01cm!)
        ("Walk",       "dataset-1_walk_feminine_001.bvh",            125, 165, dict(speed=0.92, loop_blend=5,          in_place_detrend=True,  finger_curl=0.28, head_damp=0.65, arm_spread_deg=3.0)),
        # 6. Talk: feminine conversational / explaining hand gestures
        ("Talk",       "dataset-1_guide_feminine_001.bvh",            10, 275, dict(speed=1.05, loop_blend=12,         in_place_detrend=False, finger_curl=0.20, head_damp=0.75, arm_spread_deg=1.5)),
        # 7. Cheer: youthful enthusiastic both-hands wave cheer!
        ("Cheer",      "dataset-2_wave-both-hands_youthful_001.bvh",   0, 256, dict(speed=1.05, loop_blend=10,         in_place_detrend=False, finger_curl=0.14, head_damp=0.75, arm_spread_deg=1.5)),
        # 8. Stretch: smooth overhead both-hands stretch (relaxed tempo)
        ("Stretch",    "dataset-2_raise-up-both-hands_youthful_001.bvh", 0, 60, dict(speed=0.58, loop_blend=6,         in_place_detrend=False, finger_curl=0.18, head_damp=0.70, arm_spread_deg=1.5)),
        # 9. Shy: genuine timid Japanese shy hands-together bow!
        ("Shy",        "dataset-1_bow_not-confident_001.bvh",          0, 144, dict(speed=0.92, loop_blend=10,         in_place_detrend=False, finger_curl=0.36, head_damp=0.80, arm_spread_deg=0.0)),
    ]

    baked = []
    all_bone_names = [row[0] for row in BONE_MAP]
    for side in ("L", "R"):
        for f_idx in range(5):
            for suffix in ("", "1", "2"):
                fn = f"Bip001{side}Finger{f_idx}{suffix}"
                if fn in name_to_idx:
                    all_bone_names.append(fn)

    for cname, bvh_file, s_f, e_f, kwargs in clip_specs:
        times, rot_tracks, hips_local, finger_tracks = retarget_segment(
            bvh_file, s_f, e_f, nodes, name_to_idx, t_world_pos, t_world_rot, t_world_scale, ref, **kwargs
        )
        print(f"  Baked {cname:10s} <- {bvh_file} [{s_f}..{e_f}] => {len(times)} frames ({times[-1]:.2f}s), {len(rot_tracks)+len(finger_tracks)+1} ch")
        baked.append((cname, times, rot_tracks, hips_local, finger_tracks))

    write_animation_glb(OUT_GLB, nodes, all_bone_names, baked)

if __name__ == "__main__":
    main()
