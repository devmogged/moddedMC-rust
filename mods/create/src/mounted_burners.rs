//! Add-on burner heads use the carriage's frame, with a separate turn per viewer.
use std::collections::{BTreeMap, HashMap, HashSet};

use moddedmc_api::{content::World, stacks::ItemDisplay};
use serde::Deserialize;

use crate::{
    contraption::{Blocks, PaletteEntry, StructureTransform},
    display_model::ModelDisplay,
    kinetics::{FACES, face_axis},
};

#[derive(Deserialize)]
struct Models {
    head: String,
    #[serde(default)]
    variants: BTreeMap<String, String>,
    goggles: String,
    train_hat: String,
}

fn models(entry: &PaletteEntry) -> Option<[String; 3]> {
    if !crate::addon_contraption::registered(&entry.name) {
        return None;
    }
    let (namespace, path) = entry.name.split_once(':')?;
    let bytes = crate::RESOURCES
        .get()?
        .read(&format!("{namespace}:create/mounted_burners/{path}.json"))?;
    if bytes.len() > 8192 {
        return None;
    }
    let models: Models = serde_json::from_slice(&bytes).ok()?;
    let head = models
        .variants
        .into_iter()
        .find_map(|(condition, model)| {
            let (key, value) = condition.split_once('=')?;
            (entry.properties.get(key)?.as_str() == value).then_some(model)
        })
        .unwrap_or(models.head);
    let parts = [head, models.goggles, models.train_hat];
    parts
        .iter()
        .all(|id| crate::display_link::valid_resource_id(id))
        .then_some(parts)
}

#[derive(Clone, Debug)]
pub(crate) struct MountedBurner {
    local: [i32; 3],
    models: [String; 3],
    goggles: bool,
    hat: bool,
    controls: [bool; 3],
    parts: [ModelDisplay; 3],
}

pub(crate) fn collect(blocks: &Blocks) -> Vec<MountedBurner> {
    let palette: HashMap<_, _> = blocks
        .palette
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| Some((index, models(entry)?)))
        .collect();
    if palette.is_empty() {
        return Vec::new();
    }
    // CarriageContraption.inControl requires adjacent controls pointing into the actor.
    let controls: HashSet<_> = blocks
        .block_list
        .iter()
        .filter_map(|block| {
            let entry = blocks.palette.get(block.palette_index())?;
            if entry.name != crate::trains::controls::ID {
                return None;
            }
            let face = entry.facing()?;
            let direction = FACES[usize::from(face)];
            let pos = block.local_pos();
            let target: [i32; 3] = std::array::from_fn(|i| pos[i] + direction[i]);
            Some((target, face_axis(face)))
        })
        .collect();
    blocks
        .block_list
        .iter()
        .filter_map(|block| {
            let models = palette.get(&block.palette_index())?;
            let local = block.local_pos();
            let has = |name: &str| {
                block
                    .nbt
                    .as_ref()
                    .is_some_and(|data| data.contains_key(name))
            };
            Some(MountedBurner {
                local,
                models: models.clone(),
                goggles: has("Goggles"),
                hat: has("TrainHat"),
                controls: std::array::from_fn(|axis| controls.contains(&(local, axis as u8))),
                parts: Default::default(),
            })
        })
        .collect()
}

impl MountedBurner {
    pub(crate) fn show(
        &mut self,
        world: World<'_>,
        frame: StructureTransform,
        shift: [f32; 3],
        scheduled_axis: Option<u8>,
    ) {
        let axis = scheduled_axis.filter(|&axis| self.controls[usize::from(axis)]);
        let [x, y, z] = self.local;
        let phase = (x * 31 + y * 17 + z).rem_euclid(13) as f32;
        let old_head = self.parts[0].entity_id();
        let mut parent = None;
        for (index, (enabled, height)) in [
            (true, 0.),
            (self.goggles, 0.25),
            (self.hat || axis.is_some(), 0.75),
        ]
        .into_iter()
        .enumerate()
        {
            let display = &mut self.parts[index];
            if index != 0 && old_head != parent {
                display.clear(world);
            }
            if !enabled || (index != 0 && parent.is_none()) {
                display.clear(world);
                continue;
            }
            let pose = frame.item_display(
                ItemDisplay {
                    position: [
                        f64::from(x) + 0.5,
                        f64::from(y) + 0.5 + height,
                        f64::from(z) + 0.5,
                    ],
                    rotation: [0., 0., 0., 1.],
                    scale: 1.,
                    context: 0,
                    interpolation: 1,
                },
                shift,
            );
            let model = &self.models[index];
            // Models are fixed at assembly. A schedule change also changes the head's tracking.
            let key = match axis {
                Some(0) => "travel_x",
                Some(2) => "travel_z",
                _ => model,
            };
            display.show_item(world, key, &pose, Some(1), || {
                fastnbt::to_bytes(&fastnbt::nbt!({
                    "id": "minecraft:paper", "count": 1i32,
                    "components": {
                        "minecraft:item_model": model.as_str(),
                        "minecraft:custom_data": {
                            "moddedmc:display_full_bright": 1i8,
                            "moddedmc:display_motion": {
                                "parent": parent.unwrap_or(-1),
                                "camera": 1i8, "follow": 1i8, "start_at_target": 1i8,
                                "offset": if index == 2 { 180.0f32 } else { 0.0 },
                                "rate": 0.5f32, "limit": 5.0f32,
                                "travel_axis": axis.map_or(-1, i32::from),
                                "bob": 1.0f32 / 64.0, "phase": phase
                            }
                        }
                    }
                }))
                .ok()
            });
            if index == 0 {
                parent = display.entity_id();
            }
        }
    }

    pub(crate) fn clear(&mut self, world: World<'_>) {
        for part in &mut self.parts {
            part.clear(world);
        }
    }
}
