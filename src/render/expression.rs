//! Procedural facial expressions for rigs that only expose facial bones.
//!
//! Aemeath has no blendshapes, but it ships a small set of facial bones under
//! `Bip001Head` (mouth corners, brows, cheeks, and face lines). The idle clip
//! leaves those bones untouched, so we can drive them directly and blend
//! between expressions without touching the mesh.
//!
//! Translations are expressed in the character's rest-space axes. The head can
//! turn freely; because the facial bones are children of the head, a rest-space
//! translation still follows the face. Rotations use the same axis convention
//! as the rest of the procedural animation.

use glam::{Quat, Vec3};

use super::animation::Expression;
use super::gltf_loader::{LoadedModel, NodeData};

impl LoadedModel {
    fn facial_index(&self, name: &str) -> Option<usize> {
        self.node_names
            .iter()
            .position(|candidate| candidate == name)
    }

    /// Move a facial bone along a rest-space direction. The direction is
    /// converted into the bone's parent space, which is the head.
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

    /// Small asymmetric motion that keeps the face from looking frozen even
    /// when the character is neutral.
    fn facial_micro(&self, nodes: &mut [NodeData], t: f32, amount: f32) {
        let slow = (t * 0.63).sin();
        let slower = (t * 0.29 + 1.7).sin();
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_01_L",
            Vec3::new(0.00018 * slow, 0.00022 * slow, 0.0),
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_02_R",
            Vec3::new(-0.00015 * slower, 0.00020 * slow, 0.0),
        );
        self.facial_translate(
            nodes,
            "Facial_Elbow_a_01_L",
            Vec3::new(0.0, 0.00012 * slower, 0.0),
        );
        self.facial_translate(
            nodes,
            "Facial_Elbow_a_02_R",
            Vec3::new(0.0, 0.00010 * slow, 0.0),
        );
        self.facial_rotate(nodes, "Bip001Head", 2, 0.0015 * slower * amount);
    }

    pub fn apply_expression(
        &self,
        nodes: &mut [NodeData],
        expression: Expression,
        amount: f32,
        t: f32,
    ) {
        // Values above 1 are allowed for diagnostics; normal playback uses 0..1.
        let a = amount.max(0.0);
        if a <= 1e-4 {
            return;
        }
        let micro = (1.0 - a * 0.55).clamp(0.0, 1.0);
        self.facial_micro(nodes, t, micro);

        match expression {
            Expression::Neutral => {}
            Expression::Smile => self.apply_smile(nodes, a),
            Expression::Surprise => self.apply_surprise(nodes, a),
            Expression::Sad => self.apply_sad(nodes, a),
            Expression::Angry => self.apply_angry(nodes, a),
            Expression::Affection => self.apply_affection(nodes, a, t),
            Expression::Thinking => self.apply_thinking(nodes, a, t),
        }
    }

    fn apply_smile(&self, nodes: &mut [NodeData], a: f32) {
        // Mouth corners lift and spread. The tiny backward shift keeps the
        // corners from poking through the cheek surface.
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_01_L",
            Vec3::new(0.0022, 0.0044, -0.0004) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_02_R",
            Vec3::new(-0.0022, 0.0044, -0.0004) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_03_M",
            Vec3::new(0.0, 0.0012, 0.0002) * a,
        );
        self.facial_rotate(nodes, "Facial_Mouth_a_01_L", 2, 0.16 * a);
        self.facial_rotate(nodes, "Facial_Mouth_a_02_R", 2, -0.16 * a);

        // Cheeks rise with the smile.
        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_L",
            Vec3::new(0.0014, 0.0018, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_R",
            Vec3::new(-0.0014, 0.0018, 0.0) * a,
        );

        // Brows relax upward a little.
        for (name, lift) in [
            ("Facial_Elbow_a_01_L", 0.0010),
            ("Facial_Elbow_a_02_R", 0.0010),
            ("Facial_Elbow_b_01_L", 0.0014),
            ("Facial_Elbow_b_02_R", 0.0014),
            ("Facial_Elbow_c_01_L", 0.0009),
            ("Facial_Elbow_c_02_R", 0.0009),
        ] {
            self.facial_translate(nodes, name, Vec3::new(0.0, lift * a, 0.0));
        }
        for (name, lift) in [
            ("Facial_FaceLine_d_01_L", 0.0010),
            ("Facial_FaceLine_d_01_R", 0.0010),
            ("Facial_FaceLine_e_01_L", 0.0014),
            ("Facial_FaceLine_e_01_R", 0.0014),
        ] {
            self.facial_translate(nodes, name, Vec3::new(0.0, lift * a, 0.0));
        }

        // A tiny head tilt makes the smile feel directed at the user.
        self.facial_rotate(nodes, "Bip001Head", 2, 0.018 * a);
    }

    fn apply_surprise(&self, nodes: &mut [NodeData], a: f32) {
        // Jaw drops: the center mouth bone moves down and slightly forward.
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_03_M",
            Vec3::new(0.0, -0.0042, 0.0008) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_01_L",
            Vec3::new(-0.0007, -0.0010, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_02_R",
            Vec3::new(0.0007, -0.0010, 0.0) * a,
        );
        self.facial_rotate(nodes, "Facial_Mouth_a_01_L", 2, -0.07 * a);
        self.facial_rotate(nodes, "Facial_Mouth_a_02_R", 2, 0.07 * a);

        // Brows shoot up; the inner ends lift a touch more.
        for (name, lift) in [
            ("Facial_Elbow_a_01_L", 0.0048),
            ("Facial_Elbow_a_02_R", 0.0048),
            ("Facial_Elbow_b_01_L", 0.0052),
            ("Facial_Elbow_b_02_R", 0.0052),
            ("Facial_Elbow_c_01_L", 0.0036),
            ("Facial_Elbow_c_02_R", 0.0036),
        ] {
            self.facial_translate(nodes, name, Vec3::new(0.0, lift * a, 0.0));
        }
        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_L",
            Vec3::new(0.0, 0.0010, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_R",
            Vec3::new(0.0, 0.0010, 0.0) * a,
        );

        // Head pulls back slightly.
        self.facial_rotate(nodes, "Bip001Head", 0, -0.030 * a);
    }

    fn apply_sad(&self, nodes: &mut [NodeData], a: f32) {
        // Mouth corners fall and pull inward.
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_01_L",
            Vec3::new(-0.0009, -0.0034, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_02_R",
            Vec3::new(0.0009, -0.0034, 0.0) * a,
        );
        self.facial_rotate(nodes, "Facial_Mouth_a_01_L", 2, -0.18 * a);
        self.facial_rotate(nodes, "Facial_Mouth_a_02_R", 2, 0.18 * a);
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_03_M",
            Vec3::new(0.0, -0.0008, 0.0) * a,
        );

        // Inner brows up, outer brows down: the classic sad shape.
        self.facial_translate(
            nodes,
            "Facial_Elbow_a_01_L",
            Vec3::new(0.0, 0.0026, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Elbow_a_02_R",
            Vec3::new(0.0, 0.0026, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Elbow_b_01_L",
            Vec3::new(0.0, 0.0008, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Elbow_b_02_R",
            Vec3::new(0.0, 0.0008, 0.0) * a,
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
        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_L",
            Vec3::new(0.0, -0.0012, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_R",
            Vec3::new(0.0, -0.0012, 0.0) * a,
        );

        // Head and shoulders sink.
        self.facial_rotate(nodes, "Bip001Head", 0, 0.035 * a);
        self.facial_rotate(nodes, "Bip001Neck", 0, 0.018 * a);
        self.facial_rotate(nodes, "Bip001Spine1", 0, 0.010 * a);
    }

    fn apply_angry(&self, nodes: &mut [NodeData], a: f32) {
        // Brows slant down toward the nose: inner ends drop, outer ends rise.
        self.facial_translate(
            nodes,
            "Facial_Elbow_a_01_L",
            Vec3::new(-0.0012, -0.0034, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Elbow_a_02_R",
            Vec3::new(0.0012, -0.0034, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Elbow_b_01_L",
            Vec3::new(0.0, -0.0018, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Elbow_b_02_R",
            Vec3::new(0.0, -0.0018, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Elbow_c_01_L",
            Vec3::new(0.0, 0.0014, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Elbow_c_02_R",
            Vec3::new(0.0, 0.0014, 0.0) * a,
        );

        // Mouth corners pull down and inward; center presses up.
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_01_L",
            Vec3::new(-0.0010, -0.0022, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_02_R",
            Vec3::new(0.0010, -0.0022, 0.0) * a,
        );
        self.facial_rotate(nodes, "Facial_Mouth_a_01_L", 2, -0.14 * a);
        self.facial_rotate(nodes, "Facial_Mouth_a_02_R", 2, 0.14 * a);
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_03_M",
            Vec3::new(0.0, 0.0006, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_L",
            Vec3::new(0.0, 0.0014, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_R",
            Vec3::new(0.0, 0.0014, 0.0) * a,
        );
        self.facial_rotate(nodes, "Bip001Head", 0, 0.020 * a);
    }

    fn apply_affection(&self, nodes: &mut [NodeData], a: f32, t: f32) {
        self.apply_smile(nodes, a);
        // Stronger cheek lift, plus a happy little head tilt.
        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_L",
            Vec3::new(0.0012, 0.0016, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Cheek_a_01_R",
            Vec3::new(-0.0012, 0.0016, 0.0) * a,
        );
        let wiggle = (t * 2.4).sin();
        self.facial_rotate(nodes, "Bip001Head", 2, (0.045 + 0.012 * wiggle) * a);
        self.facial_rotate(nodes, "Bip001Head", 0, -0.012 * a);
    }

    fn apply_thinking(&self, nodes: &mut [NodeData], a: f32, t: f32) {
        // One mouth corner up, one brow raised, head tilted to the side.
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_01_L",
            Vec3::new(0.0010, 0.0022, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Mouth_a_02_R",
            Vec3::new(0.0004, -0.0010, 0.0) * a,
        );
        self.facial_rotate(nodes, "Facial_Mouth_a_01_L", 2, 0.10 * a);
        self.facial_translate(
            nodes,
            "Facial_Elbow_b_01_L",
            Vec3::new(0.0, 0.0020, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Elbow_c_01_L",
            Vec3::new(0.0, 0.0012, 0.0) * a,
        );
        self.facial_translate(
            nodes,
            "Facial_Elbow_a_02_R",
            Vec3::new(0.0, -0.0010, 0.0) * a,
        );
        let slow = (t * 0.8).sin();
        self.facial_rotate(nodes, "Bip001Head", 2, (0.050 + 0.010 * slow) * a);
        self.facial_rotate(nodes, "Bip001Head", 1, 0.025 * a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::gltf_loader;
    use std::path::Path;

    fn model() -> Option<LoadedModel> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/models/aemeath_idle_hq.glb");
        gltf_loader::load(&path).ok()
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
        ] {
            let mut nodes = neutral.clone();
            model.apply_expression(&mut nodes, expression, 1.0, 0.0);
            let changed = nodes
                .iter()
                .zip(&neutral)
                .any(|(a, b)| a.translation != b.translation || a.rotation != b.rotation);
            assert!(changed, "{expression:?} did not change any bone");
        }
    }
}
