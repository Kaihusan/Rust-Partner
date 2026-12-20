//! CPU-side glTF/GLB loading, animation sampling, and skinning data.
use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result};
use glam::{Mat4, Quat, Vec2, Vec3};

use super::spring::{build_topo_order, compute_world_mats};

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
    /// Packed [dx, dy, dz, 0.0] position deltas for up to 8 glTF morph targets
    /// (empty when this primitive has no non-zero morph deltas).
    pub morph_deltas: Vec<[f32; 4]>,
    pub morph_target_count: u32,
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
#[derive(Clone, Copy, Debug, Default)]
pub struct InteractionMotion {
    /// Smoothed screen drag velocity projected to character tilt (-1..1).
    pub drag_tilt: Vec2,
    /// 0..1 when actively dragged, smoothly decaying when released.
    pub drag_amount: f32,
    /// Decaying impulse (0..1) when the character is petted.
    pub pet_bounce: f32,
}

/// Pre-resolved humanoid bone indices to avoid linear name scans every frame.
#[derive(Clone, Default)]
pub struct HumanoidBones {
    pub pelvis: Option<usize>,
    pub spine: Option<usize>,
    pub spine1: Option<usize>,
    pub neck: Option<usize>,
    pub head: Option<usize>,
    pub l_clavicle: Option<usize>,
    pub r_clavicle: Option<usize>,
    pub l_upper_arm: Option<usize>,
    pub r_upper_arm: Option<usize>,
    pub l_forearm: Option<usize>,
    pub r_forearm: Option<usize>,
    pub l_hand: Option<usize>,
    pub r_hand: Option<usize>,
    pub l_thigh: Option<usize>,
    pub r_thigh: Option<usize>,
    pub l_calf: Option<usize>,
    pub r_calf: Option<usize>,
    pub l_foot: Option<usize>,
    pub r_foot: Option<usize>,
}

impl HumanoidBones {
    fn resolve(map: &HashMap<String, usize>) -> Self {
        let get = |name: &str| map.get(name).copied();
        Self {
            pelvis: get("Bip001Pelvis"),
            spine: get("Bip001Spine"),
            spine1: get("Bip001Spine1"),
            neck: get("Bip001Neck"),
            head: get("Bip001Head"),
            l_clavicle: get("Bip001LClavicle"),
            r_clavicle: get("Bip001RClavicle"),
            l_upper_arm: get("Bip001LUpperArm"),
            r_upper_arm: get("Bip001RUpperArm"),
            l_forearm: get("Bip001LForearm"),
            r_forearm: get("Bip001RForearm"),
            l_hand: get("Bip001LHand"),
            r_hand: get("Bip001RHand"),
            l_thigh: get("Bip001LThigh"),
            r_thigh: get("Bip001RThigh"),
            l_calf: get("Bip001LCalf"),
            r_calf: get("Bip001RCalf"),
            l_foot: get("Bip001LFoot"),
            r_foot: get("Bip001RFoot"),
        }
    }
}

pub struct LoadedModel {
    pub primitives: Vec<LoadedPrimitive>,
    pub min: Vec3,
    pub max: Vec3,
    pub nodes: Vec<NodeData>,
    pub node_names: Vec<String>,
    pub node_lookup: HashMap<String, usize>,
    pub bones: HumanoidBones,
    pub topo_order: Vec<usize>,
    pub joints: Vec<usize>,
    pub inverse_bind: Vec<Mat4>,
    pub channels: Vec<AnimChannel>,
    pub clips: Vec<Vec<AnimChannel>>,
    pub clip_durations: Vec<f32>,
    pub clip_names: Vec<String>,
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
    #[allow(dead_code)]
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
    #[inline]
    fn rotate_opt(&self, nodes: &mut [NodeData], bone: Option<usize>, axis: usize, angle: f32) {
        if let Some(index) = bone {
            self.rotate_bone_index(nodes, index, axis, angle);
        }
    }

    #[inline]
    fn rotate_bone_index(&self, nodes: &mut [NodeData], index: usize, axis: usize, angle: f32) {
        if angle.abs() < 1e-6 {
            return;
        }
        let q = Quat::from_axis_angle(self.bone_axes[index][axis], angle);
        nodes[index].rotation = (q * nodes[index].rotation).normalize();
    }

    /// Compute joint skinning matrices into pre-allocated scratch buffers in one
    /// flat topological pass (no recursion, no per-frame heap allocations).
    pub fn skin_from_nodes_into(
        &self,
        nodes: &[NodeData],
        world_scratch: &mut Vec<Mat4>,
        palette_out: &mut Vec<Mat4>,
    ) -> Mat4 {
        if world_scratch.len() != nodes.len() {
            world_scratch.resize(nodes.len(), Mat4::IDENTITY);
        }
        compute_world_mats(nodes, &self.topo_order, world_scratch);
        let mesh = self
            .mesh_node
            .map(|i| world_scratch[i])
            .unwrap_or(self.mesh_bind_world);
        palette_out.clear();
        palette_out.reserve(self.joints.len().saturating_sub(palette_out.capacity()));
        for (&n, &ib) in self.joints.iter().zip(&self.inverse_bind) {
            palette_out.push(world_scratch[n] * ib);
        }
        mesh
    }

    fn skin_from_nodes(&self, nodes: Vec<NodeData>) -> (Vec<Mat4>, Mat4) {
        let mut world = vec![Mat4::IDENTITY; nodes.len()];
        let mut palette = Vec::with_capacity(self.joints.len());
        let mesh = self.skin_from_nodes_into(&nodes, &mut world, &mut palette);
        (palette, mesh)
    }

    /// Drop CPU-side vertex, index, and raw RGBA texture copies once they have
    /// been uploaded to the GPU. Keeps only skeleton and animation channels.
    pub fn release_cpu_mesh_data(&mut self) {
        self.primitives.clear();
        self.primitives.shrink_to_fit();
    }

    pub fn fit_matrix(&self) -> Mat4 {
        let size = self.max - self.min;
        let largest = size.max_element().max(1e-6);
        // Leave a small margin so the head and feet never touch the window edge.
        Mat4::from_scale(Vec3::splat(1.78 / largest))
            * Mat4::from_translation(-(self.min + self.max) * 0.5)
    }

    fn smooth01(x: f32) -> f32 {
        let p = x.clamp(0.0, 1.0);
        p * p * (3.0 - 2.0 * p)
    }

    fn ease(p: f32) -> f32 {
        Self::smooth01(p / 0.40)
    }

    /// Multi-stance anime/VTuber idle that smoothly morphs between three cute
    /// resting postures (graceful relaxed, soft VTuber front-poise, and playful
    /// curious hip-rest), layered with organic breathing, overlapping arm sway,
    /// contrapposto weight shift, and unhurried glances.
    fn apply_idle(&self, nodes: &mut [NodeData], t: f32) {
        fn glance(t: f32, period: f32, phase: f32) -> f32 {
            let local = (t / period + phase).rem_euclid(1.0) * period;
            if local < 0.14 {
                LoadedModel::smooth01(local / 0.14)
            } else if local < 1.60 {
                1.0
            } else if local < 2.15 {
                1.0 - LoadedModel::smooth01((local - 1.60) / 0.55)
            } else {
                0.0
            }
        }

        let b = &self.bones;

        // Smoothly cycle through 3 distinct cute idle stances (~11 s each) so she
        // never looks stuck in a single static posture.
        let cycle = (t / 33.0).rem_euclid(1.0) * 3.0;
        let stance_poise =
            Self::smooth01((cycle - 0.75) / 0.40) * (1.0 - Self::smooth01((cycle - 1.75) / 0.40));
        let stance_curious =
            Self::smooth01((cycle - 1.75) / 0.40) * (1.0 - Self::smooth01((cycle - 2.75) / 0.35));

        // Layered anime breathing with an occasional gentle deep sigh.
        let deep_sigh = ((t * 0.43 + 0.6).sin().max(0.0)).powf(6.0);
        let breath = (t * 1.12).sin() * (0.76 + 0.24 * (t * 0.13 + 0.7).sin()) + deep_sigh * 0.48;
        let breath_lag = ((t - 0.18) * 1.12).sin() * 0.80 + deep_sigh * 0.36;

        // Feminine contrapposto sway + cute micro-bounce.
        let weight =
            (0.20 + 0.56 * (t * 0.34 + 0.3).sin() + 0.28 * (t * 0.11 + 1.9).sin()).clamp(-1.0, 1.0);
        let weight_lag = (0.20
            + 0.56 * ((t - 0.22) * 0.34 + 0.3).sin()
            + 0.28 * ((t - 0.22) * 0.11 + 1.9).sin())
        .clamp(-1.0, 1.0);
        let drift = 0.58 * (t * 0.16 + 1.4).sin() + 0.42 * (t * 0.053).sin();
        let arm_l = 0.55 * (t * 0.52 + 0.2).sin() + 0.45 * (t * 0.21 + 2.2).sin();
        let arm_r = 0.55 * (t * 0.47 + 1.6).sin() + 0.45 * (t * 0.19 + 0.4).sin();
        let look = 0.85 * glance(t, 6.8, 0.11) - 0.70 * glance(t, 10.9, 0.63)
            + 0.40 * glance(t, 5.1, 0.41);

        // Spine & breathing wave with head stabilization.
        self.rotate_opt(nodes, b.spine, 0, 0.015 + breath * 0.022);
        self.rotate_opt(nodes, b.spine1, 0, breath * 0.016);
        self.rotate_opt(nodes, b.neck, 0, -breath * 0.008);
        self.rotate_opt(nodes, b.head, 0, -breath * 0.010);

        // Pelvis contrapposto + counter-rotated ribcage & playful head tilt.
        self.rotate_opt(nodes, b.pelvis, 2, weight * 0.044);
        self.rotate_opt(nodes, b.pelvis, 1, weight * 0.040 + stance_curious * 0.05);
        self.rotate_opt(nodes, b.spine, 2, -weight * 0.032);
        self.rotate_opt(nodes, b.spine, 1, -weight * 0.030 - stance_curious * 0.03);
        self.rotate_opt(nodes, b.spine1, 2, -weight_lag * 0.016 + breath * 0.006);
        self.rotate_opt(
            nodes,
            b.head,
            2,
            0.024 + weight_lag * 0.022 + stance_curious * 0.065 - stance_poise * 0.035,
        );

        // Soft anime knees with subtle hip weight transfer (feet remain planted).
        let bend_l = 0.042 + 0.028 * (0.5 + 0.5 * weight);
        let bend_r = 0.034 + 0.028 * (0.5 - 0.5 * weight);
        for (thigh, calf, foot, bend, side) in [
            (b.l_thigh, b.l_calf, b.l_foot, bend_l, 1.0),
            (b.r_thigh, b.r_calf, b.r_foot, bend_r, -1.0),
        ] {
            self.rotate_opt(nodes, thigh, 0, -bend * 0.52);
            self.rotate_opt(nodes, thigh, 2, 0.014 * side);
            self.rotate_opt(nodes, calf, 0, bend);
            self.rotate_opt(nodes, foot, 0, -bend * 0.48);
        }

        // Relaxed shoulders + morphing between the 3 cute VTuber arm stances.
        self.rotate_opt(
            nodes,
            b.l_clavicle,
            2,
            -0.055 + breath * 0.016 + stance_poise * 0.020,
        );
        self.rotate_opt(
            nodes,
            b.r_clavicle,
            2,
            0.055 - breath * 0.016 - stance_poise * 0.020 - stance_curious * 0.030,
        );

        // Left arm: relaxed drape -> soft front-poise bend -> slight counterbalance.
        self.rotate_opt(
            nodes,
            b.l_upper_arm,
            2,
            -0.285 + breath * 0.016 + weight_lag * 0.014 + stance_poise * 0.05,
        );
        self.rotate_opt(
            nodes,
            b.l_upper_arm,
            0,
            -0.055 - stance_poise * 0.22 + arm_l * 0.032,
        );
        self.rotate_opt(nodes, b.l_upper_arm, 1, -0.09 - stance_poise * 0.18);
        self.rotate_opt(
            nodes,
            b.l_forearm,
            0,
            -0.20 - stance_poise * 0.42 - breath_lag * 0.022 + arm_l * 0.024,
        );
        self.rotate_opt(nodes, b.l_forearm, 2, 0.06 + stance_poise * 0.16);
        self.rotate_opt(
            nodes,
            b.l_hand,
            2,
            0.06 + arm_l * 0.036 + stance_poise * 0.12,
        );
        self.rotate_opt(nodes, b.l_hand, 0, -0.05 + breath_lag * 0.020);

        // Right arm: relaxed drape -> front-poise -> playful hand-on-hip/curious rest.
        self.rotate_opt(
            nodes,
            b.r_upper_arm,
            2,
            0.295
                - breath * 0.016
                - weight_lag * 0.014
                - stance_poise * 0.05
                - stance_curious * 0.18,
        );
        self.rotate_opt(
            nodes,
            b.r_upper_arm,
            0,
            -0.030 - stance_poise * 0.24 - stance_curious * 0.14 - arm_r * 0.030,
        );
        self.rotate_opt(
            nodes,
            b.r_upper_arm,
            1,
            0.09 + stance_poise * 0.18 + stance_curious * 0.22,
        );
        self.rotate_opt(
            nodes,
            b.r_forearm,
            0,
            -0.17
                - stance_poise * 0.46
                - stance_curious * 0.58
                - breath_lag * 0.020
                - arm_r * 0.022,
        );
        self.rotate_opt(
            nodes,
            b.r_forearm,
            2,
            -0.06 - stance_poise * 0.16 + stance_curious * 0.22,
        );
        self.rotate_opt(
            nodes,
            b.r_hand,
            2,
            -0.06 - arm_r * 0.036 - stance_poise * 0.12,
        );
        self.rotate_opt(nodes, b.r_hand, 0, -0.04 + breath_lag * 0.020);

        // Resting head drift + curious glances.
        self.rotate_opt(nodes, b.neck, 1, drift * 0.026 + look * 0.048);
        self.rotate_opt(
            nodes,
            b.head,
            1,
            drift * 0.068 + look * 0.130 - stance_curious * 0.07,
        );
        self.rotate_opt(nodes, b.head, 0, drift * 0.012 - look * 0.018);
        self.rotate_opt(nodes, b.head, 2, drift * 0.018 - look * 0.028);
    }

    /// Physical reactions when the user drags the overlay or pets the character.
    pub fn apply_interaction(&self, nodes: &mut [NodeData], interaction: InteractionMotion) {
        let b = &self.bones;
        let drag = interaction.drag_amount.clamp(0.0, 1.0);
        if drag > 1e-4 {
            let tx = interaction.drag_tilt.x.clamp(-1.0, 1.0);
            let ty = interaction.drag_tilt.y.clamp(-1.0, 1.0);
            self.rotate_opt(nodes, b.pelvis, 2, -tx * 0.18 * drag);
            self.rotate_opt(nodes, b.spine, 2, -tx * 0.11 * drag);
            self.rotate_opt(nodes, b.head, 2, tx * 0.11 * drag);
            self.rotate_opt(nodes, b.spine, 0, ty * 0.10 * drag);
            self.rotate_opt(nodes, b.head, 0, -ty * 0.07 * drag);

            // Cute dangling legs when carried.
            let dangle = 0.22 * drag;
            self.rotate_opt(nodes, b.l_thigh, 0, -dangle * 0.55 + ty * 0.14 * drag);
            self.rotate_opt(nodes, b.r_thigh, 0, -dangle * 0.42 + ty * 0.14 * drag);
            self.rotate_opt(nodes, b.l_thigh, 2, tx * 0.16 * drag);
            self.rotate_opt(nodes, b.r_thigh, 2, tx * 0.16 * drag);
            self.rotate_opt(nodes, b.l_calf, 0, dangle * 1.20);
            self.rotate_opt(nodes, b.r_calf, 0, dangle * 0.95);
            self.rotate_opt(nodes, b.l_foot, 0, dangle * 0.48);
            self.rotate_opt(nodes, b.r_foot, 0, dangle * 0.48);

            // Arms lift slightly in cute surprise/balance.
            self.rotate_opt(nodes, b.l_upper_arm, 2, 0.28 * drag - tx * 0.12 * drag);
            self.rotate_opt(nodes, b.r_upper_arm, 2, -0.28 * drag - tx * 0.12 * drag);
            self.rotate_opt(nodes, b.l_forearm, 0, -0.35 * drag);
            self.rotate_opt(nodes, b.r_forearm, 0, -0.35 * drag);
        }

        let pet = interaction.pet_bounce.clamp(-1.0, 1.0);
        if pet.abs() > 1e-4 {
            self.rotate_opt(nodes, b.head, 0, pet * 0.11);
            self.rotate_opt(nodes, b.head, 2, pet * 0.095);
            self.rotate_opt(nodes, b.neck, 0, pet * 0.038);
            self.rotate_opt(nodes, b.spine1, 0, pet * 0.025);
            self.rotate_opt(nodes, b.l_clavicle, 2, -pet * 0.032);
            self.rotate_opt(nodes, b.r_clavicle, 2, pet * 0.032);
        }
    }

    /// Light, bouncy anime stroll (feminine hip sway, crisp knee lift, relaxed bent elbows).
    fn apply_walk(&self, nodes: &mut [NodeData], p: f32) -> Vec3 {
        let b = &self.bones;
        let ease = Self::ease(p);
        let c = p * std::f32::consts::TAU * 1.05;
        let s = c.sin();
        let cs = c.cos();

        let thigh = 0.52 * ease;
        let knee = 0.92 * ease;
        let arm = 0.36 * ease;

        let l_thigh = -thigh * cs;
        let r_thigh = thigh * cs;
        self.rotate_opt(nodes, b.l_thigh, 0, l_thigh);
        self.rotate_opt(nodes, b.r_thigh, 0, r_thigh);
        self.rotate_opt(nodes, b.l_thigh, 2, 0.05 * ease);
        self.rotate_opt(nodes, b.r_thigh, 2, -0.05 * ease);

        let l_knee = knee * (-s).max(0.0).powf(1.25);
        let r_knee = knee * s.max(0.0).powf(1.25);
        self.rotate_opt(nodes, b.l_calf, 0, l_knee);
        self.rotate_opt(nodes, b.r_calf, 0, r_knee);

        self.rotate_opt(nodes, b.l_foot, 0, l_thigh * 0.42 + l_knee * 0.32);
        self.rotate_opt(nodes, b.r_foot, 0, r_thigh * 0.42 + r_knee * 0.32);

        // Feminine hip sway + counter-twisted ribcage + upbeat head bob.
        self.rotate_opt(nodes, b.pelvis, 1, -0.095 * ease * cs);
        self.rotate_opt(nodes, b.pelvis, 2, 0.060 * ease * s);
        self.rotate_opt(nodes, b.spine, 1, 0.070 * ease * cs);
        self.rotate_opt(nodes, b.spine, 2, -0.035 * ease * s);
        self.rotate_opt(nodes, b.spine1, 1, 0.042 * ease * cs);
        self.rotate_opt(nodes, b.spine, 0, 0.045 * ease);
        self.rotate_opt(nodes, b.neck, 1, -0.020 * ease * cs);
        self.rotate_opt(nodes, b.head, 1, -0.025 * ease * cs);
        self.rotate_opt(nodes, b.head, 0, (-0.025 + 0.022 * (2.0 * c).cos()) * ease);
        self.rotate_opt(nodes, b.head, 2, -0.030 * ease * s);

        // Soft bent-elbow anime arm swing with wrist follow-through.
        let arm_lag = (c - 0.35).cos();
        self.rotate_opt(nodes, b.l_clavicle, 2, -0.04 * ease);
        self.rotate_opt(nodes, b.r_clavicle, 2, 0.04 * ease);
        self.rotate_opt(nodes, b.l_upper_arm, 0, arm * cs - 0.06 * ease);
        self.rotate_opt(nodes, b.r_upper_arm, 0, -arm * cs - 0.06 * ease);
        self.rotate_opt(nodes, b.l_upper_arm, 2, -0.26 * ease);
        self.rotate_opt(nodes, b.r_upper_arm, 2, 0.26 * ease);
        self.rotate_opt(
            nodes,
            b.l_forearm,
            0,
            (-0.34 - 0.14 * (-arm_lag).max(0.0)) * ease,
        );
        self.rotate_opt(
            nodes,
            b.r_forearm,
            0,
            (-0.34 - 0.14 * arm_lag.max(0.0)) * ease,
        );
        self.rotate_opt(nodes, b.l_hand, 2, 0.08 * ease * arm_lag);
        self.rotate_opt(nodes, b.r_hand, 2, -0.08 * ease * arm_lag);

        Vec3::new(
            0.022 * ease * s,
            (0.008 - 0.022 * (2.0 * c).cos()) * ease,
            0.0,
        )
    }

    /// Enthusiastic anime greeting wave with overlapping forearm/wrist lag,
    /// hip counter-tilt, cute knee bounce, and supporting left-hand poise.
    fn apply_wave(&self, nodes: &mut [NodeData], p: f32) -> Vec3 {
        let b = &self.bones;
        let ease = Self::ease(p);
        let freq = 7.4;
        let wave_arm = (p * freq).sin();
        let wave_fore = (p * freq - 0.55).sin();
        let wave_hand = (p * freq - 1.05).sin();
        let bounce = (p * freq * 0.5).cos();

        // Raise right arm high beside head with lively overlapping swing.
        self.rotate_opt(nodes, b.r_clavicle, 2, -0.18 * ease);
        self.rotate_opt(nodes, b.r_upper_arm, 2, (-1.82 + wave_arm * 0.10) * ease);
        self.rotate_opt(nodes, b.r_upper_arm, 0, -0.22 * ease);
        self.rotate_opt(nodes, b.r_upper_arm, 1, 0.28 * ease);
        self.rotate_opt(nodes, b.r_forearm, 2, (-0.72 + wave_fore * 0.36) * ease);
        self.rotate_opt(nodes, b.r_forearm, 0, -0.18 * ease);
        self.rotate_opt(nodes, b.r_hand, 2, wave_hand * 0.32 * ease);
        self.rotate_opt(nodes, b.r_hand, 0, -0.08 * ease);

        // Left arm rests gracefully near the waist for an anime silhouette.
        self.rotate_opt(nodes, b.l_upper_arm, 2, -0.14 * ease);
        self.rotate_opt(nodes, b.l_upper_arm, 0, -0.14 * ease);
        self.rotate_opt(nodes, b.l_forearm, 0, -0.45 * ease);
        self.rotate_opt(nodes, b.l_forearm, 2, -0.22 * ease);
        self.rotate_opt(nodes, b.l_hand, 2, -0.10 * ease);

        // Cheerful lean & playful head tilt synced to the wave.
        self.rotate_opt(nodes, b.pelvis, 2, -0.045 * ease);
        self.rotate_opt(nodes, b.spine, 2, 0.080 * ease);
        self.rotate_opt(nodes, b.spine1, 2, 0.055 * ease);
        self.rotate_opt(nodes, b.neck, 2, 0.050 * ease);
        self.rotate_opt(nodes, b.head, 2, (0.115 + wave_fore * 0.042) * ease);
        self.rotate_opt(nodes, b.head, 1, -0.08 * ease);
        self.rotate_opt(nodes, b.head, 0, -0.03 * ease);

        // Soft knee bounce with the greeting.
        let knee = (0.04 + 0.035 * (0.5 - 0.5 * bounce)) * ease;
        self.rotate_opt(nodes, b.l_thigh, 0, -knee * 0.5);
        self.rotate_opt(nodes, b.r_thigh, 0, -knee * 0.5);
        self.rotate_opt(nodes, b.l_calf, 0, knee);
        self.rotate_opt(nodes, b.r_calf, 0, knee);
        self.rotate_opt(nodes, b.l_foot, 0, -knee * 0.5);
        self.rotate_opt(nodes, b.r_foot, 0, -knee * 0.5);

        Vec3::new(
            0.012 * ease * wave_arm,
            0.010 * ease * (0.5 + 0.5 * bounce),
            0.0,
        )
    }

    /// Cute anime idol groove: rhythmic hip pop, double-bounce knees, alternating
    /// cross-chest to open-high idol arm choreography, and playful head nods.
    fn apply_dance(&self, nodes: &mut [NodeData], p: f32) -> Vec3 {
        let b = &self.bones;
        let ease = Self::ease(p);
        let beat = p * std::f32::consts::TAU * 1.35;
        let s = beat.sin();
        let cs = beat.cos();
        let bounce = (beat * 2.0).cos();
        let lag = (beat - 0.45).sin();

        // Expressive hip pop & torso counter-twist.
        self.rotate_opt(nodes, b.pelvis, 2, 0.15 * ease * s);
        self.rotate_opt(nodes, b.pelvis, 1, 0.16 * ease * cs);
        self.rotate_opt(nodes, b.spine, 1, -0.12 * ease * cs);
        self.rotate_opt(nodes, b.spine, 2, -0.095 * ease * s);
        self.rotate_opt(nodes, b.spine1, 1, -0.07 * ease * cs);
        self.rotate_opt(nodes, b.spine1, 0, 0.04 * ease * (0.5 - 0.5 * bounce));

        // Bouncy idol head groove.
        self.rotate_opt(nodes, b.neck, 2, -0.04 * ease * lag);
        self.rotate_opt(nodes, b.head, 1, 0.11 * ease * s);
        self.rotate_opt(nodes, b.head, 0, 0.065 * ease * bounce);
        self.rotate_opt(nodes, b.head, 2, -0.12 * ease * lag);

        // Rhythmic weight transfer & double-bounce knees.
        let knee_l = (0.14 + 0.22 * (0.5 - 0.5 * bounce) + 0.12 * (0.5 - 0.5 * s)) * ease;
        let knee_r = (0.14 + 0.22 * (0.5 - 0.5 * bounce) + 0.12 * (0.5 + 0.5 * s)) * ease;
        self.rotate_opt(nodes, b.l_thigh, 0, -knee_l * 0.52);
        self.rotate_opt(nodes, b.r_thigh, 0, -knee_r * 0.52);
        self.rotate_opt(nodes, b.l_thigh, 2, 0.08 * ease * (0.5 + 0.5 * s));
        self.rotate_opt(nodes, b.r_thigh, 2, -0.08 * ease * (0.5 - 0.5 * s));
        self.rotate_opt(nodes, b.l_calf, 0, knee_l);
        self.rotate_opt(nodes, b.r_calf, 0, knee_r);
        self.rotate_opt(nodes, b.l_foot, 0, -knee_l * 0.45);
        self.rotate_opt(nodes, b.r_foot, 0, -knee_r * 0.45);

        // Idol arm choreography: one arm arcs gracefully up-outward while the
        // other tucks cutely in front of the chest, alternating on the beat.
        let open_l = Self::smooth01(0.5 + 0.65 * s) * ease;
        let open_r = Self::smooth01(0.5 - 0.65 * s) * ease;
        let tuck_l = (1.0 - Self::smooth01(0.5 + 0.65 * s)) * ease;
        let tuck_r = (1.0 - Self::smooth01(0.5 - 0.65 * s)) * ease;

        self.rotate_opt(nodes, b.l_clavicle, 2, 0.14 * open_l);
        self.rotate_opt(nodes, b.r_clavicle, 2, -0.14 * open_r);

        // Left arm
        self.rotate_opt(nodes, b.l_upper_arm, 0, -1.35 * open_l - 0.45 * tuck_l);
        self.rotate_opt(nodes, b.l_upper_arm, 2, 0.85 * open_l - 0.12 * tuck_l);
        self.rotate_opt(nodes, b.l_upper_arm, 1, -0.25 * open_l - 0.35 * tuck_l);
        self.rotate_opt(nodes, b.l_forearm, 0, -0.45 * open_l - 1.15 * tuck_l);
        self.rotate_opt(nodes, b.l_forearm, 2, 0.25 * open_l + 0.30 * tuck_l);
        self.rotate_opt(nodes, b.l_hand, 2, (0.28 * lag) * ease);

        // Right arm
        self.rotate_opt(nodes, b.r_upper_arm, 0, -1.35 * open_r - 0.45 * tuck_r);
        self.rotate_opt(nodes, b.r_upper_arm, 2, -0.85 * open_r + 0.12 * tuck_r);
        self.rotate_opt(nodes, b.r_upper_arm, 1, 0.25 * open_r + 0.35 * tuck_r);
        self.rotate_opt(nodes, b.r_forearm, 0, -0.45 * open_r - 1.15 * tuck_r);
        self.rotate_opt(nodes, b.r_forearm, 2, -0.25 * open_r - 0.30 * tuck_r);
        self.rotate_opt(nodes, b.r_hand, 2, (-0.28 * lag) * ease);

        Vec3::new(
            0.048 * ease * s,
            (0.036 * (0.5 - 0.5 * bounce) - 0.012) * ease,
            0.0,
        )
    }

    /// Curious anime peek: gentle upper-body turn left and right while one hand
    /// rises playfully near the chin in a thoughtful "hmm?" pose.
    fn apply_look_around(&self, nodes: &mut [NodeData], p: f32) {
        let b = &self.bones;
        let ease = Self::ease(p);
        let look = (p * 1.45).sin();
        let look_lag = (p * 1.45 - 0.35).sin();
        let lean = (p * 0.95).sin();

        self.rotate_opt(nodes, b.pelvis, 1, look * 0.08 * ease);
        self.rotate_opt(nodes, b.spine, 1, look * 0.10 * ease);
        self.rotate_opt(nodes, b.spine, 0, (0.045 + 0.025 * lean.abs()) * ease);
        self.rotate_opt(nodes, b.spine1, 1, look * 0.12 * ease);
        self.rotate_opt(nodes, b.neck, 1, look * 0.16 * ease);
        self.rotate_opt(nodes, b.head, 1, look * 0.46 * ease);
        self.rotate_opt(nodes, b.head, 0, (-0.03 + 0.045 * lean) * ease);
        self.rotate_opt(nodes, b.head, 2, (0.10 * look_lag) * ease);

        // Right hand lifts softly near chin/collarbone in a curious anime pose.
        self.rotate_opt(nodes, b.r_clavicle, 2, -0.05 * ease);
        self.rotate_opt(nodes, b.r_upper_arm, 0, -0.58 * ease);
        self.rotate_opt(nodes, b.r_upper_arm, 2, -0.08 * ease);
        self.rotate_opt(nodes, b.r_upper_arm, 1, 0.38 * ease);
        self.rotate_opt(nodes, b.r_forearm, 0, -1.25 * ease);
        self.rotate_opt(nodes, b.r_forearm, 2, 0.18 * ease);
        self.rotate_opt(nodes, b.r_hand, 0, (-0.12 + 0.08 * look_lag) * ease);
    }

    /// VTuber expressive talking motion: alternating soft hand gestures in front
    /// of the chest, syllable-paced head nods, and warm forward engagement.
    fn apply_talk(&self, nodes: &mut [NodeData], p: f32) {
        let b = &self.bones;
        let ease = Self::ease(p);
        let phrase = (p * 2.4).sin();
        let accent = (p * 4.6 + 0.7).sin();
        let nod = (p * 5.8).sin() * (0.4 + 0.6 * ((p * 1.4).sin() * 0.5 + 0.5));

        // Subtle enthusiastic lean toward the user + expressive nods.
        self.rotate_opt(nodes, b.spine, 0, 0.032 * ease);
        self.rotate_opt(nodes, b.spine1, 2, 0.035 * phrase * ease);
        self.rotate_opt(nodes, b.neck, 0, 0.020 * nod * ease);
        self.rotate_opt(nodes, b.head, 0, (0.048 * nod - 0.015) * ease);
        self.rotate_opt(nodes, b.head, 2, (0.075 * phrase) * ease);
        self.rotate_opt(nodes, b.head, 1, (0.060 * (p * 1.5 + 0.4).sin()) * ease);

        // Alternating open-palm VTuber hand gestures.
        let gest_l = (0.5 + 0.5 * phrase) * ease;
        let gest_r = (0.5 - 0.5 * phrase) * ease;
        self.rotate_opt(nodes, b.l_upper_arm, 0, (-0.28 - 0.24 * gest_l) * ease);
        self.rotate_opt(nodes, b.l_upper_arm, 2, (0.08 + 0.10 * gest_l) * ease);
        self.rotate_opt(nodes, b.l_upper_arm, 1, -0.22 * ease);
        self.rotate_opt(
            nodes,
            b.l_forearm,
            0,
            (-0.62 - 0.38 * gest_l + 0.10 * accent * gest_l) * ease,
        );
        self.rotate_opt(nodes, b.l_hand, 2, (0.16 + 0.14 * accent) * gest_l);

        self.rotate_opt(nodes, b.r_upper_arm, 0, (-0.28 - 0.24 * gest_r) * ease);
        self.rotate_opt(nodes, b.r_upper_arm, 2, (-0.08 - 0.10 * gest_r) * ease);
        self.rotate_opt(nodes, b.r_upper_arm, 1, 0.22 * ease);
        self.rotate_opt(
            nodes,
            b.r_forearm,
            0,
            (-0.62 - 0.38 * gest_r - 0.10 * accent * gest_r) * ease,
        );
        self.rotate_opt(nodes, b.r_hand, 2, (-0.16 - 0.14 * accent) * gest_r);
    }

    /// Joyful anime cheer: energetic mini-hops with knee squash-and-stretch,
    /// both arms thrown happily overhead in a "yay!" pose with lively wrist shakes.
    fn apply_cheer(&self, nodes: &mut [NodeData], p: f32) -> Vec3 {
        let b = &self.bones;
        let ease = Self::ease(p);
        let cycle = (p * 2.1).rem_euclid(1.0);
        // Quick crouch anticipation -> snappy hop -> soft cushioned landing.
        let hop = if cycle < 0.18 {
            -0.35 * (cycle / 0.18 * std::f32::consts::PI).sin()
        } else if cycle < 0.62 {
            ((cycle - 0.18) / 0.44 * std::f32::consts::PI).sin()
        } else {
            -0.25 * ((cycle - 0.62) / 0.38 * std::f32::consts::PI).sin()
        };
        let shake = (p * 11.5).sin();
        let shake_lag = (p * 11.5 - 0.6).sin();

        // Both arms cheer overhead!
        self.rotate_opt(nodes, b.l_clavicle, 2, 0.20 * ease);
        self.rotate_opt(nodes, b.r_clavicle, 2, -0.20 * ease);
        self.rotate_opt(nodes, b.l_upper_arm, 2, (1.88 + 0.10 * shake) * ease);
        self.rotate_opt(nodes, b.r_upper_arm, 2, (-1.88 + 0.10 * shake) * ease);
        self.rotate_opt(nodes, b.l_upper_arm, 0, -0.35 * ease);
        self.rotate_opt(nodes, b.r_upper_arm, 0, -0.35 * ease);
        self.rotate_opt(nodes, b.l_forearm, 0, (-0.28 + 0.14 * shake_lag) * ease);
        self.rotate_opt(nodes, b.r_forearm, 0, (-0.28 - 0.14 * shake_lag) * ease);
        self.rotate_opt(nodes, b.l_hand, 2, 0.28 * shake_lag * ease);
        self.rotate_opt(nodes, b.r_hand, 2, -0.28 * shake_lag * ease);

        // Chest opens up joyfully.
        self.rotate_opt(nodes, b.spine, 0, (-0.06 - 0.03 * hop.max(0.0)) * ease);
        self.rotate_opt(nodes, b.spine1, 0, -0.05 * ease);
        self.rotate_opt(nodes, b.head, 0, (-0.09 - 0.04 * hop.max(0.0)) * ease);
        self.rotate_opt(nodes, b.head, 2, 0.075 * (p * 3.8).sin() * ease);

        // Knee crouch on anticipation/landing, cute tuck in mid-air.
        let crouch = (-hop).max(0.0);
        let air = hop.max(0.0);
        let knee = (0.08 + 0.42 * crouch + 0.28 * air) * ease;
        self.rotate_opt(nodes, b.l_thigh, 0, (-knee * 0.55 - 0.10 * air) * ease);
        self.rotate_opt(nodes, b.r_thigh, 0, (-knee * 0.55 - 0.06 * air) * ease);
        self.rotate_opt(nodes, b.l_calf, 0, knee);
        self.rotate_opt(nodes, b.r_calf, 0, knee);
        self.rotate_opt(nodes, b.l_foot, 0, (-knee * 0.45 + 0.26 * air) * ease);
        self.rotate_opt(nodes, b.r_foot, 0, (-knee * 0.45 + 0.26 * air) * ease);

        Vec3::new(0.0, (0.075 * air - 0.025 * crouch) * ease, 0.0)
    }

    /// Cute slow anime stretch: arms rise gently overhead, spine arches softly
    /// during a deep inhale, then relaxes smoothly back down.
    fn apply_stretch(&self, nodes: &mut [NodeData], p: f32) -> Vec3 {
        let b = &self.bones;
        let u = (p / 4.2).clamp(0.0, 1.0);
        let stretch = if u < 0.34 {
            Self::smooth01(u / 0.34)
        } else if u < 0.68 {
            1.0
        } else {
            1.0 - Self::smooth01((u - 0.68) / 0.32)
        };
        let sway = (p * 2.2).sin() * stretch;

        self.rotate_opt(nodes, b.l_clavicle, 2, 0.24 * stretch);
        self.rotate_opt(nodes, b.r_clavicle, 2, -0.24 * stretch);
        self.rotate_opt(nodes, b.l_upper_arm, 0, -2.35 * stretch);
        self.rotate_opt(nodes, b.r_upper_arm, 0, -2.35 * stretch);
        self.rotate_opt(nodes, b.l_upper_arm, 2, (0.55 + 0.08 * sway) * stretch);
        self.rotate_opt(nodes, b.r_upper_arm, 2, (-0.55 + 0.08 * sway) * stretch);
        self.rotate_opt(nodes, b.l_forearm, 0, -0.22 * stretch);
        self.rotate_opt(nodes, b.r_forearm, 0, -0.22 * stretch);
        self.rotate_opt(nodes, b.l_hand, 0, -0.24 * stretch);
        self.rotate_opt(nodes, b.r_hand, 0, -0.24 * stretch);

        // Gentle back arch & tilted head enjoying the stretch.
        self.rotate_opt(nodes, b.spine, 0, -0.10 * stretch);
        self.rotate_opt(nodes, b.spine1, 0, -0.09 * stretch);
        self.rotate_opt(nodes, b.spine1, 2, 0.06 * sway);
        self.rotate_opt(nodes, b.neck, 0, -0.08 * stretch);
        self.rotate_opt(nodes, b.head, 0, -0.11 * stretch);
        self.rotate_opt(nodes, b.head, 2, 0.09 * sway);

        Vec3::new(0.0, 0.022 * stretch, 0.0)
    }

    /// Bashful anime shy pose: hands clasped softly near chest/waist, shoulders
    /// tucked slightly, pigeon-toed cute knees, gentle fidget sway.
    fn apply_shy(&self, nodes: &mut [NodeData], p: f32) {
        let b = &self.bones;
        let ease = Self::ease(p);
        let fidget = (p * 2.6).sin();
        let micro = (p * 5.2 + 0.9).sin();

        // Slight inward shy posture + gentle sway.
        self.rotate_opt(nodes, b.pelvis, 1, 0.07 * fidget * ease);
        self.rotate_opt(nodes, b.spine, 0, 0.055 * ease);
        self.rotate_opt(nodes, b.spine, 2, 0.045 * fidget * ease);
        self.rotate_opt(nodes, b.head, 0, 0.095 * ease);
        self.rotate_opt(nodes, b.head, 2, (0.11 + 0.03 * fidget) * ease);
        self.rotate_opt(nodes, b.head, 1, (0.12 + 0.04 * fidget) * ease);

        // Cute tucked shoulders and both hands folded shyly in front of torso.
        self.rotate_opt(nodes, b.l_clavicle, 2, 0.065 * ease);
        self.rotate_opt(nodes, b.r_clavicle, 2, -0.065 * ease);
        self.rotate_opt(nodes, b.l_upper_arm, 0, -0.44 * ease);
        self.rotate_opt(nodes, b.r_upper_arm, 0, -0.44 * ease);
        self.rotate_opt(nodes, b.l_upper_arm, 2, -0.26 * ease);
        self.rotate_opt(nodes, b.r_upper_arm, 2, 0.26 * ease);
        self.rotate_opt(nodes, b.l_upper_arm, 1, -0.48 * ease);
        self.rotate_opt(nodes, b.r_upper_arm, 1, 0.42 * ease);
        self.rotate_opt(nodes, b.l_forearm, 0, (-0.75 + 0.05 * micro) * ease);
        self.rotate_opt(nodes, b.r_forearm, 0, (-1.02 - 0.05 * micro) * ease);
        self.rotate_opt(nodes, b.l_forearm, 2, 0.65 * ease);
        self.rotate_opt(nodes, b.r_forearm, 2, -0.26 * ease);
        self.rotate_opt(nodes, b.l_hand, 2, (0.14 + 0.08 * micro) * ease);
        self.rotate_opt(nodes, b.r_hand, 2, (-0.14 - 0.08 * micro) * ease);

        // Subtle cute pigeon-toed knee stance.
        self.rotate_opt(nodes, b.l_thigh, 1, -0.08 * ease);
        self.rotate_opt(nodes, b.r_thigh, 1, 0.08 * ease);
        self.rotate_opt(nodes, b.l_calf, 0, 0.08 * ease);
        self.rotate_opt(nodes, b.r_calf, 0, 0.08 * ease);
    }

    /// Apply a single spring-damped, angle-clamped head/neck pose (combining
    /// cursor gaze, expression accent, and pet nod without stacking rotations).
    pub fn apply_head_pose(&self, nodes: &mut [NodeData], head_angles: Vec3) {
        let pitch = head_angles.x.clamp(-0.18, 0.24);
        let yaw = head_angles.y.clamp(-0.46, 0.46);
        let roll = head_angles.z.clamp(-0.20, 0.20);
        let b = &self.bones;
        // Distribute naturally across upper spine, neck, and head (12% / 26% / 62%).
        self.rotate_opt(nodes, b.spine1, 1, yaw * 0.12);
        self.rotate_opt(nodes, b.neck, 1, yaw * 0.26);
        self.rotate_opt(nodes, b.head, 1, yaw * 0.62);
        self.rotate_opt(nodes, b.neck, 0, pitch * 0.28);
        self.rotate_opt(nodes, b.head, 0, pitch * 0.72);
        self.rotate_opt(nodes, b.neck, 2, roll * 0.25);
        self.rotate_opt(nodes, b.head, 2, roll * 0.75);
    }

    fn find_clip(&self, name: &str) -> Option<usize> {
        self.clip_names.iter().position(|n| n == name)
    }

    /// Sample a single action's local node pose into `out_nodes`.
    /// Prefers real motion-capture clips retargeted onto Aemeath's skeleton,
    /// falling back to procedural choreography if libraries are absent.
    pub fn sample_action_pose_into(
        &self,
        t: f32,
        action: super::animation::ActionState,
        external: Option<&super::retarget::RetargetSet>,
        out_nodes: &mut Vec<NodeData>,
    ) -> Vec3 {
        use super::animation::Action;
        out_nodes.clear();
        out_nodes.extend_from_slice(&self.nodes);

        let channels = self.clips.first().unwrap_or(&self.channels);
        let duration = self
            .clip_durations
            .first()
            .copied()
            .unwrap_or(self.duration)
            .max(0.001);
        let base_time = t.rem_euclid(duration);
        apply_channels(out_nodes, channels, base_time);

        let p = action.phase.max(0.0);
        let sample_phase = if matches!(action.action, Action::Idle) {
            t
        } else {
            p
        };
        if external.is_some_and(|clips| clips.apply(action.action, sample_phase, out_nodes)) {
            return Vec3::ZERO;
        }

        if let Some(clip_idx) = self.find_clip(action.action.clip_name()) {
            let clip_dur = self
                .clip_durations
                .get(clip_idx)
                .copied()
                .unwrap_or(1.0)
                .max(0.001);
            apply_channels(
                out_nodes,
                &self.clips[clip_idx],
                sample_phase.rem_euclid(clip_dur),
            );
            return Vec3::ZERO;
        }

        match action.action {
            Action::Idle => {
                self.apply_idle(out_nodes, t);
                Vec3::ZERO
            }
            Action::Walk => self.apply_walk(out_nodes, p),
            Action::Wave => {
                self.apply_idle(out_nodes, t);
                self.apply_wave(out_nodes, p)
            }
            Action::Dance => {
                self.apply_idle(out_nodes, t);
                self.apply_dance(out_nodes, p)
            }
            Action::LookAround => {
                self.apply_idle(out_nodes, t);
                self.apply_look_around(out_nodes, p);
                Vec3::ZERO
            }
            Action::Talk => {
                self.apply_idle(out_nodes, t);
                self.apply_talk(out_nodes, p);
                Vec3::ZERO
            }
            Action::Cheer => {
                self.apply_idle(out_nodes, t);
                self.apply_cheer(out_nodes, p)
            }
            Action::Stretch => {
                self.apply_idle(out_nodes, t);
                self.apply_stretch(out_nodes, p)
            }
            Action::Shy => {
                self.apply_idle(out_nodes, t);
                self.apply_shy(out_nodes, p);
                Vec3::ZERO
            }
        }
    }

    /// Apply smooth head/neck pose, physical drag/pet interaction, and subtle
    /// facial bone accents on top of the crossfaded base pose.
    pub fn apply_overlays(
        &self,
        nodes: &mut [NodeData],
        t: f32,
        head_angles: Vec3,
        interaction: InteractionMotion,
        expressions: &[(super::animation::Expression, f32)],
    ) {
        self.apply_interaction(nodes, interaction);
        self.apply_head_pose(nodes, head_angles);
        for &(expression, amount) in expressions {
            self.apply_expression(nodes, expression, amount, t);
        }
    }

    /// Blend two local poses cleanly in TRS space (Vec3::lerp + shortest-arc Quat::slerp),
    /// preventing the limb shrinkage and shear caused by linear matrix column interpolation.
    pub fn blend_nodes(from: &[NodeData], to: &mut [NodeData], weight: f32) {
        let w = weight.clamp(0.0, 1.0);
        for (a, b) in from.iter().zip(to.iter_mut()) {
            b.translation = a.translation.lerp(b.translation, w);
            b.scale = a.scale.lerp(b.scale, w);
            // Ensure shortest-arc quaternion interpolation.
            let target_rot = if a.rotation.dot(b.rotation) < 0.0 {
                -b.rotation
            } else {
                b.rotation
            };
            b.rotation = a.rotation.slerp(target_rot, w).normalize();
        }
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
    let (clips, clip_durations, clip_names, duration) = read_clips(&doc, &buffers);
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
            // Read up to 8 glTF morph targets (position deltas). Skip allocation
            // for primitives whose morph deltas are all zero (e.g. cloth/hair).
            let mut morph_deltas: Vec<[f32; 4]> = Vec::new();
            let mut morph_target_count: u32 = 0;
            let mut any_nonzero_morph = false;
            for (pos_deltas, _, _) in r.read_morph_targets().take(8) {
                morph_target_count += 1;
                if let Some(iter) = pos_deltas {
                    for d in iter {
                        if d[0].abs() > 1e-6 || d[1].abs() > 1e-6 || d[2].abs() > 1e-6 {
                            any_nonzero_morph = true;
                        }
                        morph_deltas.push([d[0], d[1], d[2], 0.0]);
                    }
                } else {
                    morph_deltas.resize(morph_deltas.len() + pos.len(), [0.0; 4]);
                }
            }
            if !any_nonzero_morph {
                morph_deltas.clear();
                morph_target_count = 0;
            }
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
                morph_deltas,
                morph_target_count,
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
    let node_lookup: HashMap<String, usize> = node_names
        .iter()
        .enumerate()
        .filter(|(_, name)| !name.is_empty())
        .map(|(idx, name)| (name.clone(), idx))
        .collect();
    let bones = HumanoidBones::resolve(&node_lookup);
    let topo_order = build_topo_order(&nodes);
    let has_facial_morphs = primitives.iter().any(|p| p.morph_target_count > 0);
    if has_facial_morphs {
        tracing::info!(
            "loaded glTF morph targets ({} primitive(s) active) and {} animation clip(s)",
            primitives
                .iter()
                .filter(|p| p.morph_target_count > 0)
                .count(),
            clips.len()
        );
    }
    Ok(LoadedModel {
        primitives,
        min,
        max,
        nodes,
        node_names,
        node_lookup,
        bones,
        topo_order,
        joints,
        inverse_bind,
        channels,
        clips,
        clip_durations,
        clip_names,
        bone_axes,
        duration,
        mesh_node,
        mesh_bind_world,
    })
}
