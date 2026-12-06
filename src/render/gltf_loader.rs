//! CPU-side glTF/GLB loading, animation sampling, and skinning data.
use std::path::Path;

use anyhow::{Context, Result};
use glam::{Mat4, Quat, Vec2, Vec3};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub joints: [u32; 4],
    pub weights: [f32; 4],
    pub joints1: [u32; 4],
    pub weights1: [f32; 4],
    /// Tangent xyz plus the glTF bitangent sign in w.
    pub tangent: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlphaMode {
    Opaque,
    Mask,
    Blend,
}

impl AlphaMode {
    pub fn as_u32(self) -> u32 {
        match self {
            Self::Opaque => 0,
            Self::Mask => 1,
            Self::Blend => 2,
        }
    }
}

pub struct TextureData {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}
pub struct LoadedPrimitive {
    pub material_name: String,
    pub transform: Mat4,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub base_color_factor: [f32; 4],
    pub base_color_texture: Option<TextureData>,
    pub normal_texture: Option<TextureData>,
    pub metallic_roughness_texture: Option<TextureData>,
    pub occlusion_texture: Option<TextureData>,
    pub emissive_texture: Option<TextureData>,
    pub metallic_factor: f32,
    pub roughness_factor: f32,
    pub emissive_factor: [f32; 3],
    pub normal_scale: f32,
    pub occlusion_strength: f32,
    pub alpha_mode: AlphaMode,
    pub alpha_cutoff: f32,
}
#[derive(Clone)]
pub struct NodeData {
    pub parent: Option<usize>,
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}
#[derive(Clone)]
pub enum AnimValues {
    Translation(Vec<Vec3>),
    Rotation(Vec<Quat>),
    Scale(Vec<Vec3>),
}
#[derive(Clone)]
pub struct AnimChannel {
    pub node: usize,
    pub times: Vec<f32>,
    pub values: AnimValues,
}
pub struct LoadedModel {
    pub primitives: Vec<LoadedPrimitive>,
    pub min: Vec3,
    pub max: Vec3,
    pub nodes: Vec<NodeData>,
    pub node_names: Vec<String>,
    pub joints: Vec<usize>,
    pub inverse_bind: Vec<Mat4>,
    pub channels: Vec<AnimChannel>,
    pub clips: Vec<Vec<AnimChannel>>,
    pub clip_durations: Vec<f32>,
    /// World X/Y/Z axes converted into each bone's parent space, for
    /// orientation-independent gesture rotations.
    pub bone_axes: Vec<[Vec3; 3]>,
    pub duration: f32,
    pub mesh_node: Option<usize>,
    pub mesh_bind_world: Mat4,
}

/// Skeleton and clips without mesh/texture data, used by the retargeter to
/// sample animation libraries that are not meant to be rendered directly.
pub struct Rig {
    pub nodes: Vec<NodeData>,
    pub node_names: Vec<String>,
    pub clips: Vec<Vec<AnimChannel>>,
    pub clip_durations: Vec<f32>,
    pub clip_names: Vec<String>,
}
impl LoadedModel {
    /// Rotate a bone around an axis expressed in its parent's coordinate space.
    /// `bone_axes` stores the world X/Y/Z axes converted into each bone's parent
    /// space, so a "swing the leg forward" rotation stays a forward swing no
    /// matter how the exported rig orients its local bone axes.
    fn rotate_bone(&self, nodes: &mut [NodeData], name: &str, axis: usize, angle: f32) {
        if angle.abs() < 1e-6 {
            return;
        }
        if let Some(index) = self
            .node_names
            .iter()
            .position(|candidate| candidate == name)
        {
            self.rotate_bone_index(nodes, index, axis, angle);
        }
    }

    fn rotate_bone_index(&self, nodes: &mut [NodeData], index: usize, axis: usize, angle: f32) {
        if angle.abs() < 1e-6 {
            return;
        }
        let q = Quat::from_axis_angle(self.bone_axes[index][axis], angle);
        nodes[index].rotation = (q * nodes[index].rotation).normalize();
    }

    fn skin_from_nodes(&self, nodes: Vec<NodeData>) -> (Vec<Mat4>, Mat4) {
        let mut world = vec![Mat4::IDENTITY; nodes.len()];
        fn calc(i: usize, nodes: &[NodeData], world: &mut [Mat4], done: &mut [bool]) -> Mat4 {
            if done[i] {
                return world[i];
            }
            let n = &nodes[i];
            let local = Mat4::from_scale_rotation_translation(n.scale, n.rotation, n.translation);
            world[i] = n
                .parent
                .map(|p| calc(p, nodes, world, done) * local)
                .unwrap_or(local);
            done[i] = true;
            world[i]
        }
        let mut done = vec![false; nodes.len()];
        for i in 0..nodes.len() {
            calc(i, &nodes, &mut world, &mut done);
        }
        let mesh = self
            .mesh_node
            .map(|i| world[i])
            .unwrap_or(self.mesh_bind_world);
        let palette = self
            .joints
            .iter()
            .zip(&self.inverse_bind)
            .map(|(&n, &ib)| world[n] * ib)
            .collect();
        (palette, mesh)
    }

    pub fn fit_matrix(&self) -> Mat4 {
        let size = self.max - self.min;
        let largest = size.max_element().max(1e-6);
        // Leave a small margin so the head and feet never touch the window edge.
        Mat4::from_scale(Vec3::splat(1.78 / largest))
            * Mat4::from_translation(-(self.min + self.max) * 0.5)
    }

    fn ease(p: f32) -> f32 {
        let x = (p / 0.45).clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    }

    /// Slow, quiet "alive" motion used whenever the character is not doing an
    /// explicit gesture. Several incommensurate layers keep the pose from
    /// looking like a short sine loop: breathing, a slow weight shift with
    /// softened knees, arm follow-through, little head glances, and cloth
    /// motion with a lag behind the body.
    fn apply_idle(&self, nodes: &mut [NodeData], t: f32) {
        fn smooth(p: f32) -> f32 {
            let p = p.clamp(0.0, 1.0);
            p * p * (3.0 - 2.0 * p)
        }
        fn glance(t: f32, period: f32, phase: f32) -> f32 {
            // A quick look (100 ms), a short hold, then an unhurried return.
            // Using absolute seconds here keeps the saccade crisp even when
            // the event period is long.
            let local = (t / period + phase).rem_euclid(1.0) * period;
            if local < 0.10 {
                smooth(local / 0.10)
            } else if local < 1.5 {
                1.0
            } else if local < 1.9 {
                1.0 - smooth((local - 1.5) / 0.4)
            } else {
                0.0
            }
        }

        let breath = (t * 0.95).sin() * (0.78 + 0.22 * (t * 0.093 + 0.7).sin());
        let weight =
            (0.62 * (t * 0.24 + 0.3).sin() + 0.38 * (t * 0.083 + 1.9).sin()).clamp(-1.0, 1.0);
        let drift = 0.60 * (t * 0.11 + 1.4).sin() + 0.40 * (t * 0.037).sin();
        let arm = 0.55 * (t * 0.37 + 0.2).sin() + 0.45 * (t * 0.151 + 2.2).sin();
        let look =
            0.8 * glance(t, 7.3, 0.11) - 0.6 * glance(t, 11.9, 0.63) + 0.3 * glance(t, 5.3, 0.41);

        // Breathing travels through the whole torso instead of only the spine,
        // with the neck and head countering so the gaze stays level.
        self.rotate_bone(nodes, "Bip001Spine", 0, breath * 0.014);
        self.rotate_bone(nodes, "Bip001Spine1", 0, breath * 0.009);
        self.rotate_bone(nodes, "Bip001Neck", 0, -breath * 0.005);
        self.rotate_bone(nodes, "Bip001Head", 0, -breath * 0.008);
        self.rotate_bone(nodes, "Bip001Spine1", 2, breath * 0.004);

        // The pelvis carries the weight shift; the spine counters it so the
        // shoulders stay over the feet instead of the whole body tilting.
        self.rotate_bone(nodes, "Bip001Pelvis", 2, weight * 0.026);
        self.rotate_bone(nodes, "Bip001Spine", 2, -weight * 0.019);
        self.rotate_bone(nodes, "Bip001Spine1", 2, -weight * 0.008);
        self.rotate_bone(nodes, "Bip001Head", 2, weight * 0.009);

        // Soft knees make the stance read as relaxed. The thigh and ankle
        // split the bend so the feet stay planted.
        let bend_l = 0.030 + 0.014 * (0.5 + 0.5 * weight);
        let bend_r = 0.030 + 0.014 * (0.5 - 0.5 * weight);
        for (thigh, calf, foot, bend, side) in [
            ("Bip001LThigh", "Bip001LCalf", "Bip001LFoot", bend_l, 1.0),
            ("Bip001RThigh", "Bip001RCalf", "Bip001RFoot", bend_r, -1.0),
        ] {
            self.rotate_bone(nodes, thigh, 0, -bend * 0.5);
            self.rotate_bone(nodes, thigh, 2, 0.022 * side);
            self.rotate_bone(nodes, calf, 0, bend);
            self.rotate_bone(nodes, foot, 0, -bend * 0.5);
        }

        // Arms hang closer to the body than the bind pose and follow the
        // breathing/sway with a slight delay at the elbow.
        self.rotate_bone(
            nodes,
            "Bip001LUpperArm",
            2,
            -0.145 + breath * 0.010 + weight * 0.008,
        );
        self.rotate_bone(
            nodes,
            "Bip001RUpperArm",
            2,
            0.145 - breath * 0.010 - weight * 0.008,
        );
        self.rotate_bone(nodes, "Bip001LUpperArm", 0, arm * 0.018);
        self.rotate_bone(nodes, "Bip001RUpperArm", 0, -arm * 0.018);
        self.rotate_bone(nodes, "Bip001LForearm", 0, -0.075 - breath * 0.012);
        self.rotate_bone(nodes, "Bip001RForearm", 0, -0.075 - breath * 0.012);
        self.rotate_bone(nodes, "Bip001LHand", 2, arm * 0.010);
        self.rotate_bone(nodes, "Bip001RHand", 2, -arm * 0.010);

        // A slow head drift plus occasional little glances. The cursor gaze is
        // layered on top separately, so this is the "resting" head motion.
        self.rotate_bone(nodes, "Bip001Neck", 1, drift * 0.018 + look * 0.035);
        self.rotate_bone(nodes, "Bip001Head", 1, drift * 0.050 + look * 0.100);
        self.rotate_bone(nodes, "Bip001Head", 0, drift * 0.006 - look * 0.012);
        self.rotate_bone(nodes, "Bip001Head", 2, drift * 0.010 - look * 0.015);
    }

    /// Cloth and hair roots trail the body. Only chain roots are rotated here;
    /// rotating every segment would multiply the angle down the chain. The
    /// caller supplies extra energy for walking and dancing.
    fn apply_cloth(&self, nodes: &mut [NodeData], t: f32, energy: f32) {
        for (index, name) in self.node_names.iter().enumerate() {
            let (prefix, amplitude) = if name.starts_with("Bone_Hair") {
                ("Bone_Hair", 0.010)
            } else if name.starts_with("Bone_Skirt") {
                ("Bone_Skirt", 0.005)
            } else if name.starts_with("Bone_Piao") {
                ("Bone_Piao", 0.0035)
            } else {
                continue;
            };
            if let Some(parent) = nodes[index].parent
                && self.node_names[parent].starts_with(prefix)
            {
                continue;
            }
            let phase = t * 0.9 + index as f32 * 0.61;
            let amplitude = amplitude * energy;
            self.rotate_bone_index(nodes, index, 2, phase.sin() * amplitude);
            self.rotate_bone_index(
                nodes,
                index,
                0,
                (phase * 0.73 + 1.3).sin() * amplitude * 0.55,
            );
        }
    }

    /// In-place walk cycle. The swing is driven around the character's lateral
    /// axis, with knees bending only while the leg is swinging forward, opposed
    /// arm swing, pelvis rotation, torso counter-rotation, and a small
    /// twice-per-cycle bob. Phase 0 is the left heel strike.
    fn apply_walk(&self, nodes: &mut [NodeData], p: f32) -> Vec3 {
        let ease = Self::ease(p);
        let c = p * std::f32::consts::TAU * 0.9;
        let s = c.sin();
        let cs = c.cos();

        let thigh = 0.58 * ease;
        let knee = 0.88 * ease;
        let arm = 0.34 * ease;

        // Left leg is forward at phase 0, right leg is back. The knee bends
        // during the swing half of the cycle (when the foot has to clear the
        // ground) and stays straight at the heel strike.
        let l_thigh = -thigh * cs;
        let r_thigh = thigh * cs;
        self.rotate_bone(nodes, "Bip001LThigh", 0, l_thigh);
        self.rotate_bone(nodes, "Bip001RThigh", 0, r_thigh);
        // Keep a small constant outward stance so the legs never cross.
        self.rotate_bone(nodes, "Bip001LThigh", 2, 0.08 * ease);
        self.rotate_bone(nodes, "Bip001RThigh", 2, -0.08 * ease);

        let l_knee = knee * (-s).max(0.0).powf(1.35);
        let r_knee = knee * s.max(0.0).powf(1.35);
        self.rotate_bone(nodes, "Bip001LCalf", 0, l_knee);
        self.rotate_bone(nodes, "Bip001RCalf", 0, r_knee);

        // Keep the soles roughly parallel to the ground while the legs swing.
        // Pitch the feet with the stride: toe up on the forward reach, toe
        // down for push-off behind the body, and a relaxed dangle in swing.
        self.rotate_bone(nodes, "Bip001LFoot", 0, l_thigh * 0.45 + l_knee * 0.35);
        self.rotate_bone(nodes, "Bip001RFoot", 0, r_thigh * 0.45 + r_knee * 0.35);

        // Hips rotate with the leading leg: left leg forward means the left
        // hip leads, so pelvis yaw is negative around +Y.
        self.rotate_bone(nodes, "Bip001Pelvis", 1, -0.07 * ease * cs);
        self.rotate_bone(nodes, "Bip001Pelvis", 2, 0.04 * ease * s);
        self.rotate_bone(nodes, "Bip001Spine", 1, 0.05 * ease * cs);
        self.rotate_bone(nodes, "Bip001Spine1", 1, 0.03 * ease * cs);
        self.rotate_bone(nodes, "Bip001Spine", 0, 0.035 * ease);
        self.rotate_bone(nodes, "Bip001Neck", 1, -0.015 * ease * cs);
        self.rotate_bone(nodes, "Bip001Head", 1, -0.015 * ease * cs);
        self.rotate_bone(nodes, "Bip001Head", 0, -0.02 * ease);

        // Arms counter-swing: left arm goes back while the left leg is forward.
        // A constant adduction keeps the hands closer to the body than the
        // model's wide bind pose, and the elbows stay slightly relaxed.
        self.rotate_bone(nodes, "Bip001LUpperArm", 0, arm * cs);
        self.rotate_bone(nodes, "Bip001RUpperArm", 0, -arm * cs);
        self.rotate_bone(nodes, "Bip001LUpperArm", 2, -0.22 * ease);
        self.rotate_bone(nodes, "Bip001RUpperArm", 2, 0.22 * ease);
        self.rotate_bone(nodes, "Bip001LForearm", 0, -0.20 * ease);
        self.rotate_bone(nodes, "Bip001RForearm", 0, -0.20 * ease);

        // Vertical bob twice per step plus a small side-to-side weight shift.
        Vec3::new(
            0.018 * ease * s,
            (0.004 - 0.018 * (2.0 * c).cos()) * ease,
            0.0,
        )
    }

    fn apply_wave(&self, nodes: &mut [NodeData], p: f32) {
        let ease = Self::ease(p);
        let wave = (p * 8.0).sin();
        // In the bind pose the arms hang down, so raising the hand next to the
        // head takes roughly 110 degrees of abduction around the forward axis.
        // The elbow folds the forearm back up beside the head, and the hand
        // swings from the elbow instead of pointing stiffly sideways.
        self.rotate_bone(nodes, "Bip001RClavicle", 2, -0.12 * ease);
        self.rotate_bone(nodes, "Bip001RUpperArm", 2, -1.65 * ease);
        self.rotate_bone(nodes, "Bip001RUpperArm", 1, 0.25 * ease);
        self.rotate_bone(nodes, "Bip001RForearm", 2, (-0.60 + wave * 0.28) * ease);
        self.rotate_bone(nodes, "Bip001RHand", 2, wave * 0.22 * ease);

        // Lean and tilt slightly toward the raised arm.
        self.rotate_bone(nodes, "Bip001Spine", 2, 0.055 * ease);
        self.rotate_bone(nodes, "Bip001Spine1", 2, 0.035 * ease);
        self.rotate_bone(nodes, "Bip001Neck", 2, 0.035 * ease);
        self.rotate_bone(nodes, "Bip001Head", 2, 0.07 * ease + wave * 0.025 * ease);
        self.rotate_bone(nodes, "Bip001Head", 1, -0.06 * ease);
    }

    fn apply_dance(&self, nodes: &mut [NodeData], p: f32) -> Vec3 {
        let ease = Self::ease(p);
        let beat = p * std::f32::consts::TAU * 1.45;
        let s = beat.sin();
        let bounce = (beat * 2.0).cos();

        // Hips lead the groove; the ribcage counters the rotation so the body
        // does not look like one rigid block.
        self.rotate_bone(nodes, "Bip001Pelvis", 2, 0.12 * ease * s);
        self.rotate_bone(nodes, "Bip001Pelvis", 1, 0.12 * ease * s);
        self.rotate_bone(nodes, "Bip001Spine", 1, -0.09 * ease * s);
        self.rotate_bone(nodes, "Bip001Spine1", 1, -0.05 * ease * s);
        self.rotate_bone(nodes, "Bip001Spine", 2, -0.07 * ease * s);
        self.rotate_bone(nodes, "Bip001Head", 1, 0.06 * ease * s);
        self.rotate_bone(nodes, "Bip001Head", 0, 0.04 * ease * bounce);
        self.rotate_bone(nodes, "Bip001Head", 2, -0.05 * ease * s);

        // Weight shifts from foot to foot, with the unweighted knee relaxing.
        self.rotate_bone(nodes, "Bip001LThigh", 2, 0.06 * ease * (0.5 + 0.5 * s));
        self.rotate_bone(nodes, "Bip001RThigh", 2, -0.06 * ease * (0.5 - 0.5 * s));
        self.rotate_bone(nodes, "Bip001LCalf", 0, 0.26 * ease * (1.0 - 0.5 * s));
        self.rotate_bone(nodes, "Bip001RCalf", 0, 0.26 * ease * (1.0 + 0.5 * s));
        self.rotate_bone(nodes, "Bip001LFoot", 0, -0.12 * ease);
        self.rotate_bone(nodes, "Bip001RFoot", 0, -0.12 * ease);

        // Alternating overhead pumps. A sharp curve keeps the resting arm down
        // instead of leaving both arms stuck out sideways in a T-pose. The
        // pumping arm raises forward around the lateral axis and the elbow
        // folds so the hand finishes above the head.
        let pump_l = (0.5 + 0.5 * s).powf(6.0);
        let pump_r = (0.5 - 0.5 * s).powf(6.0);
        let up_l = ease * pump_l;
        let up_r = ease * pump_r;
        self.rotate_bone(nodes, "Bip001LClavicle", 2, 0.10 * up_l);
        self.rotate_bone(nodes, "Bip001RClavicle", 2, -0.10 * up_r);
        self.rotate_bone(nodes, "Bip001LUpperArm", 0, -1.75 * up_l);
        self.rotate_bone(nodes, "Bip001RUpperArm", 0, -1.75 * up_r);
        self.rotate_bone(nodes, "Bip001LUpperArm", 2, -0.10 * ease + 0.22 * up_l);
        self.rotate_bone(nodes, "Bip001RUpperArm", 2, 0.10 * ease - 0.22 * up_r);
        self.rotate_bone(nodes, "Bip001LForearm", 0, -0.15 * ease - 1.20 * up_l);
        self.rotate_bone(nodes, "Bip001RForearm", 0, -0.15 * ease - 1.20 * up_r);
        self.rotate_bone(nodes, "Bip001LHand", 0, -0.10 * up_l);
        self.rotate_bone(nodes, "Bip001RHand", 0, -0.10 * up_r);

        Vec3::new(
            0.040 * ease * s,
            (0.030 * (0.5 - 0.5 * bounce) - 0.010) * ease,
            0.0,
        )
    }

    fn apply_look_around(&self, nodes: &mut [NodeData], p: f32) {
        let ease = Self::ease(p);
        let look = (p * 1.25).sin();
        let tilt = (p * 1.25 + 0.5).sin();
        self.rotate_bone(nodes, "Bip001Head", 1, look * 0.42 * ease);
        self.rotate_bone(nodes, "Bip001Neck", 1, look * 0.14 * ease);
        self.rotate_bone(nodes, "Bip001Spine1", 1, look * 0.08 * ease);
        self.rotate_bone(nodes, "Bip001Spine", 1, look * 0.04 * ease);
        self.rotate_bone(nodes, "Bip001Head", 0, (p * 0.7).sin() * 0.03 * ease);
        self.rotate_bone(nodes, "Bip001Head", 2, tilt * 0.04 * ease);
    }

    /// Turn the head and upper spine toward the cursor. `gaze` is normalized
    /// window space (-1 left, +1 right, -1 top, +1 bottom); its magnitude
    /// controls how strongly the character commits to the look.
    fn apply_gaze(&self, nodes: &mut [NodeData], gaze: Vec2, scale: f32) {
        let strength = gaze.length().min(1.0) * scale;
        if strength <= 1e-4 {
            return;
        }
        let dir = gaze.normalize_or_zero();
        // Bone local +Y turns the head toward the character's right, which is
        // the viewer's left. Negate so normalized window space (+1 right)
        // moves the gaze to the same side as the cursor.
        let yaw = -dir.x * strength;
        let pitch = dir.y * strength;
        // Distribute the turn over spine, neck, and head so the pose stays
        // relaxed; the head carries most of it.
        self.rotate_bone(nodes, "Bip001Spine1", 1, yaw * 0.035);
        self.rotate_bone(nodes, "Bip001Neck", 1, yaw * 0.10);
        self.rotate_bone(nodes, "Bip001Head", 1, yaw * 0.30);
        self.rotate_bone(nodes, "Bip001Neck", 0, pitch * 0.045);
        self.rotate_bone(nodes, "Bip001Head", 0, pitch * 0.14);
        // A hint of roll keeps the head from feeling like it is on a hinge.
        self.rotate_bone(nodes, "Bip001Head", 2, -yaw * 0.035);
    }

    pub fn sample_current(
        &self,
        t: f32,
        action: super::animation::ActionState,
        gaze: Vec2,
        external: Option<&super::retarget::RetargetSet>,
        expressions: &[(super::animation::Expression, f32)],
    ) -> (Vec<Mat4>, Mat4, Vec3) {
        // Sample the model's base clip first (a static bind pose for Aemeath);
        // every expressive motion below is authored procedurally on top of it.
        use super::animation::Action;
        let channels = self.clips.first().unwrap_or(&self.channels);
        let duration = self
            .clip_durations
            .first()
            .copied()
            .unwrap_or(self.duration)
            .max(0.001);
        let base_time = t.rem_euclid(duration);
        let mut nodes = self.nodes.clone();
        apply_channels(&mut nodes, channels, base_time);

        let p = action.phase.max(0.0);
        let mut bob = Vec3::ZERO;
        let external_applied =
            external.map_or(false, |clips| clips.apply(action.action, p, &mut nodes));
        if !external_applied {
            match action.action {
                Action::Idle => self.apply_idle(&mut nodes, t),
                Action::Walk => bob = self.apply_walk(&mut nodes, p),
                Action::Wave => {
                    self.apply_idle(&mut nodes, t);
                    self.apply_wave(&mut nodes, p);
                }
                Action::Dance => {
                    self.apply_idle(&mut nodes, t);
                    bob = self.apply_dance(&mut nodes, p);
                }
                Action::LookAround => {
                    self.apply_idle(&mut nodes, t);
                    self.apply_look_around(&mut nodes, p);
                }
            }
        }
        let cloth_energy = match action.action {
            Action::Idle => 1.0,
            Action::Walk => 1.8,
            Action::Wave => 1.25,
            Action::Dance => 2.0,
            Action::LookAround => 1.15,
        };
        self.apply_cloth(&mut nodes, t, cloth_energy);
        // Look-around already drives the head across a wide arc; let the cursor
        // nudge it only slightly so the two motions do not fight. Authored
        // clips already carry their own head motion, so only add a hint of gaze.
        let gaze_scale = if matches!(action.action, Action::LookAround) {
            0.3
        } else if external_applied {
            0.35
        } else {
            1.0
        };
        self.apply_gaze(&mut nodes, gaze, gaze_scale);
        for &(expression, amount) in expressions {
            self.apply_expression(&mut nodes, expression, amount, t);
        }
        let (matrices, mesh) = self.skin_from_nodes(nodes);
        (matrices, mesh, bob)
    }

    pub fn sample_with_mesh_transform(&self, t: f32) -> (Vec<Mat4>, Mat4) {
        let mut nodes = self.nodes.clone();
        if self.duration > 0.0 {
            apply_channels(&mut nodes, &self.channels, t.rem_euclid(self.duration));
        }
        self.skin_from_nodes(nodes)
    }
}

/// Overwrite local node transforms from a clip at `time` (clamped to the clip
/// keys). Shared by playback and by the one-time retargeting pass.
pub fn apply_channels(nodes: &mut [NodeData], channels: &[AnimChannel], time: f32) {
    for ch in channels {
        if ch.times.is_empty() {
            continue;
        }
        let i = ch
            .times
            .partition_point(|&x| x < time)
            .saturating_sub(1)
            .min(ch.times.len() - 1);
        let j = (i + 1).min(ch.times.len() - 1);
        let span = ch.times[j] - ch.times[i];
        let a = if span > 0.0 {
            ((time - ch.times[i]) / span).clamp(0.0, 1.0)
        } else {
            0.0
        };
        match &ch.values {
            AnimValues::Translation(v) => nodes[ch.node].translation = v[i].lerp(v[j], a),
            AnimValues::Scale(v) => nodes[ch.node].scale = v[i].lerp(v[j], a),
            AnimValues::Rotation(v) => nodes[ch.node].rotation = v[i].slerp(v[j], a),
        }
    }
}

fn rgba8(format: gltf::image::Format, p: &[u8]) -> Option<Vec<u8>> {
    use gltf::image::Format::*;
    Some(match format {
        R8 => p.iter().flat_map(|&x| [x, x, x, 255]).collect(),
        R8G8 => p
            .chunks_exact(2)
            .flat_map(|x| [x[0], x[0], x[0], x[1]])
            .collect(),
        R8G8B8 => p
            .chunks_exact(3)
            .flat_map(|x| [x[0], x[1], x[2], 255])
            .collect(),
        R8G8B8A8 => p.to_vec(),
        _ => return None,
    })
}

fn texture_data(
    images: &[gltf::image::Data],
    texture: gltf::texture::Texture<'_>,
) -> Option<TextureData> {
    let image = images.get(texture.source().index())?;
    Some(TextureData {
        width: image.width,
        height: image.height,
        rgba: rgba8(image.format, &image.pixels)?,
    })
}

/// Build per-vertex tangents for normal mapping when the asset does not
/// provide them. Accumulating per-triangle UV directions and orthogonalizing
/// against the authored normal keeps the tangent frame stable across seams.
fn generate_tangents(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    uvs: &[[f32; 2]],
    indices: &[u32],
) -> Vec<[f32; 4]> {
    let mut tangents = vec![Vec3::ZERO; positions.len()];
    let mut bitangents = vec![Vec3::ZERO; positions.len()];
    for triangle in indices.chunks_exact(3) {
        let [i0, i1, i2] = [
            triangle[0] as usize,
            triangle[1] as usize,
            triangle[2] as usize,
        ];
        let p0 = Vec3::from_array(positions[i0]);
        let p1 = Vec3::from_array(positions[i1]);
        let p2 = Vec3::from_array(positions[i2]);
        let uv0 = Vec2::from_array(uvs[i0]);
        let uv1 = Vec2::from_array(uvs[i1]);
        let uv2 = Vec2::from_array(uvs[i2]);
        let edge1 = p1 - p0;
        let edge2 = p2 - p0;
        let duv1 = uv1 - uv0;
        let duv2 = uv2 - uv0;
        let determinant = duv1.x * duv2.y - duv1.y * duv2.x;
        if determinant.abs() < 1e-8 {
            continue;
        }
        let scale = 1.0 / determinant;
        let tangent = (edge1 * duv2.y - edge2 * duv1.y) * scale;
        let bitangent = (edge2 * duv1.x - edge1 * duv2.x) * scale;
        for index in [i0, i1, i2] {
            tangents[index] += tangent;
            bitangents[index] += bitangent;
        }
    }

    positions
        .iter()
        .enumerate()
        .map(|(index, _)| {
            let normal = Vec3::from_array(normals[index]).normalize_or_zero();
            let mut tangent = tangents[index] - normal * normal.dot(tangents[index]);
            if tangent.length_squared() < 1e-12 {
                let fallback = if normal.y.abs() < 0.9 {
                    Vec3::Y
                } else {
                    Vec3::X
                };
                tangent = normal.cross(fallback);
            }
            tangent = tangent.normalize_or_zero();
            let sign = if normal.cross(tangent).dot(bitangents[index]) < 0.0 {
                -1.0
            } else {
                1.0
            };
            [tangent.x, tangent.y, tangent.z, sign]
        })
        .collect()
}

fn read_nodes(doc: &gltf::Document) -> (Vec<NodeData>, Vec<String>) {
    let node_names: Vec<String> = doc
        .nodes()
        .map(|n| n.name().unwrap_or("").to_owned())
        .collect();
    let mut nodes: Vec<NodeData> = doc
        .nodes()
        .map(|n| {
            let (t, r, s) = n.transform().decomposed();
            NodeData {
                parent: None,
                translation: Vec3::from_array(t),
                rotation: Quat::from_array(r),
                scale: Vec3::from_array(s),
            }
        })
        .collect();
    for n in doc.nodes() {
        for c in n.children() {
            nodes[c.index()].parent = Some(n.index());
        }
    }
    (nodes, node_names)
}

fn read_clips(
    doc: &gltf::Document,
    buffers: &[gltf::buffer::Data],
) -> (Vec<Vec<AnimChannel>>, Vec<f32>, Vec<String>, f32) {
    let mut clips = Vec::new();
    let mut clip_durations = Vec::new();
    let mut clip_names = Vec::new();
    let mut duration = 0.0f32;
    for anim in doc.animations() {
        let mut channels = Vec::new();
        let mut clip_duration = 0.0f32;
        for ch in anim.channels() {
            let reader = ch.reader(|b| Some(&buffers[b.index()]));
            let Some(times_it) = reader.read_inputs() else {
                continue;
            };
            let times: Vec<f32> = times_it.collect();
            if let Some(last) = times.last() {
                duration = duration.max(*last);
                clip_duration = clip_duration.max(*last);
            }
            let Some(out) = reader.read_outputs() else {
                continue;
            };
            let values = match out {
                gltf::animation::util::ReadOutputs::Translations(v) => {
                    AnimValues::Translation(v.map(Vec3::from_array).collect())
                }
                gltf::animation::util::ReadOutputs::Scales(v) => {
                    AnimValues::Scale(v.map(Vec3::from_array).collect())
                }
                gltf::animation::util::ReadOutputs::Rotations(v) => AnimValues::Rotation(
                    v.into_f32()
                        .map(|q| Quat::from_xyzw(q[0], q[1], q[2], q[3]).normalize())
                        .collect(),
                ),
                gltf::animation::util::ReadOutputs::MorphTargetWeights(_) => continue,
            };
            channels.push(AnimChannel {
                node: ch.target().node().index(),
                times,
                values,
            });
        }
        clips.push(channels);
        clip_durations.push(clip_duration);
        clip_names.push(anim.name().unwrap_or("").to_owned());
    }
    (clips, clip_durations, clip_names, duration)
}

/// Load only skeleton and animation data. Animation libraries often have no
/// mesh at all, so this skips primitive/texture preparation entirely.
pub fn load_rig(path: &Path) -> Result<Rig> {
    let (doc, buffers, _images) = gltf::import(path)
        .with_context(|| format!("failed to import animation rig: {}", path.display()))?;
    let (nodes, node_names) = read_nodes(&doc);
    let (clips, clip_durations, clip_names, _duration) = read_clips(&doc, &buffers);
    tracing::info!(
        "animation rig {}: nodes={} clips={}",
        path.display(),
        nodes.len(),
        clips.len()
    );
    Ok(Rig {
        nodes,
        node_names,
        clips,
        clip_durations,
        clip_names,
    })
}

pub fn load(path: &Path) -> Result<LoadedModel> {
    let (doc, buffers, images) =
        gltf::import(path).with_context(|| format!("failed to import glTF: {}", path.display()))?;
    let (nodes, node_names) = read_nodes(&doc);
    let bone_axes = {
        fn world_rotation(
            i: usize,
            nodes: &[NodeData],
            out: &mut [Quat],
            done: &mut [bool],
        ) -> Quat {
            if done[i] {
                return out[i];
            }
            let q = match nodes[i].parent {
                Some(p) => (world_rotation(p, nodes, out, done) * nodes[i].rotation).normalize(),
                None => nodes[i].rotation.normalize(),
            };
            out[i] = q;
            done[i] = true;
            q
        }
        let mut out = vec![Quat::IDENTITY; nodes.len()];
        let mut done = vec![false; nodes.len()];
        for i in 0..nodes.len() {
            world_rotation(i, &nodes, &mut out, &mut done);
        }
        nodes
            .iter()
            .map(|node| {
                let parent = node.parent.map(|p| out[p]).unwrap_or(Quat::IDENTITY);
                let inv = parent.inverse();
                [inv * Vec3::X, inv * Vec3::Y, inv * Vec3::Z]
            })
            .collect::<Vec<_>>()
    };
    let skin = doc.skins().next();
    let joints: Vec<usize> = skin
        .as_ref()
        .map(|s| s.joints().map(|j| j.index()).collect())
        .unwrap_or_default();
    let inverse_bind: Vec<Mat4> = skin
        .as_ref()
        .and_then(|s| {
            s.reader(|b| Some(&buffers[b.index()]))
                .read_inverse_bind_matrices()
                .map(|it| it.map(|m| Mat4::from_cols_array_2d(&m)).collect())
        })
        .unwrap_or_else(|| vec![Mat4::IDENTITY; joints.len()]);
    let (clips, clip_durations, _clip_names, duration) = read_clips(&doc, &buffers);
    let channels = clips.first().cloned().unwrap_or_default();
    let mesh_node = doc
        .nodes()
        .find(|n| n.mesh().is_some() && n.skin().is_some())
        .map(|n| n.index());
    tracing::info!(
        "animation clips={} first_channels={} duration={:.2}s joints={}",
        clips.len(),
        channels.len(),
        duration,
        joints.len()
    );
    let mut primitives = Vec::new();
    let (mut min, mut max) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    let mut mesh_xforms = std::collections::HashMap::new();
    if let Some(scene) = doc.default_scene().or_else(|| doc.scenes().next()) {
        fn visit(n: gltf::Node<'_>, p: Mat4, o: &mut std::collections::HashMap<usize, Mat4>) {
            let w = p * Mat4::from_cols_array_2d(&n.transform().matrix());
            if let Some(m) = n.mesh() {
                o.insert(m.index(), w);
            }
            for c in n.children() {
                visit(c, w, o);
            }
        }
        for n in scene.nodes() {
            visit(n, Mat4::IDENTITY, &mut mesh_xforms);
        }
    }
    for mesh in doc.meshes() {
        let transform = mesh_xforms
            .get(&mesh.index())
            .copied()
            .unwrap_or(Mat4::IDENTITY);
        for prim in mesh.primitives() {
            let r = prim.reader(|b| Some(&buffers[b.index()]));
            let pos: Vec<[f32; 3]> = r.read_positions().context("missing POSITION")?.collect();
            let normals: Vec<[f32; 3]> = r
                .read_normals()
                .map(|v| v.collect())
                .unwrap_or_else(|| vec![[0.0, 1.0, 0.0]; pos.len()]);
            let uv: Vec<[f32; 2]> = r
                .read_tex_coords(0)
                .map(|v| v.into_f32().collect())
                .unwrap_or_else(|| vec![[0.0, 0.0]; pos.len()]);
            let joints0: Vec<[u16; 4]> = r
                .read_joints(0)
                .map(|v| v.into_u16().collect())
                .unwrap_or_else(|| vec![[0; 4]; pos.len()]);
            let weights0: Vec<[f32; 4]> = r
                .read_weights(0)
                .map(|v| v.into_f32().collect())
                .unwrap_or_else(|| vec![[1.0, 0.0, 0.0, 0.0]; pos.len()]);
            let joints1: Vec<[u16; 4]> = r
                .read_joints(1)
                .map(|v| v.into_u16().collect())
                .unwrap_or_else(|| vec![[0; 4]; pos.len()]);
            let weights1: Vec<[f32; 4]> = r
                .read_weights(1)
                .map(|v| v.into_f32().collect())
                .unwrap_or_else(|| vec![[0.0; 4]; pos.len()]);
            let indices: Vec<u32> = r
                .read_indices()
                .map(|x| x.into_u32().collect())
                .unwrap_or_else(|| (0..pos.len() as u32).collect());
            let tangents: Vec<[f32; 4]> = r
                .read_tangents()
                .map(|v| v.collect())
                .unwrap_or_else(|| generate_tangents(&pos, &normals, &uv, &indices));
            let is_skinned = prim.get(&gltf::Semantic::Joints(0)).is_some() && mesh_node.is_some();
            let vertices: Vec<Vertex> = (0..pos.len())
                .map(|i| {
                    let p = transform.transform_point3(Vec3::from_array(pos[i]));
                    min = min.min(p);
                    max = max.max(p);
                    let position = if is_skinned { pos[i] } else { p.to_array() };
                    let normal = if !is_skinned {
                        transform
                            .transform_vector3(Vec3::from_array(normals[i]))
                            .normalize_or_zero()
                            .to_array()
                    } else {
                        normals[i]
                    };
                    let tangent = if is_skinned {
                        tangents[i]
                    } else {
                        let t = transform
                            .transform_vector3(Vec3::new(
                                tangents[i][0],
                                tangents[i][1],
                                tangents[i][2],
                            ))
                            .normalize_or_zero();
                        [t.x, t.y, t.z, tangents[i][3]]
                    };
                    Vertex {
                        position,
                        normal,
                        uv: uv[i],
                        joints: joints0[i].map(|x| x as u32),
                        weights: if is_skinned { weights0[i] } else { [0.0; 4] },
                        joints1: joints1[i].map(|x| x as u32),
                        weights1: if is_skinned { weights1[i] } else { [0.0; 4] },
                        tangent,
                    }
                })
                .collect();
            let material = prim.material();
            let pbr = material.pbr_metallic_roughness();
            let base_color_texture = pbr
                .base_color_texture()
                .and_then(|info| texture_data(&images, info.texture()));
            let normal_info = material.normal_texture();
            let normal_texture = normal_info
                .as_ref()
                .and_then(|info| texture_data(&images, info.texture()));
            let normal_scale = normal_info.as_ref().map(|info| info.scale()).unwrap_or(1.0);
            let metallic_roughness_texture = pbr
                .metallic_roughness_texture()
                .and_then(|info| texture_data(&images, info.texture()));
            let occlusion_info = material.occlusion_texture();
            let occlusion_texture = occlusion_info
                .as_ref()
                .and_then(|info| texture_data(&images, info.texture()));
            let occlusion_strength = occlusion_info
                .as_ref()
                .map(|info| info.strength())
                .unwrap_or(1.0);
            let emissive_texture = material
                .emissive_texture()
                .and_then(|info| texture_data(&images, info.texture()));
            let alpha_mode = match material.alpha_mode() {
                gltf::material::AlphaMode::Opaque => AlphaMode::Opaque,
                gltf::material::AlphaMode::Mask => AlphaMode::Mask,
                gltf::material::AlphaMode::Blend => AlphaMode::Blend,
            };
            primitives.push(LoadedPrimitive {
                material_name: material.name().unwrap_or("").to_owned(),
                transform,
                vertices,
                indices,
                base_color_factor: pbr.base_color_factor(),
                base_color_texture,
                normal_texture,
                metallic_roughness_texture,
                occlusion_texture,
                emissive_texture,
                metallic_factor: pbr.metallic_factor(),
                roughness_factor: pbr.roughness_factor(),
                emissive_factor: material.emissive_factor(),
                normal_scale,
                occlusion_strength,
                alpha_mode,
                alpha_cutoff: material.alpha_cutoff().unwrap_or(0.5),
            });
        }
    }
    if !min.is_finite() {
        min = Vec3::splat(-1.0);
        max = Vec3::splat(1.0);
    }
    let mesh_bind_world = mesh_node
        .map(|node| {
            let mut transforms = vec![Mat4::IDENTITY; nodes.len()];
            for (i, n) in nodes.iter().enumerate() {
                let local =
                    Mat4::from_scale_rotation_translation(n.scale, n.rotation, n.translation);
                transforms[i] = n.parent.map(|p| transforms[p] * local).unwrap_or(local);
            }
            transforms[node]
        })
        .unwrap_or(Mat4::IDENTITY);
    Ok(LoadedModel {
        primitives,
        min,
        max,
        nodes,
        node_names,
        joints,
        inverse_bind,
        channels,
        clips,
        clip_durations,
        bone_axes,
        duration,
        mesh_node,
        mesh_bind_world,
    })
}
