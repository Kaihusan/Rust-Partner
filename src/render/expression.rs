//! Procedural facial-bone accents that complement the 3D glTF morph targets
//! (eyelids, lashes, brows) and cheek blush shader.
//!
//! Head/neck rotations are intentionally NOT applied here; they are routed
//! through the single spring-damped head controller in `Renderer` so head
//! pitch/yaw/roll never stack awkwardly across idle, gestures, and expressions.

use glam::{Quat, Vec3};

use super::animation::Expression;
use super::gltf_loader::{LoadedModel, NodeData};

impl LoadedModel {
    #[inline]
    fn facial_index(&self, name: &str) -> Option<usize> {
        self.node_lookup.get(name).copied()
    }

    fn facial_translate(&self, nodes: &mut [NodeData], name: &str, delta: Vec3) {
        if delta.length_squared() < 1e-12 {
            return;
        }
        let Some(index) = self.facial_index(name) else {
            return;
        };
        let axes = self.bone_axes[index];
        let local = axes[0] * delta.x + axes[1] * delta.y + axes[2] * delta.z;
        nodes[index].translation += local;
    }

    fn facial_rotate(&self, nodes: &mut [NodeData], name: &str, axis: usize, angle: f32) {
        if angle.abs() < 1e-6 {
            return;
        }
        let Some(index) = self.facial_index(name) else {
            return;
        };
        let q = Quat::from_axis_angle(self.bone_axes[index][axis], angle);
        nodes[index].rotation = (q * nodes[index].rotation).normalize();
    }

    /// Tiny asymmetric micro-motion on mouth corners so the face stays softly alive.
    fn facial_micro(&self, nodes: &mut [NodeData], t: f32, amount: f32) {
        let slow = (t * 0.67).sin() * amount;
        let slower = (t * 0.31 + 1.7).sin() * amount;
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_01_L",
            Vec3::new(0.00018 * slow, 0.00022 * slow, 0.0),
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_02_R",
            Vec3::new(-0.00016 * slower, 0.00020 * slow, 0.0),
        );
    }

    pub fn apply_expression(
        &self,
        nodes: &mut [NodeData],
        expression: Expression,
        amount: f32,
        t: f32,
    ) {
        let a = amount.max(0.0);
        if a <= 1e-4 {
            return;
        }
        let micro = (1.0 - a * 0.5).clamp(0.0, 1.0);
        self.facial_micro(nodes, t, micro);

        match expression {
            Expression::Neutral => {}
            Expression::Smile => self.apply_smile(nodes, a),
            Expression::Surprise => self.apply_surprise(nodes, a),
            Expression::Sad => self.apply_sad(nodes, a),
            Expression::Angry => self.apply_angry(nodes, a),
            Expression::Affection => self.apply_affection(nodes, a),
            Expression::Thinking => self.apply_thinking(nodes, a),
            Expression::Wink => self.apply_wink(nodes, a),
            Expression::Sleepy => self.apply_sleepy(nodes, a, t),
            Expression::Shy => self.apply_expr_shy(nodes, a),
            Expression::Excited => self.apply_excited(nodes, a),
        }
    }

    fn apply_smile(&self, nodes: &mut [NodeData], a: f32) {
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_01_L",
            Vec3::new(0.0024, 0.0046, -0.0004) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_02_R",
            Vec3::new(-0.0024, 0.0046, -0.0004) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_03_M",
            Vec3::new(0.0, 0.0012, 0.0002) * a,
        );
        self.facial_rotate(nodes, "Facial_Mouth_a_01_L", 2, 0.18 * a);
        self.facial_rotate(nodes, "Facial_Mouth_a_02_R", 2, -0.18 * a);

        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_L",
            Vec3::new(0.0016, 0.0020, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_R",
            Vec3::new(-0.0016, 0.0020, 0.0) * a,
        );
        for (name, lift) in [
            ("Facial_Elbow_a_01_L", 0.0012),
            ("Facial_Elbow_a_02_R", 0.0012),
            ("Facial_Elbow_b_01_L", 0.0016),
            ("Facial_Elbow_b_02_R", 0.0016),
        ] {
            self.facial_translate(nodes, name, Vec3::new(0.0, lift * a, 0.0));
        }
    }

    fn apply_surprise(&self, nodes: &mut [NodeData], a: f32) {
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_03_M",
            Vec3::new(0.0, -0.0046, 0.0008) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_01_L",
            Vec3::new(-0.0008, -0.0012, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_02_R",
            Vec3::new(0.0008, -0.0012, 0.0) * a,
        );
        for (name, lift) in [
            ("Facial_Elbow_a_01_L", 0.0038),
            ("Facial_Elbow_a_02_R", 0.0038),
            ("Facial_Elbow_b_01_L", 0.0042),
            ("Facial_Elbow_b_02_R", 0.0042),
        ] {
            self.facial_translate(nodes, name, Vec3::new(0.0, lift * a, 0.0));
        }
    }

    fn apply_sad(&self, nodes: &mut [NodeData], a: f32) {
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_01_L",
            Vec3::new(-0.0010, -0.0036, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_02_R",
            Vec3::new(0.0010, -0.0036, 0.0) * a,
        );
        self.facial_rotate(nodes, "Facial_Mouth_a_01_L", 2, -0.18 * a);
        self.facial_rotate(nodes, "Facial_Mouth_a_02_R", 2, 0.18 * a);
        self.facial_translate(
            nodes,
            "Facial_Elbow_a_01_L",
            Vec3::new(0.0, 0.0024, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Elbow_a_02_R",
            Vec3::new(0.0, 0.0024, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Elbow_c_01_L",
            Vec3::new(0.0, -0.0020, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Elbow_c_02_R",
            Vec3::new(0.0, -0.0020, 0.0) * a,
        );
    }

    fn apply_angry(&self, nodes: &mut [NodeData], a: f32) {
        self.facial_translate(
            nodes,
            "Facial_Elbow_a_01_L",
            Vec3::new(-0.0012, -0.0030, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Elbow_a_02_R",
            Vec3::new(0.0012, -0.0030, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_01_L",
            Vec3::new(-0.0010, -0.0024, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_02_R",
            Vec3::new(0.0010, -0.0024, 0.0) * a,
        );
        self.facial_rotate(nodes, "Facial_Mouth_a_01_L", 2, -0.16 * a);
        self.facial_rotate(nodes, "Facial_Mouth_a_02_R", 2, 0.16 * a);
        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_L",
            Vec3::new(0.0014, 0.0014, 0.0010) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_R",
            Vec3::new(-0.0014, 0.0014, 0.0010) * a,
        );
    }

    fn apply_affection(&self, nodes: &mut [NodeData], a: f32) {
        self.apply_smile(nodes, a);
        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_L",
            Vec3::new(0.0012, 0.0018, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_R",
            Vec3::new(-0.0012, 0.0018, 0.0) * a,
        );
    }

    fn apply_thinking(&self, nodes: &mut [NodeData], a: f32) {
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_01_L",
            Vec3::new(0.0012, 0.0024, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_02_R",
            Vec3::new(0.0005, -0.0010, 0.0) * a,
        );
        self.facial_rotate(nodes, "Facial_Mouth_a_01_L", 2, 0.12 * a);
        self.facial_translate(
            nodes,
            "Facial_Elbow_b_01_L",
            Vec3::new(0.0, 0.0024, 0.0) * a,
        );
    }

    fn apply_wink(&self, nodes: &mut [NodeData], a: f32) {
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_01_L",
            Vec3::new(0.0028, 0.0048, -0.0004) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_02_R",
            Vec3::new(-0.0022, 0.0040, -0.0004) * a,
        );
        self.facial_rotate(nodes, "Facial_Mouth_a_01_L", 2, 0.20 * a);
        self.facial_rotate(nodes, "Facial_Mouth_a_02_R", 2, -0.16 * a);
        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_R",
            Vec3::new(-0.0014, 0.0024, 0.0) * a,
        );
    }

    fn apply_sleepy(&self, nodes: &mut [NodeData], a: f32, t: f32) {
        let yawn = ((t * 0.55).sin().max(0.0)).powf(4.0);
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_03_M",
            Vec3::new(0.0, (-0.0016 - 0.0028 * yawn) * a, 0.0004 * a),
        );
        for (name, drop) in [
            ("Facial_Elbow_b_01_L", -0.0018),
            ("Facial_Elbow_b_02_R", -0.0018),
        ] {
            self.facial_translate(nodes, name, Vec3::new(0.0, drop * a, 0.0));
        }
    }

    fn apply_expr_shy(&self, nodes: &mut [NodeData], a: f32) {
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_01_L",
            Vec3::new(0.0012, 0.0022, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_02_R",
            Vec3::new(-0.0012, 0.0022, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_L",
            Vec3::new(0.0016, 0.0018, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_R",
            Vec3::new(-0.0016, 0.0018, 0.0) * a,
        );
    }

    fn apply_excited(&self, nodes: &mut [NodeData], a: f32) {
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_01_L",
            Vec3::new(0.0030, 0.0050, -0.0004) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_02_R",
            Vec3::new(-0.0030, 0.0050, -0.0004) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_03_M",
            Vec3::new(0.0, -0.0032, 0.0006) * a,
        );
        self.facial_rotate(nodes, "Facial_Mouth_a_01_L", 2, 0.20 * a);
        self.facial_rotate(nodes, "Facial_Mouth_a_02_R", 2, -0.20 * a);
        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_L",
            Vec3::new(0.0018, 0.0024, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_R",
            Vec3::new(-0.0018, 0.0024, 0.0) * a,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::gltf_loader;
    use std::path::Path;

    fn model() -> Option<LoadedModel> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/models/aemeath_v2.glb");
        gltf_loader::load(&path).ok().or_else(|| {
            let fallback =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/models/aemeath_idle_hq.glb");
            gltf_loader::load(&fallback).ok()
        })
    }

    #[test]
    fn expressions_move_facial_bones() {
        let Some(model) = model() else {
            return;
        };
        let neutral = model.nodes.clone();
        for expression in [
            Expression::Smile,
            Expression::Surprise,
            Expression::Sad,
            Expression::Angry,
            Expression::Affection,
            Expression::Thinking,
            Expression::Wink,
            Expression::Sleepy,
            Expression::Shy,
            Expression::Excited,
        ] {
            let mut nodes = neutral.clone();
            model.apply_expression(&mut nodes, expression, 1.0, 0.5);
            let changed = nodes
                .iter()
                .zip(&neutral)
                .any(|(a, b)| a.translation != b.translation || a.rotation != b.rotation);
            assert!(changed, "{expression:?} did not change any bone");
        }
    }
}
