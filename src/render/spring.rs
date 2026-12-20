//! Real-time secondary-motion spring physics for hair, skirt, and ribbon bone chains.
//!
//! Instead of driving cloth and hair with fixed sine waves, each dynamic bone
//! tracks a virtual tip point in model space using damped Verlet integration.
//! When the head turns, the character walks, or the user drags the overlay,
//! inertia naturally swings the chains and propagates waves down to the tips.

use glam::{Mat4, Quat, Vec3};

use super::gltf_loader::NodeData;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChainKind {
    Hair,
    Skirt,
    Ribbon,
}

impl ChainKind {
    fn classify(name: &str) -> Option<Self> {
        if name.starts_with("Bone_Hair") {
            Some(Self::Hair)
        } else if name.starts_with("Bone_Skirt") {
            Some(Self::Skirt)
        } else if name.starts_with("Bone_Piao") {
            Some(Self::Ribbon)
        } else {
            None
        }
    }

    fn params(self, depth: u32) -> (f32, f32, f32, f32) {
        // (stiffness, damping, gravity_weight, max_angle_rad)
        // Chains can be 5-8 segments deep, so keeping per-segment max_angle tight
        // produces a graceful cumulative arc without hair floating sideways.
        let tip_factor = (depth as f32 * 0.12).min(0.40);
        match self {
            Self::Hair => (
                42.0 * (1.0 - tip_factor * 0.30),
                0.82,
                0.05,
                0.09 + tip_factor * 0.08,
            ),
            Self::Skirt => (
                48.0 * (1.0 - tip_factor * 0.25),
                0.84,
                0.04,
                0.08 + tip_factor * 0.06,
            ),
            Self::Ribbon => (
                32.0 * (1.0 - tip_factor * 0.30),
                0.80,
                0.06,
                0.13 + tip_factor * 0.09,
            ),
        }
    }
}

struct SpringBone {
    node: usize,
    parent: Option<usize>,
    /// Rest-pose direction from this bone toward its child (or extended from parent),
    /// stored in this bone's local space.
    local_tip: Vec3,
    bone_length: f32,
    stiffness: f32,
    damping: f32,
    gravity: f32,
    max_angle: f32,
    phase: f32,
    /// Current and previous simulated tip positions in character model space.
    curr_tip: Vec3,
    prev_tip: Vec3,
    initialized: bool,
}

/// Manages all dynamic secondary-motion chains for the active skeleton.
pub struct SpringSolver {
    /// Topological evaluation order for all nodes (parents before children).
    topo_order: Vec<usize>,
    bones: Vec<SpringBone>,
    /// Reusable scratch world-transform buffer to avoid per-frame allocations.
    world_scratch: Vec<Mat4>,
}

impl SpringSolver {
    /// Discover all hair, skirt, and ribbon chains from the model skeleton.
    pub fn from_skeleton(nodes: &[NodeData], node_names: &[String]) -> Self {
        let topo_order = build_topo_order(nodes);
        let mut rest_world = vec![Mat4::IDENTITY; nodes.len()];
        compute_world_mats(nodes, &topo_order, &mut rest_world);

        // Find primary child for each node to derive accurate bone lengths and tip axes.
        let mut first_child: Vec<Option<usize>> = vec![None; nodes.len()];
        for (idx, node) in nodes.iter().enumerate() {
            if let Some(parent) = node.parent
                && first_child[parent].is_none()
            {
                first_child[parent] = Some(idx);
            }
        }

        // Compute depth along each dynamic chain in topological order.
        let mut chain_depth = vec![0u32; nodes.len()];
        let mut bones = Vec::new();
        for &idx in &topo_order {
            let Some(kind) = ChainKind::classify(&node_names[idx]) else {
                continue;
            };
            let parent = nodes[idx].parent;
            let depth = parent
                .filter(|&p| ChainKind::classify(&node_names[p]) == Some(kind))
                .map(|p| chain_depth[p] + 1)
                .unwrap_or(0);
            chain_depth[idx] = depth;

            let world_pos = rest_world[idx].w_axis.truncate();
            let inv_world = rest_world[idx].inverse();

            let tip_world = if let Some(child) = first_child[idx] {
                rest_world[child].w_axis.truncate()
            } else if let Some(p) = parent {
                let p_pos = rest_world[p].w_axis.truncate();
                let dir = (world_pos - p_pos).normalize_or_zero();
                let fallback_dir = if dir.length_squared() > 0.25 {
                    dir
                } else {
                    Vec3::NEG_Y
                };
                world_pos + fallback_dir * 0.08
            } else {
                world_pos + Vec3::NEG_Y * 0.08
            };

            let offset_world = tip_world - world_pos;
            let raw_len = offset_world.length();
            let bone_length = raw_len.clamp(0.035, 0.28);
            let local_tip = if raw_len > 1e-5 {
                let dir_world = offset_world / raw_len;
                let dir_local = inv_world.transform_vector3(dir_world).normalize_or_zero();
                if dir_local.length_squared() > 0.25 {
                    dir_local * bone_length
                } else {
                    Vec3::NEG_Y * bone_length
                }
            } else {
                Vec3::NEG_Y * bone_length
            };

            let (stiffness, damping, gravity, max_angle) = kind.params(depth);
            bones.push(SpringBone {
                node: idx,
                parent,
                local_tip,
                bone_length,
                stiffness,
                damping,
                gravity,
                max_angle,
                phase: idx as f32 * 0.73,
                curr_tip: tip_world,
                prev_tip: tip_world,
                initialized: false,
            });
        }

        tracing::info!("spring solver initialized: {} dynamic bone(s)", bones.len());
        Self {
            topo_order,
            bones,
            world_scratch: vec![Mat4::IDENTITY; nodes.len()],
        }
    }

    #[cfg(test)]
    pub fn bone_count(&self) -> usize {
        self.bones.len()
    }

    /// Reset all simulated tips to the current pose on the next step (e.g. after teleport).
    pub fn reset(&mut self) {
        for bone in &mut self.bones {
            bone.initialized = false;
        }
    }

    /// Step all spring bones forward by `dt` seconds and write the resulting
    /// local rotations back into `nodes`.
    ///
    /// `external_accel` is an acceleration vector in model space (e.g. from
    /// dragging the overlay, walking inertia, or a gentle ambient breeze).
    pub fn step(
        &mut self,
        nodes: &mut [NodeData],
        dt: f32,
        time: f32,
        energy: f32,
        external_accel: Vec3,
    ) {
        if self.bones.is_empty() || nodes.len() != self.world_scratch.len() {
            return;
        }

        // First compute the animated (un-simulated) world matrices for the skeleton.
        compute_world_mats(nodes, &self.topo_order, &mut self.world_scratch);

        let dt = dt.clamp(0.0, 0.05);
        // If dt is zero (first frame or paused), just snap tips to rest positions.
        let sub_dt = if dt > 1e-5 { dt } else { 0.0 };

        // Gentle ambient air drift so hair and ribbons stay delicately alive even when still.
        let breeze_amp = 0.022 * energy.clamp(0.5, 2.2);

        for bone in &mut self.bones {
            let parent_world = bone
                .parent
                .map(|p| self.world_scratch[p])
                .unwrap_or(Mat4::IDENTITY);
            let node = &nodes[bone.node];
            let rest_local =
                Mat4::from_scale_rotation_translation(node.scale, node.rotation, node.translation);
            let rest_world = parent_world * rest_local;
            let head_pos = rest_world.w_axis.truncate();
            let rest_tip = rest_world.transform_point3(bone.local_tip);

            if !bone.initialized || sub_dt <= 0.0 {
                bone.curr_tip = rest_tip;
                bone.prev_tip = rest_tip;
                bone.initialized = true;
                self.world_scratch[bone.node] = rest_world;
                continue;
            }

            // Verlet integration with exponential frame-rate-independent damping.
            let damping_factor = bone.damping.powf(sub_dt * 60.0);
            let vel = (bone.curr_tip - bone.prev_tip) * damping_factor;

            // Gentle per-chain phase-shifted breeze + gravity + external inertia.
            let p = time * 1.15 + bone.phase;
            let breeze = Vec3::new(
                p.sin() * breeze_amp,
                (p * 0.67 + 1.1).sin() * breeze_amp * 0.22,
                (p * 0.83 + 2.3).cos() * breeze_amp * 0.65,
            );
            let spring_force = (rest_tip - bone.curr_tip) * bone.stiffness;
            let gravity_force = Vec3::NEG_Y * bone.gravity;
            let accel = spring_force + gravity_force + external_accel + breeze;

            let next_tip = bone.curr_tip + vel + accel * (sub_dt * sub_dt);

            // Project onto the sphere of radius `bone_length` around `head_pos`.
            let rest_dir = (rest_tip - head_pos).normalize_or_zero();
            let mut sim_dir = (next_tip - head_pos).normalize_or_zero();
            if sim_dir.length_squared() < 0.25 || rest_dir.length_squared() < 0.25 {
                sim_dir = rest_dir;
            }

            // Clamp maximum angular deviation from the animated rest direction so
            // hair/skirt never clip aggressively into the body.
            let dot = rest_dir.dot(sim_dir).clamp(-1.0, 1.0);
            let angle = dot.acos();
            if angle > bone.max_angle && angle > 1e-5 {
                let axis = rest_dir.cross(sim_dir).normalize_or_zero();
                if axis.length_squared() > 0.25 {
                    sim_dir = (Quat::from_axis_angle(axis, bone.max_angle) * rest_dir)
                        .normalize_or_zero();
                } else {
                    sim_dir = rest_dir;
                }
            }

            let clamped_tip = head_pos + sim_dir * bone.bone_length;
            bone.prev_tip = bone.curr_tip;
            bone.curr_tip = clamped_tip;

            // Convert world-space swing from `rest_dir` to `sim_dir` into a local rotation delta.
            let world_swing = Quat::from_rotation_arc(rest_dir, sim_dir);
            let (_, parent_rot, _) = parent_world.to_scale_rotation_translation();
            let local_swing = (parent_rot.inverse() * world_swing * parent_rot).normalize();
            let new_rot = (local_swing * nodes[bone.node].rotation).normalize();
            nodes[bone.node].rotation = new_rot;

            // Update this bone's world matrix immediately so children inherit the swung parent!
            let updated_local = Mat4::from_scale_rotation_translation(
                nodes[bone.node].scale,
                new_rot,
                nodes[bone.node].translation,
            );
            self.world_scratch[bone.node] = parent_world * updated_local;
        }
    }
}

/// Build a topological node order (every parent appears before its children).
pub fn build_topo_order(nodes: &[NodeData]) -> Vec<usize> {
    let mut order = Vec::with_capacity(nodes.len());
    let mut visited = vec![false; nodes.len()];
    fn visit(idx: usize, nodes: &[NodeData], visited: &mut [bool], order: &mut Vec<usize>) {
        if visited[idx] {
            return;
        }
        if let Some(parent) = nodes[idx].parent {
            visit(parent, nodes, visited, order);
        }
        visited[idx] = true;
        order.push(idx);
    }
    for i in 0..nodes.len() {
        visit(i, nodes, &mut visited, &mut order);
    }
    order
}

/// Compute world matrices in one flat topological pass (zero recursion, zero allocations).
pub fn compute_world_mats(nodes: &[NodeData], topo_order: &[usize], world: &mut [Mat4]) {
    for &i in topo_order {
        let n = &nodes[i];
        let local = Mat4::from_scale_rotation_translation(n.scale, n.rotation, n.translation);
        world[i] = match n.parent {
            Some(p) => world[p] * local,
            None => local,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain_fixture() -> (Vec<NodeData>, Vec<String>) {
        let nodes = vec![
            NodeData {
                parent: None,
                translation: Vec3::ZERO,
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            },
            NodeData {
                parent: Some(0),
                translation: Vec3::new(0.0, -0.1, 0.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            },
            NodeData {
                parent: Some(1),
                translation: Vec3::new(0.0, -0.1, 0.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            },
        ];
        let names = vec![
            "Bip001Head".to_owned(),
            "Bone_Hair001_M".to_owned(),
            "Bone_Hair002_M".to_owned(),
        ];
        (nodes, names)
    }

    #[test]
    fn spring_reacts_to_external_force_and_clamps_angle() {
        let (base_nodes, names) = chain_fixture();
        let mut solver = SpringSolver::from_skeleton(&base_nodes, &names);
        assert_eq!(solver.bone_count(), 2);

        let mut nodes = base_nodes.clone();
        // Initialize on first step
        solver.step(&mut nodes, 0.0, 0.0, 1.0, Vec3::ZERO);

        // Apply strong sideways impulse (like dragging window fast)
        for step in 1..=20 {
            nodes = base_nodes.clone();
            solver.step(
                &mut nodes,
                1.0 / 60.0,
                step as f32 / 60.0,
                1.0,
                Vec3::new(18.0, 0.0, 0.0),
            );
        }

        // Bones must have rotated away from identity, yet stayed bounded.
        let angle = nodes[1].rotation.angle_between(Quat::IDENTITY);
        assert!(
            angle > 0.03,
            "expected visible spring deflection, got {angle}"
        );
        assert!(angle <= 0.16, "expected clamped angle, got {angle}");
    }

    #[test]
    fn spring_settles_smoothly_when_force_stops() {
        let (base_nodes, names) = chain_fixture();
        let mut solver = SpringSolver::from_skeleton(&base_nodes, &names);
        let mut nodes = base_nodes.clone();
        solver.step(&mut nodes, 0.0, 0.0, 1.0, Vec3::ZERO);

        // Kick once
        nodes = base_nodes.clone();
        solver.step(&mut nodes, 1.0 / 60.0, 0.02, 1.0, Vec3::new(15.0, 0.0, 0.0));
        let kicked = nodes[1].rotation.angle_between(Quat::IDENTITY);

        // Let it damp out
        for step in 0..180 {
            nodes = base_nodes.clone();
            solver.step(
                &mut nodes,
                1.0 / 60.0,
                0.05 + step as f32 / 60.0,
                0.0,
                Vec3::ZERO,
            );
        }
        let settled = nodes[1].rotation.angle_between(Quat::IDENTITY);
        assert!(
            settled < kicked || settled < 0.05,
            "expected spring to damp down: kicked={kicked}, settled={settled}"
        );
    }
}
