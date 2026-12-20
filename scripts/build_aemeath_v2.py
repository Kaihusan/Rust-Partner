"""Build `assets/models/aemeath_v2.glb` from `aemeath_idle_hq.glb` in Blender 4.5.

Adds:
1. True 3D facial Shape Keys (glTF Morph Targets):
   - blink_L, blink_R: upper eyelid skin + upper eyelashes smoothly close down over the eye,
     while the eye primitive tucks behind the closed lid (no hollow white eye sockets!).
   - happy_L, happy_R: curved anime (^_^) smiling eyes with upper & lower lashes arching cleanly.
   - wide_eyes: lifted upper lid & brows for Surprise.
   - angry_eyes: V-slanted brows & inner upper lash tension for Angry.
   - sad_eyes: inner brows lifted, outer lids drooping gently for Sad.
2. Nine smooth Bezier-interpolated anime/VTuber animation clips directly authored
   on Aemeath's native armature, including all 30 finger bones and balanced head motion:
   Anime_Idle, Anime_Wave, Anime_Dance, Anime_LookAround, Anime_Walk,
   Anime_Talk, Anime_Cheer, Anime_Stretch, Anime_Shy.
"""

import math
import os
import bpy
from mathutils import Quaternion, Vector

SRC_GLB = r"D:\it\rustpartner\assets\models\aemeath_idle_hq.glb"
DST_GLB = r"D:\it\rustpartner\assets\models\aemeath_v2.glb"


def smoothstep(edge0: float, edge1: float, x: float) -> float:
    if edge1 == edge0:
        return 0.0
    t = max(0.0, min(1.0, (x - edge0) / (edge1 - edge0)))
    return t * t * (3.0 - 2.0 * t)


def build_facial_shape_keys(mesh_obj: bpy.types.Object) -> None:
    mesh = mesh_obj.data
    uv_layer = mesh.uv_layers.active.data

    # Classify vertices belonging to Face (mat 2) and Eye (mat 7) + average glTF UV (u, v).
    face_uv: dict[int, tuple[float, float]] = {}
    eye_verts: set[int] = set()
    for poly in mesh.polygons:
        if poly.material_index == 2:
            for li in poly.loop_indices:
                vi = mesh.loops[li].vertex_index
                uv = uv_layer[li].uv
                face_uv[vi] = (uv.x, 1.0 - uv.y)
        elif poly.material_index == 7:
            for vi in poly.vertices:
                eye_verts.add(vi)

    # Ensure Basis shape key exists.
    if mesh.shape_keys is None:
        mesh_obj.shape_key_add(name="Basis", from_mix=False)

    basis = mesh.shape_keys.key_blocks["Basis"]

    def add_key(name: str):
        sk = mesh_obj.shape_key_add(name=name, from_mix=False)
        sk.value = 0.0
        return sk

    # Geometry constants verified from Blender inspection (cm, Z-up, facing -Y):
    # Eye bounds per side: |X| in [1.47, 4.80], center ~3.10; Y in [-3.01, -1.88]; Z in [138.27, 140.78]
    # Brow: v in [0.68, 0.725], Z in [141.06, 141.58]
    # Upper lashes: v in (0.725, 0.90], Z in [138.77, 140.82]
    # Skin upper lid: v < 0.30, |X| in [1.2, 5.2], Z in [138.77, 141.55]
    # Skin lower lid: v in [0.30, 0.38], |X| in [1.2, 5.2], Z in [137.80, 139.60]

    def eye_x_weight(abs_x: float) -> float:
        # Smooth bell peaking across the middle of the eye (|X| = 3.1), tapering to 0 at corners.
        w_in = smoothstep(1.25, 2.25, abs_x)
        w_out = 1.0 - smoothstep(4.25, 5.45, abs_x)
        return w_in * w_out

    def apply_blink(sk, side_sign: float) -> None:
        """side_sign = +1.0 for Left eye (X > 0), -1.0 for Right eye (X < 0)."""
        z_close = 138.68
        for vi, (u, v) in face_uv.items():
            co = basis.data[vi].co
            if co.x * side_sign <= 0.0 or co.y > -1.3:
                continue
            ax = abs(co.x)
            wx = eye_x_weight(ax)
            if wx <= 1e-4:
                continue

            # Upper eyelashes & crease (v in 0.725..0.95, Z >= 138.70)
            if 0.725 < v <= 0.95 and 138.70 <= co.z <= 140.95:
                # Target Z curves gently downward in the center for a natural closed-lash arc.
                target_z = z_close - 0.14 * wx
                dz = (target_z - co.z) * (0.35 + 0.65 * wx)
                # Slightly forward so the upper lashes cleanly overlap the eye socket.
                dy = -0.14 * wx
                sk.data[vi].co = Vector((co.x, co.y + dy, co.z + dz))
            # Upper eyelid skin (v < 0.30, Z in [138.70, 141.45])
            elif v < 0.305 and 138.70 <= co.z <= 141.45:
                # Full downward pull at the lid rim, smoothly fading up toward the brow.
                wz = 1.0 - smoothstep(139.95, 141.40, co.z)
                target_z = z_close - 0.10 * wx
                pull = max(0.0, co.z - target_z)
                dz = -pull * wx * (0.28 + 0.72 * wz)
                dy = -0.10 * wx * wz
                sk.data[vi].co = Vector((co.x, co.y + dy, co.z + dz))

        # Tuck the eye primitive cleanly behind the closing lid so zero sclera pokes out.
        for vi in eye_verts:
            co = basis.data[vi].co
            if co.x * side_sign <= 0.0:
                continue
            new_z = z_close + (co.z - z_close) * 0.12
            new_y = co.y + 0.58
            sk.data[vi].co = Vector((co.x, new_y, new_z))

    def apply_happy(sk, side_sign: float) -> None:
        """Cute curved (^_^) anime smiling eye."""
        z_mid = 139.25
        for vi, (u, v) in face_uv.items():
            co = basis.data[vi].co
            if co.x * side_sign <= 0.0 or co.y > -1.3:
                continue
            ax = abs(co.x)
            wx = eye_x_weight(ax)
            if wx <= 1e-4:
                continue

            # Arching crescent: higher in the middle, dipping softly at both corners.
            arch_z = z_mid + 0.42 * wx - 0.22 * (1.0 - wx)
            if 0.725 < v <= 0.95 and 138.70 <= co.z <= 140.95:
                dz = (arch_z - co.z) * (0.45 + 0.55 * wx)
                dy = -0.16 * wx
                sk.data[vi].co = Vector((co.x, co.y + dy, co.z + dz))
            elif v < 0.305 and 138.70 <= co.z <= 141.45:
                wz = 1.0 - smoothstep(140.10, 141.40, co.z)
                dz = (arch_z - co.z) * wx * wz * 0.85
                dy = -0.10 * wx * wz
                sk.data[vi].co = Vector((co.x, co.y + dy, co.z + dz))
            elif 0.30 <= v <= 0.42 and 137.40 <= co.z <= 139.50:
                # Lower cheek/lid pushes upward slightly with the happy squint.
                dz = 0.48 * wx
                dy = -0.08 * wx
                sk.data[vi].co = Vector((co.x, co.y + dy, co.z + dz))

        for vi in eye_verts:
            co = basis.data[vi].co
            if co.x * side_sign <= 0.0:
                continue
            new_z = z_mid + (co.z - z_mid) * 0.10
            new_y = co.y + 0.58
            sk.data[vi].co = Vector((co.x, new_y, new_z))

    def apply_wide(sk) -> None:
        for vi, (u, v) in face_uv.items():
            co = basis.data[vi].co
            if co.y > -1.3:
                continue
            ax = abs(co.x)
            wx = eye_x_weight(ax)
            if wx <= 1e-4:
                continue
            if 0.68 <= v <= 0.725:  # brows
                sk.data[vi].co = Vector((co.x, co.y, co.z + 0.42 * (0.5 + 0.5 * wx)))
            elif 0.725 < v <= 0.85 and co.z >= 139.3:  # upper lashes
                sk.data[vi].co = Vector((co.x, co.y, co.z + 0.24 * wx))
            elif v < 0.305 and 139.2 <= co.z <= 141.6:
                wz = smoothstep(139.0, 140.6, co.z)
                sk.data[vi].co = Vector((co.x, co.y, co.z + 0.24 * wx * wz))

    def apply_angry(sk) -> None:
        for vi, (u, v) in face_uv.items():
            co = basis.data[vi].co
            if co.y > -1.3:
                continue
            ax = abs(co.x)
            if not (1.1 <= ax <= 5.4):
                continue
            # t = 0 near nose bridge (inner), t = 1 at outer corner
            t = max(0.0, min(1.0, (ax - 1.35) / 3.45))
            if 0.68 <= v <= 0.725:  # V-slanted brows
                dz = (-0.52) * (1.0 - t) + 0.22 * t
                sk.data[vi].co = Vector((co.x, co.y - 0.04, co.z + dz))
            elif 0.725 < v <= 0.86 and co.z >= 139.3:
                dz = (-0.34) * (1.0 - t) + 0.10 * t
                sk.data[vi].co = Vector((co.x, co.y, co.z + dz))
            elif v < 0.305 and 139.2 <= co.z <= 141.5:
                dz = (-0.30) * (1.0 - t) + 0.06 * t
                sk.data[vi].co = Vector((co.x, co.y, co.z + dz))

    def apply_sad(sk) -> None:
        for vi, (u, v) in face_uv.items():
            co = basis.data[vi].co
            if co.y > -1.3:
                continue
            ax = abs(co.x)
            if not (1.1 <= ax <= 5.4):
                continue
            t = max(0.0, min(1.0, (ax - 1.35) / 3.45))
            if 0.68 <= v <= 0.725:  # Puppy-dog brows (inner up, outer down)
                dz = 0.44 * (1.0 - t) - 0.30 * t
                sk.data[vi].co = Vector((co.x, co.y, co.z + dz))
            elif 0.725 < v <= 0.86 and co.z >= 139.3:
                dz = 0.14 * (1.0 - t) - 0.28 * t
                sk.data[vi].co = Vector((co.x, co.y, co.z + dz))
            elif v < 0.305 and 139.2 <= co.z <= 141.5:
                dz = 0.12 * (1.0 - t) - 0.24 * t
                sk.data[vi].co = Vector((co.x, co.y, co.z + dz))

    apply_blink(add_key("blink_L"), +1.0)
    apply_blink(add_key("blink_R"), -1.0)
    apply_happy(add_key("happy_L"), +1.0)
    apply_happy(add_key("happy_R"), -1.0)
    apply_wide(add_key("wide_eyes"))
    apply_angry(add_key("angry_eyes"))
    apply_sad(add_key("sad_eyes"))
    print("Created 7 facial shape keys:", [k.name for k in mesh.shape_keys.key_blocks[1:]])


class RigPoser:
    """Helper that applies world-space axis rotations and finger curls cleanly
    on Aemeath's native Blender armature, then inserts smooth Bezier keyframes."""

    # World axes in Blender (Z-up, facing -Y) mapped to semantic character axes:
    # pitch (X): + tilts forward / swings leg back / bends elbow back; - lifts arm/leg forward
    # yaw   (Z): + turns character's head/body toward character's left (viewer's right)
    # roll  (Y): + tilts/abducts around forward-back axis
    WORLD_X = Vector((1.0, 0.0, 0.0))
    WORLD_Y = Vector((0.0, 1.0, 0.0))
    WORLD_Z = Vector((0.0, 0.0, 1.0))

    def __init__(self, arm_obj: bpy.types.Object):
        self.arm = arm_obj
        self.inv_rest: dict[str, any] = {}
        for b in arm_obj.data.bones:
            self.inv_rest[b.name] = b.matrix_local.to_3x3().inverted()
        # Capture frame 0 base pose from Aemeath_Idle (if any) so we don't lose bind adjustments.
        self.base_rots: dict[str, Quaternion] = {}
        self.base_locs: dict[str, Vector] = {}
        for pb in arm_obj.pose.bones:
            pb.rotation_mode = "QUATERNION"
            self.base_rots[pb.name] = pb.rotation_quaternion.copy()
            self.base_locs[pb.name] = pb.location.copy()

        self.animated_bones: set[str] = set()

    def reset_pose(self) -> None:
        for pb in self.arm.pose.bones:
            pb.rotation_quaternion = self.base_rots[pb.name].copy()
            pb.location = self.base_locs[pb.name].copy()

    def rot_world(self, bone_name: str, world_axis: Vector, angle_rad: float) -> None:
        if abs(angle_rad) < 1e-6:
            return
        pb = self.arm.pose.bones.get(bone_name)
        if pb is None:
            return
        local_axis = (self.inv_rest[bone_name] @ world_axis).normalized()
        q = Quaternion(local_axis, angle_rad)
        pb.rotation_quaternion = (q @ pb.rotation_quaternion).normalized()
        self.animated_bones.add(bone_name)

    def pitch(self, bone: str, deg: float) -> None:
        """Positive pitches forward/down (chin down, arm back); negative lifts forward/up."""
        self.rot_world(bone, self.WORLD_X, math.radians(-deg))

    def yaw(self, bone: str, deg: float) -> None:
        """Positive turns toward viewer's left (character's right)."""
        self.rot_world(bone, self.WORLD_Z, math.radians(-deg))

    def roll(self, bone: str, deg: float) -> None:
        """Roll around forward (-Y) axis. Positive tilts head to viewer's right,
        abducts left arm up, adducts right arm down."""
        self.rot_world(bone, Vector((0.0, -1.0, 0.0)), math.radians(deg))

    def translate_pelvis_z(self, cm: float) -> None:
        pb = self.arm.pose.bones.get("Bip001Pelvis")
        if pb is None:
            return
        local_delta = self.inv_rest["Bip001Pelvis"] @ Vector((0.0, 0.0, cm))
        pb.location = self.base_locs["Bip001Pelvis"] + local_delta
        self.animated_bones.add("Bip001Pelvis")

    def curl_fingers(self, side: str, curl: float, spread: float = 0.0, thumb: float = 0.25) -> None:
        """Curl all 15 finger bones on `side` ('L' or 'R') naturally into the palm.
        `curl` in 0.0 (open graceful) .. 1.0 (soft fist), with pinky slightly more curled
        than index for an organic anime hand silhouette."""
        prefix = f"Bip001{side}Finger"
        # Thumb curls gently inward across palm
        for seg, factor in [("0", 0.45), ("01", 0.55), ("02", 0.45)]:
            pb = self.arm.pose.bones.get(f"{prefix}{seg}")
            if pb:
                q = Quaternion(Vector((0.0, 0.0, 1.0)), math.radians(thumb * 32.0 * factor))
                pb.rotation_quaternion = (q @ pb.rotation_quaternion).normalized()
                self.animated_bones.add(pb.name)

        # Index(1), Middle(2), Ring(3), Pinky(4): cascading curl looks natural & feminine
        finger_bias = [(1, 0.78), (2, 0.95), (3, 1.12), (4, 1.25)]
        for f_idx, bias in finger_bias:
            base_deg = curl * 52.0 * bias
            for seg_suffix, seg_w in [("", 0.75), ("1", 1.10), ("2", 0.85)]:
                name = f"{prefix}{f_idx}{seg_suffix}"
                pb = self.arm.pose.bones.get(name)
                if pb is None:
                    continue
                q_curl = Quaternion(Vector((0.0, 0.0, 1.0)), math.radians(base_deg * seg_w))
                # Optional subtle finger fan/spread at knuckle
                if seg_suffix == "" and abs(spread) > 1e-4:
                    fan = (f_idx - 2.3) * spread * 6.0 * (1.0 if side == "L" else -1.0)
                    q_fan = Quaternion(Vector((1.0, 0.0, 0.0)), math.radians(fan))
                    pb.rotation_quaternion = (q_fan @ q_curl @ pb.rotation_quaternion).normalized()
                else:
                    pb.rotation_quaternion = (q_curl @ pb.rotation_quaternion).normalized()
                self.animated_bones.add(name)

    def set_relaxed_base(self, arm_down_l: float = 19.0, arm_down_r: float = 20.0) -> None:
        """Natural anime standing base that cleanly breaks out of the wide bind A-pose."""
        self.roll("Bip001LClavicle", -3.5)
        self.roll("Bip001RClavicle", 3.5)
        self.roll("Bip001LUpperArm", -arm_down_l)
        self.roll("Bip001RUpperArm", arm_down_r)
        self.pitch("Bip001LUpperArm", -3.0)
        self.pitch("Bip001RUpperArm", -2.0)
        self.yaw("Bip001LUpperArm", -5.0)
        self.yaw("Bip001RUpperArm", 5.0)
        self.pitch("Bip001LForearm", -12.0)
        self.pitch("Bip001RForearm", -10.0)
        self.roll("Bip001LForearm", 3.5)
        self.roll("Bip001RForearm", -3.5)
        self.curl_fingers("L", curl=0.38, spread=0.15, thumb=0.30)
        self.curl_fingers("R", curl=0.34, spread=0.15, thumb=0.28)

    def plant_knees(self, bend_l_deg: float, bend_r_deg: float, hip_drop_cm: float = 0.0) -> None:
        """Bend knees while counter-rotating thighs and ankles so soles stay flat on the floor."""
        for side, bend, sign in [("L", bend_l_deg, 1.0), ("R", bend_r_deg, -1.0)]:
            self.pitch(f"Bip001{side}Thigh", -bend * 0.50)
            self.roll(f"Bip001{side}Thigh", 1.0 * sign)
            self.pitch(f"Bip001{side}Calf", bend)
            self.pitch(f"Bip001{side}Foot", -bend * 0.50)
        if abs(hip_drop_cm) > 1e-4:
            self.translate_pelvis_z(hip_drop_cm)

    def bake_action(self, name: str, frame_count: int, key_step: int, pose_fn) -> bpy.types.Action:
        action = bpy.data.actions.new(name=name)
        self.arm.animation_data_create()
        self.arm.animation_data.action = action
        self.animated_bones.clear()

        # First pass to discover every bone touched by this action
        sample_frames = list(range(0, frame_count, key_step))
        if sample_frames[-1] != frame_count:
            sample_frames.append(frame_count)

        # Pre-pass to gather animated bone set
        for f in sample_frames:
            self.reset_pose()
            pose_fn(f / frame_count)

        # Record keyframes with consistent quaternion hemisphere (shortest arc!)
        prev_quats: dict[str, Quaternion] = {}
        for f in sample_frames:
            self.reset_pose()
            # Ensure exact seamless loop: frame == frame_count uses phase 0.0
            phase = 0.0 if f == frame_count else (f / frame_count)
            pose_fn(phase)
            for bname in self.animated_bones:
                pb = self.arm.pose.bones[bname]
                q = pb.rotation_quaternion
                if bname in prev_quats and q.dot(prev_quats[bname]) < 0.0:
                    q = -q
                    pb.rotation_quaternion = q
                prev_quats[bname] = q.copy()
                pb.keyframe_insert(data_path="rotation_quaternion", frame=f)
                if bname == "Bip001Pelvis":
                    pb.keyframe_insert(data_path="location", frame=f)

        # Smooth all keyframes with AUTO_CLAMPED Bezier handles (zero mechanical pops!)
        for fcurve in action.fcurves:
            for kp in fcurve.keyframe_points:
                kp.interpolation = "BEZIER"
                kp.handle_left_type = "AUTO_CLAMPED"
                kp.handle_right_type = "AUTO_CLAMPED"
            fcurve.update()

        action.use_fake_user = True
        print(f"Baked action {name}: frames=0..{frame_count}, bones={len(self.animated_bones)}")
        return action


def build_all_animations(arm_obj: bpy.types.Object) -> None:
    poser = RigPoser(arm_obj)

    # Clear old static action so exported GLB has only our clean anime library
    for old in list(bpy.data.actions):
        bpy.data.actions.remove(old)

    # 1. Anime_Idle (6.0 s @ 24 fps = 144 frames): gentle breathing, feminine contrapposto,
    #    relaxed softly curled fingers, subtle organic head drift (never stiff!).
    def idle_pose(u: float):
        a1 = u * math.tau
        a2 = u * math.tau * 2.0
        breath = math.sin(a2)
        breath_lag = math.sin(a2 - 0.45)
        sway = math.sin(a1)
        sway_lag = math.sin(a1 - 0.55)

        poser.set_relaxed_base(18.5 + breath * 0.9, 19.5 - breath * 0.9)
        # Pelvis contrapposto + counter-rotated ribcage
        poser.roll("Bip001Pelvis", 1.2 + sway * 2.2)
        poser.yaw("Bip001Pelvis", 1.0 + sway * 2.4)
        poser.roll("Bip001Spine", -0.8 - sway * 1.6)
        poser.yaw("Bip001Spine", -0.8 - sway * 1.8)
        poser.pitch("Bip001Spine", 0.8 + breath * 1.1)
        poser.pitch("Bip001Spine1", breath * 0.9)
        poser.roll("Bip001Spine1", -sway_lag * 0.8)

        # Soft knees synced with gentle hip sway
        poser.plant_knees(2.8 + 1.4 * (0.5 + 0.5 * sway), 2.4 + 1.4 * (0.5 - 0.5 * sway), -0.35 * abs(sway))

        # Soft overlapping arm & wrist drift
        poser.pitch("Bip001LUpperArm", -3.0 + sway_lag * 2.2)
        poser.pitch("Bip001RUpperArm", -2.0 - sway_lag * 2.0)
        poser.pitch("Bip001LForearm", -13.0 - breath_lag * 2.0)
        poser.pitch("Bip001RForearm", -11.0 - breath_lag * 1.8)
        poser.roll("Bip001LHand", 4.0 + sway_lag * 3.0)
        poser.roll("Bip001RHand", -4.0 - sway_lag * 3.0)

        # Gentle, natural head breathing counter-level + tiny dreamy tilt
        poser.pitch("Bip001Neck", -breath * 0.5)
        poser.pitch("Bip001Head", -breath * 0.6 + math.sin(a1 + 0.4) * 1.2)
        poser.roll("Bip001Head", 1.5 + sway_lag * 2.4)
        poser.yaw("Bip001Head", math.sin(a1 + 0.9) * 3.2)

    # 2. Anime_Wave (3.0 s = 72 frames): bright VTuber wave with forearm/hand/finger lag
    def wave_pose(u: float):
        a1 = u * math.tau
        w_env = smoothstep(0.0, 0.16, u) * (1.0 - smoothstep(0.82, 1.0, u))
        wave_a = math.sin(u * math.tau * 3.0)
        wave_f = math.sin(u * math.tau * 3.0 - 0.55)
        wave_h = math.sin(u * math.tau * 3.0 - 1.05)

        poser.set_relaxed_base(18.0, 18.0)
        poser.plant_knees(3.0 + 2.0 * abs(wave_a) * w_env, 3.0 + 2.0 * abs(wave_a) * w_env, -0.5 * abs(wave_a) * w_env)

        # Raise right arm cleanly beside head with open friendly fingers
        poser.roll("Bip001RClavicle", -10.0 * w_env)
        poser.roll("Bip001RUpperArm", (-112.0 + wave_a * 6.0) * w_env)
        poser.pitch("Bip001RUpperArm", -14.0 * w_env)
        poser.yaw("Bip001RUpperArm", 16.0 * w_env)
        poser.roll("Bip001RForearm", (-36.0 + wave_f * 20.0) * w_env)
        poser.pitch("Bip001RForearm", -10.0 * w_env)
        poser.roll("Bip001RHand", wave_h * 18.0 * w_env)
        poser.curl_fingers("R", curl=0.10 + 0.08 * (0.5 - 0.5 * wave_h), spread=0.65 * w_env, thumb=0.12)

        # Left hand rests gracefully near waist
        poser.pitch("Bip001LUpperArm", -8.0 * w_env)
        poser.pitch("Bip001LForearm", -26.0 * w_env)
        poser.roll("Bip001LForearm", -10.0 * w_env)

        # Cheerful torso lean & warm eye-level head tilt (never tilted backward!)
        poser.roll("Bip001Pelvis", -2.5 * w_env)
        poser.roll("Bip001Spine", 4.0 * w_env)
        poser.roll("Bip001Spine1", 2.5 * w_env)
        poser.roll("Bip001Head", (6.5 + wave_f * 2.5) * w_env)
        poser.yaw("Bip001Head", -4.0 * w_env)
        poser.pitch("Bip001Head", 1.0 * w_env)

    # 3. Anime_Dance (4.0 s = 96 frames): rhythmic anime idol groove with graceful hands
    def dance_pose(u: float):
        beat = u * math.tau * 2.0
        s = math.sin(beat)
        cs = math.cos(beat)
        bounce = math.cos(beat * 2.0)
        lag = math.sin(beat - 0.45)

        poser.set_relaxed_base(16.0, 16.0)
        poser.roll("Bip001Pelvis", 8.0 * s)
        poser.yaw("Bip001Pelvis", 9.0 * cs)
        poser.yaw("Bip001Spine", -6.5 * cs)
        poser.roll("Bip001Spine", -5.0 * s)
        poser.yaw("Bip001Spine1", -3.5 * cs)

        # Rhythmic knee bounce + synced pelvis height so soles stay grounded
        kl = 7.0 + 10.0 * (0.5 - 0.5 * bounce) + 5.0 * (0.5 - 0.5 * s)
        kr = 7.0 + 10.0 * (0.5 - 0.5 * bounce) + 5.0 * (0.5 + 0.5 * s)
        poser.plant_knees(kl, kr, -1.8 * (0.5 - 0.5 * bounce))

        # Alternating idol arms (one opens high & graceful, other tucks near chest)
        open_l = smoothstep(0.0, 1.0, 0.5 + 0.6 * s)
        open_r = smoothstep(0.0, 1.0, 0.5 - 0.6 * s)
        tuck_l = 1.0 - open_l
        tuck_r = 1.0 - open_r

        poser.roll("Bip001LClavicle", 7.0 * open_l)
        poser.roll("Bip001RClavicle", -7.0 * open_r)
        poser.pitch("Bip001LUpperArm", -72.0 * open_l - 22.0 * tuck_l)
        poser.roll("Bip001LUpperArm", 52.0 * open_l - 6.0 * tuck_l)
        poser.pitch("Bip001LForearm", -26.0 * open_l - 62.0 * tuck_l)
        poser.roll("Bip001LHand", 14.0 * lag)
        poser.curl_fingers("L", curl=0.14 + 0.35 * tuck_l, spread=0.5 * open_l, thumb=0.2)

        poser.pitch("Bip001RUpperArm", -72.0 * open_r - 22.0 * tuck_r)
        poser.roll("Bip001RUpperArm", -52.0 * open_r + 6.0 * tuck_r)
        poser.pitch("Bip001RForearm", -26.0 * open_r - 62.0 * tuck_r)
        poser.roll("Bip001RHand", -14.0 * lag)
        poser.curl_fingers("R", curl=0.14 + 0.35 * tuck_r, spread=0.5 * open_r, thumb=0.2)

        # Playful head groove keeping gaze level
        poser.yaw("Bip001Head", 6.0 * s)
        poser.roll("Bip001Head", -6.5 * lag)
        poser.pitch("Bip001Head", 2.5 * bounce)

    # 4. Anime_LookAround (4.0 s = 96 frames): curious peek with right hand softly near chin
    def look_pose(u: float):
        env = smoothstep(0.0, 0.18, u) * (1.0 - smoothstep(0.82, 1.0, u))
        look = math.sin(u * math.tau)
        look_lag = math.sin(u * math.tau - 0.35)

        poser.set_relaxed_base(18.0, 18.0)
        poser.plant_knees(3.5, 3.0, -0.3)

        poser.yaw("Bip001Pelvis", 4.5 * look * env)
        poser.yaw("Bip001Spine", 6.0 * look * env)
        poser.pitch("Bip001Spine", 2.5 * env)
        poser.yaw("Bip001Spine1", 6.5 * look * env)
        poser.yaw("Bip001Neck", 8.0 * look * env)
        poser.yaw("Bip001Head", 20.0 * look * env)
        poser.roll("Bip001Head", 5.5 * look_lag * env)
        poser.pitch("Bip001Head", (1.5 + 2.0 * math.sin(u * math.tau * 2.0)) * env)

        # Right hand rises gently near chin in a thoughtful anime pose
        poser.pitch("Bip001RUpperArm", -34.0 * env)
        poser.yaw("Bip001RUpperArm", 22.0 * env)
        poser.pitch("Bip001RForearm", -72.0 * env)
        poser.roll("Bip001RForearm", 10.0 * env)
        poser.curl_fingers("R", curl=0.52 * env + 0.25 * (1.0 - env), thumb=0.35)

    # 5. Anime_Walk (1.25 s = 30 frames): light, bouncy feminine anime stroll
    def walk_pose(u: float):
        c = u * math.tau
        s = math.sin(c)
        cs = math.cos(c)

        poser.set_relaxed_base(16.0, 16.0)
        l_thigh = -28.0 * cs
        r_thigh = 28.0 * cs
        l_knee = 50.0 * (max(0.0, -s) ** 1.25)
        r_knee = 50.0 * (max(0.0, s) ** 1.25)

        poser.pitch("Bip001LThigh", l_thigh)
        poser.pitch("Bip001RThigh", r_thigh)
        poser.roll("Bip001LThigh", 2.5)
        poser.roll("Bip001RThigh", -2.5)
        poser.pitch("Bip001LCalf", l_knee)
        poser.pitch("Bip001RCalf", r_knee)
        poser.pitch("Bip001LFoot", l_thigh * 0.40 + l_knee * 0.30)
        poser.pitch("Bip001RFoot", r_thigh * 0.40 + r_knee * 0.30)

        poser.translate_pelvis_z(-1.6 * math.cos(2.0 * c))
        poser.yaw("Bip001Pelvis", -5.5 * cs)
        poser.roll("Bip001Pelvis", 3.5 * s)
        poser.yaw("Bip001Spine", 4.0 * cs)
        poser.roll("Bip001Spine", -2.0 * s)
        poser.pitch("Bip001Spine", 2.5)
        poser.yaw("Bip001Head", -1.8 * cs)
        poser.pitch("Bip001Head", -1.2 + 1.2 * math.cos(2.0 * c))

        arm_lag = math.cos(c - 0.32)
        poser.pitch("Bip001LUpperArm", 20.0 * cs - 3.0)
        poser.pitch("Bip001RUpperArm", -20.0 * cs - 3.0)
        poser.pitch("Bip001LForearm", -18.0 - 8.0 * max(0.0, -arm_lag))
        poser.pitch("Bip001RForearm", -18.0 - 8.0 * max(0.0, arm_lag))

    # 6. Anime_Talk (4.0 s = 96 frames): expressive VTuber conversation gestures
    def talk_pose(u: float):
        a1 = u * math.tau
        a2 = u * math.tau * 2.0
        a3 = u * math.tau * 3.0
        phrase = math.sin(a1)
        accent = math.sin(a3 + 0.5)
        nod = math.sin(a2)

        poser.set_relaxed_base(17.0, 17.0)
        poser.plant_knees(3.0, 2.8, -0.3)

        poser.pitch("Bip001Spine", 1.8)
        poser.roll("Bip001Spine1", 2.0 * phrase)
        poser.pitch("Bip001Head", 1.2 + 2.5 * nod)
        poser.roll("Bip001Head", 4.0 * phrase)
        poser.yaw("Bip001Head", 3.0 * math.sin(a1 + 0.7))

        gl = 0.5 + 0.5 * phrase
        gr = 0.5 - 0.5 * phrase
        poser.pitch("Bip001LUpperArm", -16.0 - 14.0 * gl)
        poser.roll("Bip001LUpperArm", 5.0 * gl)
        poser.pitch("Bip001LForearm", -34.0 - 22.0 * gl + 6.0 * accent * gl)
        poser.roll("Bip001LHand", 8.0 * gl + 6.0 * accent * gl)
        poser.curl_fingers("L", curl=0.28 - 0.14 * gl, spread=0.35 * gl, thumb=0.2)

        poser.pitch("Bip001RUpperArm", -16.0 - 14.0 * gr)
        poser.roll("Bip001RUpperArm", -5.0 * gr)
        poser.pitch("Bip001RForearm", -34.0 - 22.0 * gr - 6.0 * accent * gr)
        poser.roll("Bip001RHand", -8.0 * gr - 6.0 * accent * gr)
        poser.curl_fingers("R", curl=0.28 - 0.14 * gr, spread=0.35 * gr, thumb=0.2)

    # 7. Anime_Cheer (2.5 s = 60 frames): joyful mini-hop & double-hand yay,
    #    keeping the head looking warmly forward at the user (NEVER looking up at the ceiling!)
    def cheer_pose(u: float):
        env = smoothstep(0.0, 0.14, u) * (1.0 - smoothstep(0.84, 1.0, u))
        # Two lively mini-hops in 2.5s
        hc = (u * 2.0) % 1.0
        if hc < 0.20:
            hop = -0.35 * math.sin(hc / 0.20 * math.pi)
        elif hc < 0.65:
            hop = math.sin((hc - 0.20) / 0.45 * math.pi)
        else:
            hop = -0.22 * math.sin((hc - 0.65) / 0.35 * math.pi)

        shake = math.sin(u * math.tau * 4.0)
        shake_lag = math.sin(u * math.tau * 4.0 - 0.5)

        poser.set_relaxed_base(16.0, 16.0)
        crouch = max(0.0, -hop)
        air = max(0.0, hop)
        knee = (4.0 + 22.0 * crouch + 14.0 * air) * env
        poser.plant_knees(knee, knee, (5.5 * air - 2.4 * crouch) * env)

        # Joyful arms raised in a cheerful V (elbows slightly bent, fingers lively)
        poser.roll("Bip001LClavicle", 10.0 * env)
        poser.roll("Bip001RClavicle", -10.0 * env)
        poser.roll("Bip001LUpperArm", (105.0 + 5.0 * shake) * env)
        poser.roll("Bip001RUpperArm", (-105.0 + 5.0 * shake) * env)
        poser.pitch("Bip001LUpperArm", -18.0 * env)
        poser.pitch("Bip001RUpperArm", -18.0 * env)
        poser.pitch("Bip001LForearm", (-18.0 + 8.0 * shake_lag) * env)
        poser.pitch("Bip001RForearm", (-18.0 - 8.0 * shake_lag) * env)
        poser.roll("Bip001LHand", 14.0 * shake_lag * env)
        poser.roll("Bip001RHand", -14.0 * shake_lag * env)
        poser.curl_fingers("L", curl=0.14, spread=0.55 * env, thumb=0.15)
        poser.curl_fingers("R", curl=0.14, spread=0.55 * env, thumb=0.15)

        # Keep head nicely level/slightly tilted toward the user so her face stays adorable!
        poser.pitch("Bip001Spine", -2.5 * env)
        poser.pitch("Bip001Head", 2.0 * env)  # counters the slight spine lift!
        poser.roll("Bip001Head", 5.0 * math.sin(u * math.tau * 2.0) * env)

    # 8. Anime_Stretch (4.0 s = 96 frames): cozy gentle stretch overhead then soft relax
    def stretch_pose(u: float):
        if u < 0.32:
            st = smoothstep(0.0, 0.32, u)
        elif u < 0.68:
            st = 1.0
        else:
            st = 1.0 - smoothstep(0.68, 1.0, u)
        sway = math.sin(u * math.tau * 2.0) * st

        poser.set_relaxed_base(18.0, 18.0)
        poser.plant_knees(2.5, 2.5, 1.2 * st)

        poser.roll("Bip001LClavicle", 12.0 * st)
        poser.roll("Bip001RClavicle", -12.0 * st)
        poser.pitch("Bip001LUpperArm", -125.0 * st)
        poser.pitch("Bip001RUpperArm", -125.0 * st)
        poser.roll("Bip001LUpperArm", (34.0 + 4.0 * sway) * st)
        poser.roll("Bip001RUpperArm", (-34.0 + 4.0 * sway) * st)
        poser.pitch("Bip001LForearm", -14.0 * st)
        poser.pitch("Bip001RForearm", -14.0 * st)
        poser.curl_fingers("L", curl=0.12, spread=0.45 * st, thumb=0.15)
        poser.curl_fingers("R", curl=0.12, spread=0.45 * st, thumb=0.15)

        poser.pitch("Bip001Spine", -4.5 * st)
        poser.pitch("Bip001Spine1", -4.0 * st)
        poser.roll("Bip001Spine1", 3.5 * sway)
        # Gentle tilt, keeping face nicely visible to camera
        poser.pitch("Bip001Head", 4.0 * st)
        poser.roll("Bip001Head", 6.0 * sway)

    # 9. Anime_Shy (3.5 s = 84 frames): cute bashful hands near chest, soft fidget sway
    def shy_pose(u: float):
        env = smoothstep(0.0, 0.16, u) * (1.0 - smoothstep(0.84, 1.0, u))
        fidget = math.sin(u * math.tau * 2.0)

        poser.set_relaxed_base(18.0, 18.0)
        poser.plant_knees(4.5 * env + 2.0, 4.5 * env + 2.0, -0.5 * env)
        poser.yaw("Bip001LThigh", -4.5 * env)
        poser.yaw("Bip001RThigh", 4.5 * env)

        poser.yaw("Bip001Pelvis", 4.0 * fidget * env)
        poser.pitch("Bip001Spine", 3.0 * env)
        poser.roll("Bip001Spine", 2.5 * fidget * env)
        poser.pitch("Bip001Head", 6.5 * env)
        poser.roll("Bip001Head", (6.5 + 2.0 * fidget) * env)
        poser.yaw("Bip001Head", (7.0 + 2.5 * fidget) * env)

        # Hands tucked softly in front of chest with delicate curled fingers
        poser.roll("Bip001LClavicle", 4.0 * env)
        poser.roll("Bip001RClavicle", -4.0 * env)
        poser.pitch("Bip001LUpperArm", -26.0 * env)
        poser.pitch("Bip001RUpperArm", -26.0 * env)
        poser.roll("Bip001LUpperArm", -10.0 * env)
        poser.roll("Bip001RUpperArm", 10.0 * env)
        poser.yaw("Bip001LUpperArm", -28.0 * env)
        poser.yaw("Bip001RUpperArm", 28.0 * env)
        poser.pitch("Bip001LForearm", -54.0 * env)
        poser.pitch("Bip001RForearm", -54.0 * env)
        poser.roll("Bip001LForearm", 22.0 * env)
        poser.roll("Bip001RForearm", -22.0 * env)
        poser.curl_fingers("L", curl=0.58 * env + 0.30 * (1.0 - env), thumb=0.40)
        poser.curl_fingers("R", curl=0.58 * env + 0.30 * (1.0 - env), thumb=0.40)

    poser.bake_action("Anime_Idle", 144, 6, idle_pose)
    poser.bake_action("Anime_Wave", 72, 4, wave_pose)
    poser.bake_action("Anime_Dance", 96, 4, dance_pose)
    poser.bake_action("Anime_LookAround", 96, 6, look_pose)
    poser.bake_action("Anime_Walk", 30, 3, walk_pose)
    poser.bake_action("Anime_Talk", 96, 6, talk_pose)
    poser.bake_action("Anime_Cheer", 60, 3, cheer_pose)
    poser.bake_action("Anime_Stretch", 96, 6, stretch_pose)
    poser.bake_action("Anime_Shy", 84, 6, shy_pose)

    # Set Anime_Idle as active action before export
    arm_obj.animation_data.action = bpy.data.actions["Anime_Idle"]


def main():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.import_scene.gltf(filepath=SRC_GLB)

    # Remove unused stray helper mesh if present
    for obj in list(bpy.data.objects):
        if obj.name == "Icosphere":
            bpy.data.objects.remove(obj, do_unlink=True)

    mesh_obj = bpy.data.objects["R2T1AimisiMd10011.mo"]

    build_facial_shape_keys(mesh_obj)

    bpy.context.scene.render.fps = 24
    os.makedirs(os.path.dirname(DST_GLB), exist_ok=True)
    bpy.ops.export_scene.gltf(
        filepath=DST_GLB,
        export_format="GLB",
        export_texcoords=True,
        export_normals=True,
        export_tangents=True,
        export_materials="EXPORT",
        export_skins=True,
        export_morph=True,
        export_morph_normal=False,
        export_morph_tangent=False,
        export_animations=True,
    )
    size_mb = os.path.getsize(DST_GLB) / (1024 * 1024)
    print(f"Exported {DST_GLB} ({size_mb:.2f} MB)")


if __name__ == "__main__":
    main()
