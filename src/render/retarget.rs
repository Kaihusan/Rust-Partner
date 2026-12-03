//! Runtime retargeting of external animation-library clips onto the loaded
//! character's skeleton.
//!
//! The libraries use different bone names, rest poses, and proportions. For
//! each clip we sample the source skeleton once at its key times, transfer
//! world-space rotation deltas onto the target bones (aligning rest bone
//! directions first), and bake the result into target-local channels. Playback
//! then costs exactly the same as any other glTF clip.

use std::path::Path;

use anyhow::{Context, Result};
use glam::{Mat4, Quat, Vec3};

use super::animation::Action;
use super::gltf_loader::{self, AnimChannel, AnimValues, LoadedModel, NodeData, Rig};

#[derive(Clone, Copy, PartialEq, Eq)]
enum RigKind {
    Ual,
    Mixamo,
}

struct BoneRow {
    ual: &'static str,
    ual_child: &'static str,
    mixamo: &'static str,
    mixamo_child: &'static str,
    target: &'static str,
    target_child: &'static str,
}

/// Semantic bone chains shared by the UAL mannequin, Mixamo-style rigs, and
/// Aemeath. Children are used only to derive a stable bone direction for rest
/// alignment; an empty child means "use the parent -> bone direction".
const BONES: &[BoneRow] = &[
    BoneRow {
        ual: "DEF-hips",
        ual_child: "DEF-spine.001",
        mixamo: "mixamorig:Hips",
        mixamo_child: "mixamorig:Spine",
        target: "Bip001Pelvis",
        target_child: "Bip001Spine",
    },
    BoneRow {
        ual: "DEF-spine.001",
        ual_child: "DEF-spine.002",
        mixamo: "mixamorig:Spine",
        mixamo_child: "mixamorig:Spine1",
        target: "Bip001Spine",
        target_child: "Bip001Spine1",
    },
    BoneRow {
        ual: "DEF-spine.002",
        ual_child: "DEF-spine.003",
        mixamo: "mixamorig:Spine1",
        mixamo_child: "mixamorig:Spine2",
        target: "Bip001Spine1",
        target_child: "Bip001Spine2",
    },
    BoneRow {
        ual: "DEF-spine.003",
        ual_child: "DEF-neck",
        mixamo: "mixamorig:Spine2",
        mixamo_child: "mixamorig:Neck",
        target: "Bip001Spine2",
        target_child: "Bip001Neck",
    },
    BoneRow {
        ual: "DEF-neck",
        ual_child: "DEF-head",
        mixamo: "mixamorig:Neck",
        mixamo_child: "mixamorig:Head",
        target: "Bip001Neck",
        target_child: "Bip001Head",
    },
    BoneRow {
        ual: "DEF-head",
        ual_child: "",
        mixamo: "mixamorig:Head",
        mixamo_child: "",
        target: "Bip001Head",
        target_child: "",
    },
    BoneRow {
        ual: "DEF-shoulder.L",
        ual_child: "DEF-upper_arm.L",
        mixamo: "mixamorig:LeftShoulder",
        mixamo_child: "mixamorig:LeftArm",
        target: "Bip001LClavicle",
        target_child: "Bip001LUpperArm",
    },
    BoneRow {
        ual: "DEF-upper_arm.L",
        ual_child: "DEF-forearm.L",
        mixamo: "mixamorig:LeftArm",
        mixamo_child: "mixamorig:LeftForeArm",
        target: "Bip001LUpperArm",
        target_child: "Bip001LForearm",
    },
    BoneRow {
        ual: "DEF-forearm.L",
        ual_child: "DEF-hand.L",
        mixamo: "mixamorig:LeftForeArm",
        mixamo_child: "mixamorig:LeftHand",
        target: "Bip001LForearm",
        target_child: "Bip001LHand",
    },
    BoneRow {
        ual: "DEF-hand.L",
        ual_child: "",
        mixamo: "mixamorig:LeftHand",
        mixamo_child: "",
        target: "Bip001LHand",
        target_child: "",
    },
    BoneRow {
        ual: "DEF-shoulder.R",
        ual_child: "DEF-upper_arm.R",
        mixamo: "mixamorig:RightShoulder",
        mixamo_child: "mixamorig:RightArm",
        target: "Bip001RClavicle",
        target_child: "Bip001RUpperArm",
    },
    BoneRow {
        ual: "DEF-upper_arm.R",
        ual_child: "DEF-forearm.R",
        mixamo: "mixamorig:RightArm",
        mixamo_child: "mixamorig:RightForeArm",
        target: "Bip001RUpperArm",
        target_child: "Bip001RForearm",
    },
    BoneRow {
        ual: "DEF-forearm.R",
        ual_child: "DEF-hand.R",
        mixamo: "mixamorig:RightForeArm",
        mixamo_child: "mixamorig:RightHand",
        target: "Bip001RForearm",
        target_child: "Bip001RHand",
    },
    BoneRow {
        ual: "DEF-hand.R",
        ual_child: "",
        mixamo: "mixamorig:RightHand",
        mixamo_child: "",
        target: "Bip001RHand",
        target_child: "",
    },
    BoneRow {
        ual: "DEF-thigh.L",
        ual_child: "DEF-shin.L",
        mixamo: "mixamorig:LeftUpLeg",
        mixamo_child: "mixamorig:LeftLeg",
        target: "Bip001LThigh",
        target_child: "Bip001LCalf",
    },
    BoneRow {
        ual: "DEF-shin.L",
        ual_child: "DEF-foot.L",
        mixamo: "mixamorig:LeftLeg",
        mixamo_child: "mixamorig:LeftFoot",
        target: "Bip001LCalf",
        target_child: "Bip001LFoot",
    },
    BoneRow {
        ual: "DEF-foot.L",
        ual_child: "DEF-toe.L",
        mixamo: "mixamorig:LeftFoot",
        mixamo_child: "mixamorig:LeftToeBase",
        target: "Bip001LFoot",
        target_child: "Bip001LToe0",
    },
    BoneRow {
        ual: "DEF-toe.L",
        ual_child: "",
        mixamo: "mixamorig:LeftToeBase",
        mixamo_child: "",
        target: "Bip001LToe0",
        target_child: "",
    },
    BoneRow {
        ual: "DEF-thigh.R",
        ual_child: "DEF-shin.R",
        mixamo: "mixamorig:RightUpLeg",
        mixamo_child: "mixamorig:RightLeg",
        target: "Bip001RThigh",
        target_child: "Bip001RCalf",
    },
    BoneRow {
        ual: "DEF-shin.R",
        ual_child: "DEF-foot.R",
        mixamo: "mixamorig:RightLeg",
        mixamo_child: "mixamorig:RightFoot",
        target: "Bip001RCalf",
        target_child: "Bip001RFoot",
    },
    BoneRow {
        ual: "DEF-foot.R",
        ual_child: "DEF-toe.R",
        mixamo: "mixamorig:RightFoot",
        mixamo_child: "mixamorig:RightToeBase",
        target: "Bip001RFoot",
        target_child: "Bip001RToe0",
    },
    BoneRow {
        ual: "DEF-toe.R",
        ual_child: "",
        mixamo: "mixamorig:RightToeBase",
        mixamo_child: "",
        target: "Bip001RToe0",
        target_child: "",
    },
];

struct MappedBone {
    source: usize,
    source_child: Option<usize>,
    target: usize,
    target_parent: Option<usize>,
    source_rest_rotation: Quat,
    source_rest_direction: Vec3,
    target_rest_rotation: Quat,
    target_rest_direction: Vec3,
}

struct RetargetedClip {
    action: Action,
    duration: f32,
    channels: Vec<AnimChannel>,
}

pub struct RetargetSet {
    clips: Vec<RetargetedClip>,
}

impl RetargetSet {
    /// Load the animation libraries and bake every supported clip for
    /// `target`. Missing libraries or unmatched clips are skipped with a log
    /// message so a custom model still falls back to the procedural gestures.
    pub fn load(target: &LoadedModel, dir: &Path) -> Result<Self> {
        let ual = gltf_loader::load_rig(&dir.join("ual_animations.glb"))
            .context("loading UAL animation library")?;
        let vuena = gltf_loader::load_rig(&dir.join("vuena_wave.glb"))
            .context("loading wave animation library")?;

        let mut clips = Vec::new();
        add_clip(
            &mut clips,
            target,
            &ual,
            RigKind::Ual,
            "Walk_Loop",
            Action::Walk,
        );
        add_clip(
            &mut clips,
            target,
            &vuena,
            RigKind::Mixamo,
            "dance",
            Action::Dance,
        );
        add_clip(
            &mut clips,
            target,
            &vuena,
            RigKind::Mixamo,
            "wave",
            Action::Wave,
        );
        Ok(Self { clips })
    }

    /// Write this action's baked target-local channels into `nodes`. Returns
    /// false when the action has no external clip, so the caller can keep the
    /// procedural fallback.
    pub fn apply(&self, action: Action, phase: f32, nodes: &mut [NodeData]) -> bool {
        let Some(clip) = self.clips.iter().find(|clip| clip.action == action) else {
            return false;
        };
        let time = if clip.duration > 0.0 {
            phase.rem_euclid(clip.duration)
        } else {
            0.0
        };
        gltf_loader::apply_channels(nodes, &clip.channels, time);
        true
    }
}

fn add_clip(
    out: &mut Vec<RetargetedClip>,
    target: &LoadedModel,
    rig: &Rig,
    kind: RigKind,
    clip_name: &str,
    action: Action,
) {
    let Some(index) = rig.clip_names.iter().position(|name| name == clip_name) else {
        tracing::warn!("animation clip {clip_name} not found");
        return;
    };
    match retarget_clip(target, rig, kind, index) {
        Some(channels) => {
            let duration = rig.clip_durations[index];
            tracing::info!(
                "retargeted {clip_name} -> {action:?}: {duration:.2}s, {} channels",
                channels.len()
            );
            out.push(RetargetedClip {
                action,
                duration,
                channels,
            });
        }
        None => tracing::warn!("could not map bones for animation clip {clip_name}"),
    }
}

fn retarget_clip(
    target: &LoadedModel,
    rig: &Rig,
    kind: RigKind,
    clip_index: usize,
) -> Option<Vec<AnimChannel>> {
    let source_channels = rig.clips.get(clip_index)?;
    let source_rest_world = world_matrices(&rig.nodes);
    let source_rest_rotation = world_rotations(&rig.nodes);
    let target_rest_world = world_matrices(&target.nodes);
    let target_rest_rotation = world_rotations(&target.nodes);

    let source_name = |row: &BoneRow| match kind {
        RigKind::Ual => (row.ual, row.ual_child),
        RigKind::Mixamo => (row.mixamo, row.mixamo_child),
    };

    let mut mapped = Vec::new();
    for row in BONES {
        let (source_bone, source_child) = source_name(row);
        let Some(source) = find_bone(&rig.node_names, source_bone) else {
            continue;
        };
        let Some(target_bone) = find_bone(&target.node_names, row.target) else {
            continue;
        };
        let source_child = if source_child.is_empty() {
            None
        } else {
            find_bone(&rig.node_names, source_child)
        };
        let target_child = if row.target_child.is_empty() {
            None
        } else {
            find_bone(&target.node_names, row.target_child)
        };
        let source_dir = bone_direction(&source_rest_world, &rig.nodes, source, source_child);
        let target_dir =
            bone_direction(&target_rest_world, &target.nodes, target_bone, target_child);
        mapped.push(MappedBone {
            source,
            source_child,
            target: target_bone,
            target_parent: target.nodes[target_bone].parent,
            source_rest_rotation: source_rest_rotation[source],
            source_rest_direction: source_dir,
            target_rest_rotation: target_rest_rotation[target_bone],
            target_rest_direction: target_dir,
        });
    }
    if mapped.len() < BONES.len() / 2 {
        return None;
    }

    let source_hips = find_source(&rig.node_names, kind, "DEF-hips", "mixamorig:Hips");
    let target_hips = find_bone(&target.node_names, "Bip001Pelvis");
    let source_left_leg = find_source(&rig.node_names, kind, "DEF-thigh.L", "mixamorig:LeftUpLeg");
    let source_right_leg =
        find_source(&rig.node_names, kind, "DEF-thigh.R", "mixamorig:RightUpLeg");
    let target_left_leg = find_bone(&target.node_names, "Bip001LThigh");
    let target_right_leg = find_bone(&target.node_names, "Bip001RThigh");
    let source_left_foot = find_source(&rig.node_names, kind, "DEF-foot.L", "mixamorig:LeftFoot");
    let source_right_foot = find_source(&rig.node_names, kind, "DEF-foot.R", "mixamorig:RightFoot");
    let target_left_foot = find_bone(&target.node_names, "Bip001LFoot");
    let target_right_foot = find_bone(&target.node_names, "Bip001RFoot");

    let yaw = match (
        source_left_leg,
        source_right_leg,
        target_left_leg,
        target_right_leg,
    ) {
        (Some(sl), Some(sr), Some(tl), Some(tr)) => {
            let from = lateral_axis(&source_rest_world, sl, sr);
            let to = lateral_axis(&target_rest_world, tl, tr);
            Quat::from_rotation_arc(from, to)
        }
        _ => Quat::IDENTITY,
    };

    let translation_scale = match (
        source_hips,
        target_hips,
        source_left_foot,
        source_right_foot,
        target_left_foot,
        target_right_foot,
    ) {
        (Some(sh), Some(th), Some(sl), Some(sr), Some(tl), Some(tr)) => {
            let source_leg = leg_length(&source_rest_world, sh, sl, sr);
            let target_leg = leg_length(&target_rest_world, th, tl, tr);
            if source_leg > 1e-6 && target_leg > 1e-6 {
                target_leg / source_leg
            } else {
                1.0
            }
        }
        _ => 1.0,
    };

    let mut times: Vec<f32> = source_channels
        .iter()
        .flat_map(|channel| channel.times.iter().copied())
        .collect();
    times.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    times.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
    if times.is_empty() {
        return None;
    }

    let mut rotation_tracks: Vec<Vec<Quat>> = mapped
        .iter()
        .map(|_| Vec::with_capacity(times.len()))
        .collect();
    let mut hips_positions = Vec::with_capacity(times.len());
    let source_hips_position = source_hips.map(|i| source_rest_world[i].w_axis.truncate());
    let target_hips_position = target_hips.map(|i| target_rest_world[i].w_axis.truncate());
    let target_hips_parent_inverse = target_hips
        .and_then(|i| target.nodes[i].parent)
        .map(|parent| target_rest_world[parent].inverse())
        .unwrap_or(Mat4::IDENTITY);

    for &time in &times {
        let mut source_nodes = rig.nodes.clone();
        gltf_loader::apply_channels(&mut source_nodes, source_channels, time);
        let source_world = world_matrices(&source_nodes);
        let source_rotation = world_rotations(&source_nodes);

        // Start from the target rest pose; mapped parents are replaced in
        // top-down table order before their children are computed.
        let mut target_world_rotation = target_rest_rotation.clone();
        for (mapped_index, bone) in mapped.iter().enumerate() {
            let source_dir =
                bone_direction(&source_world, &source_nodes, bone.source, bone.source_child);
            let desired_dir = (yaw * source_dir).normalize_or_zero();
            let swing = if bone.target_rest_direction.length_squared() > 0.5
                && desired_dir.length_squared() > 0.5
            {
                Quat::from_rotation_arc(bone.target_rest_direction, desired_dir)
            } else {
                Quat::IDENTITY
            };
            let mut target_world = (swing * bone.target_rest_rotation).normalize();

            // Pelvis/spine/head keep the source's axial twist (hip yaw, chest
            // rotation). Limb twist is deliberately dropped: a T-pose source
            // carries a large artificial twist when its swing is decomposed,
            // which would roll the target limb mesh around its axis.
            let name = &target.node_names[bone.target];
            let twist_factor = match name.as_str() {
                "Bip001Pelvis" | "Bip001Spine" | "Bip001Spine1" | "Bip001Spine2" | "Bip001Neck"
                | "Bip001Head" => 1.0,
                _ => 0.0,
            };
            if twist_factor > 0.0 {
                let source_delta =
                    source_rotation[bone.source] * bone.source_rest_rotation.inverse();
                // Decompose the source's world delta into swing + twist about
                // the bone's own axis. For end bones like the head the
                // position-derived direction is parent-driven, so it cannot be
                // used to isolate the twist: the residual axis ends up almost
                // perpendicular and its sign flips mid-walk, snapping the head.
                // Rotating the rest direction by the delta yields the true
                // current bone axis instead.
                let rotated_rest_dir =
                    (source_delta * bone.source_rest_direction).normalize_or_zero();
                let source_swing =
                    Quat::from_rotation_arc(bone.source_rest_direction, rotated_rest_dir);
                let twist = (source_delta * source_swing.inverse()).normalize();
                // Project the twist onto its axis instead of calling
                // to_axis_angle(): the projected angle stays continuous as the
                // twist approaches zero, where the extracted axis is noise.
                let signed = 2.0
                    * Vec3::new(twist.x, twist.y, twist.z)
                        .dot(rotated_rest_dir)
                        .atan2(twist.w)
                    * twist_factor;
                if signed.abs() > 1e-4 {
                    target_world =
                        (Quat::from_axis_angle(desired_dir, signed) * target_world).normalize();
                }
            }
            let parent_rotation = bone
                .target_parent
                .map(|parent| target_world_rotation[parent])
                .unwrap_or(Quat::IDENTITY);
            let local = (parent_rotation.inverse() * target_world).normalize();
            target_world_rotation[bone.target] = target_world;
            rotation_tracks[mapped_index].push(local);
        }

        if let (Some(source_hips), Some(_), Some(source_rest), Some(target_rest)) = (
            source_hips,
            target_hips,
            source_hips_position,
            target_hips_position,
        ) {
            let delta =
                (source_world[source_hips].w_axis.truncate() - source_rest) * translation_scale;
            let target_position = target_rest + yaw * delta;
            hips_positions.push(target_hips_parent_inverse.transform_point3(target_position));
        }
    }

    for values in &mut rotation_tracks {
        for index in 1..values.len() {
            if values[index].dot(values[index - 1]) < 0.0 {
                values[index] = -values[index];
            }
        }
    }

    let mut channels = Vec::with_capacity(rotation_tracks.len() + 1);
    for (bone, values) in mapped.iter().zip(rotation_tracks) {
        channels.push(AnimChannel {
            node: bone.target,
            times: times.clone(),
            values: AnimValues::Rotation(values),
        });
    }
    if let Some(target_hips) = target_hips {
        if hips_positions.len() == times.len() {
            channels.push(AnimChannel {
                node: target_hips,
                times,
                values: AnimValues::Translation(hips_positions),
            });
        }
    }
    Some(channels)
}

fn find_bone(names: &[String], name: &str) -> Option<usize> {
    names.iter().position(|candidate| candidate == name)
}

fn find_source(names: &[String], kind: RigKind, ual: &str, mixamo: &str) -> Option<usize> {
    match kind {
        RigKind::Ual => find_bone(names, ual),
        RigKind::Mixamo => find_bone(names, mixamo),
    }
}

fn world_matrices(nodes: &[NodeData]) -> Vec<Mat4> {
    fn calculate(index: usize, nodes: &[NodeData], world: &mut [Mat4], done: &mut [bool]) -> Mat4 {
        if done[index] {
            return world[index];
        }
        let node = &nodes[index];
        let local =
            Mat4::from_scale_rotation_translation(node.scale, node.rotation, node.translation);
        world[index] = node
            .parent
            .map(|parent| calculate(parent, nodes, world, done) * local)
            .unwrap_or(local);
        done[index] = true;
        world[index]
    }
    let mut world = vec![Mat4::IDENTITY; nodes.len()];
    let mut done = vec![false; nodes.len()];
    for index in 0..nodes.len() {
        calculate(index, nodes, &mut world, &mut done);
    }
    world
}

fn world_rotations(nodes: &[NodeData]) -> Vec<Quat> {
    fn calculate(index: usize, nodes: &[NodeData], world: &mut [Quat], done: &mut [bool]) -> Quat {
        if done[index] {
            return world[index];
        }
        let rotation = match nodes[index].parent {
            Some(parent) => {
                (calculate(parent, nodes, world, done) * nodes[index].rotation).normalize()
            }
            None => nodes[index].rotation.normalize(),
        };
        world[index] = rotation;
        done[index] = true;
        rotation
    }
    let mut world = vec![Quat::IDENTITY; nodes.len()];
    let mut done = vec![false; nodes.len()];
    for index in 0..nodes.len() {
        calculate(index, nodes, &mut world, &mut done);
    }
    world
}

fn bone_direction(world: &[Mat4], nodes: &[NodeData], bone: usize, child: Option<usize>) -> Vec3 {
    let position = world[bone].w_axis.truncate();
    let direction = if let Some(child) = child {
        world[child].w_axis.truncate() - position
    } else if let Some(parent) = nodes[bone].parent {
        position - world[parent].w_axis.truncate()
    } else {
        Vec3::Y
    };
    let direction = direction.normalize_or_zero();
    if direction.length_squared() > 0.5 {
        direction
    } else {
        Vec3::Y
    }
}

fn lateral_axis(world: &[Mat4], left: usize, right: usize) -> Vec3 {
    let mut axis = world[left].w_axis.truncate() - world[right].w_axis.truncate();
    axis.y = 0.0;
    let axis = axis.normalize_or_zero();
    if axis.length_squared() > 0.5 {
        axis
    } else {
        Vec3::X
    }
}

fn leg_length(world: &[Mat4], hips: usize, left_foot: usize, right_foot: usize) -> f32 {
    let hip = world[hips].w_axis.y;
    let foot = (world[left_foot].w_axis.y + world[right_foot].w_axis.y) * 0.5;
    (hip - foot).abs()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The walk clip must not make the spine or head snap between keys. A
    /// swing-twist sign flip used to turn the head ~11-14 degrees in a single
    /// frame around t=0.375s and t=1.083s.
    #[test]
    fn walk_axial_chain_stays_smooth() {
        let target = gltf_loader::load(Path::new("assets/models/aemeath_idle_hq.glb")).unwrap();
        let rig = gltf_loader::load_rig(Path::new("assets/animations/ual_animations.glb")).unwrap();
        let index = rig
            .clip_names
            .iter()
            .position(|name| name == "Walk_Loop")
            .unwrap();
        let channels = retarget_clip(&target, &rig, RigKind::Ual, index).unwrap();

        let bones = [
            "Bip001Pelvis",
            "Bip001Spine",
            "Bip001Spine1",
            "Bip001Spine2",
            "Bip001Neck",
            "Bip001Head",
        ];
        let indices: Vec<usize> = bones
            .iter()
            .map(|name| find_bone(&target.node_names, name).unwrap())
            .collect();
        let mut previous: Vec<Option<Quat>> = vec![None; indices.len()];

        for time in &channels[0].times {
            let mut nodes = target.nodes.clone();
            gltf_loader::apply_channels(&mut nodes, &channels, *time);
            let world = world_rotations(&nodes);
            for (slot, &bone) in indices.iter().enumerate() {
                let current = world[bone];
                if let Some(prev) = previous[slot] {
                    let degrees = prev.dot(current).abs().clamp(-1.0, 1.0).acos().to_degrees();
                    assert!(
                        degrees < 4.0,
                        "{} snapped {degrees:.2} degrees at t={time:.4}",
                        bones[slot]
                    );
                }
                previous[slot] = Some(current);
            }
        }
    }
}
