//! Loads the pre-baked Bandai Namco Research Japanese studio motion-capture
//! library (`assets/animations/bandai_namco.glb`, CC BY-NC 4.0) directly onto
//! Aemeath's native `Bip001*` skeleton.
//!
//! All 9 actions (Idle, Wave, Dance, LookAround, Walk, Talk, Cheer, Stretch,
//! Shy) carry full 3D swing + axial-twist body motion (22 body bones + 30
//! articulated finger bones + grounded pelvis root) baked in Aemeath's exact
//! local bone space for zero-overhead startup and smooth seamless loops.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result};

use super::animation::Action;
use super::gltf_loader::{self, AnimChannel, LoadedModel, NodeData, Rig};

struct BoundClip {
    action: Action,
    duration: f32,
    channels: Vec<AnimChannel>,
}

pub struct RetargetSet {
    clips: Vec<BoundClip>,
}

impl RetargetSet {
    /// Load all 9 baked Bandai Namco Japanese studio mocap clips from
    /// `assets/animations/bandai_namco.glb` and bind their channels directly to
    /// the loaded model's `Bip001*` nodes.
    pub fn load(target: &LoadedModel, dir: &Path) -> Result<Self> {
        let path = dir.join("bandai_namco.glb");
        let rig = gltf_loader::load_rig(&path)
            .with_context(|| format!("loading Bandai Namco mocap library {}", path.display()))?;

        let target_lookup: HashMap<&str, usize> = target
            .node_names
            .iter()
            .enumerate()
            .map(|(idx, name)| (name.as_str(), idx))
            .collect();

        let mappings = [
            ("Idle", Action::Idle),
            ("Wave", Action::Wave),
            ("Dance", Action::Dance),
            ("LookAround", Action::LookAround),
            ("Walk", Action::Walk),
            ("Talk", Action::Talk),
            ("Cheer", Action::Cheer),
            ("Stretch", Action::Stretch),
            ("Shy", Action::Shy),
        ];

        let mut clips = Vec::with_capacity(mappings.len());
        for (clip_name, action) in mappings {
            if let Some(bound) = bind_clip(&rig, &target_lookup, clip_name, action) {
                tracing::info!(
                    "loaded Bandai Namco mocap {clip_name} -> {action:?}: {:.2}s, {} channels",
                    bound.duration,
                    bound.channels.len()
                );
                clips.push(bound);
            } else {
                tracing::warn!("Bandai Namco clip {clip_name} not found in {}", path.display());
            }
        }

        anyhow::ensure!(
            !clips.is_empty(),
            "no animation clips could be bound from {}",
            path.display()
        );

        Ok(Self { clips })
    }

    /// Write this action's mocap channels into `nodes`.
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

fn bind_clip(
    rig: &Rig,
    target_lookup: &HashMap<&str, usize>,
    clip_name: &str,
    action: Action,
) -> Option<BoundClip> {
    let index = rig.clip_names.iter().position(|name| name == clip_name)?;
    let source_channels = rig.clips.get(index)?;
    let duration = rig.clip_durations.get(index).copied().unwrap_or(0.0);

    let mut channels = Vec::with_capacity(source_channels.len());
    for ch in source_channels {
        let Some(src_name) = rig.node_names.get(ch.node) else {
            continue;
        };
        let Some(&target_node) = target_lookup.get(src_name.as_str()) else {
            continue;
        };
        channels.push(AnimChannel {
            node: target_node,
            times: ch.times.clone(),
            values: ch.values.clone(),
        });
    }
    if channels.is_empty() {
        return None;
    }
    Some(BoundClip {
        action,
        duration,
        channels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Quat;

    fn world_rotations(nodes: &[NodeData]) -> Vec<Quat> {
        fn calc(idx: usize, nodes: &[NodeData], out: &mut [Quat], done: &mut [bool]) -> Quat {
            if done[idx] {
                return out[idx];
            }
            let rot = match nodes[idx].parent {
                Some(parent) => (calc(parent, nodes, out, done) * nodes[idx].rotation).normalize(),
                None => nodes[idx].rotation.normalize(),
            };
            out[idx] = rot;
            done[idx] = true;
            rot
        }
        let mut out = vec![Quat::IDENTITY; nodes.len()];
        let mut done = vec![false; nodes.len()];
        for i in 0..nodes.len() {
            calc(i, nodes, &mut out, &mut done);
        }
        out
    }

    /// The Bandai Namco walk clip must bind cleanly and never snap spine or head between keys.
    #[test]
    fn walk_axial_chain_stays_smooth() {
        let target = gltf_loader::load(Path::new("assets/models/aemeath_v2.glb"))
            .or_else(|_| gltf_loader::load(Path::new("assets/models/aemeath_idle_hq.glb")))
            .unwrap();
        let set = RetargetSet::load(&target, Path::new("assets/animations")).unwrap();
        assert_eq!(set.clips.len(), 9, "all 9 Bandai Namco clips should bind");

        let walk = set
            .clips
            .iter()
            .find(|c| c.action == Action::Walk)
            .expect("Walk clip missing");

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
            .map(|name| {
                target
                    .node_names
                    .iter()
                    .position(|n| n == name)
                    .unwrap()
            })
            .collect();

        let mut previous: Vec<Option<Quat>> = vec![None; indices.len()];
        for &time in &walk.channels[0].times {
            let mut nodes = target.nodes.clone();
            gltf_loader::apply_channels(&mut nodes, &walk.channels, time);
            let world = world_rotations(&nodes);
            for (slot, &bone) in indices.iter().enumerate() {
                let current = world[bone];
                if let Some(prev) = previous[slot] {
                    let degrees = prev.dot(current).abs().clamp(-1.0, 1.0).acos().to_degrees();
                    assert!(
                        degrees < 4.5,
                        "{} snapped {degrees:.2} degrees at t={time:.4}",
                        bones[slot]
                    );
                }
                previous[slot] = Some(current);
            }
        }
    }
}
