//! Create 6.0.10's CampfireMovementBehaviour for native moving bodies.
//! The release generates these locally on the client; nearby native Java
//! viewers receive the same particle type, world-relative spread and motion.
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{Pos, content::World};

use crate::{
    EFFECTS,
    collider::Frame,
    contraption::{Blocks, PaletteEntry},
};

// These are pure geometry preimages for a queued gesture. Cooking contents
// are always recaptured at the actual serial game tick, never copied from
// this earlier image (another real actor may have paid an ingredient).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Geometry(Vec<(Pos, u32)>);

impl FromIterator<(Pos, u32)> for Geometry {
    fn from_iter<I: IntoIterator<Item = (Pos, u32)>>(iter: I) -> Self {
        let mut cells: Vec<_> = iter.into_iter().collect();
        cells.sort_unstable_by_key(|(pos, state)| (pos.x, pos.y, pos.z, *state));
        Self(cells)
    }
}

impl Geometry {
    pub(crate) fn merge(parts: impl IntoIterator<Item = Self>) -> Self {
        parts.into_iter().flat_map(|part| part.0).collect()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct MountedGeometry {
    anchor: Pos,
    axis: u8,
    angle: u32,
    incline: Option<(u8, u32)>,
    translation: [u32; 3],
    cells: Geometry,
}
impl MountedGeometry {
    pub(crate) fn new(
        transform: crate::contraption::StructureTransform,
        translation: [f32; 3],
        cells: Geometry,
    ) -> Self {
        Self {
            anchor: transform.anchor,
            axis: transform.axis,
            angle: transform.angle.to_bits(),
            incline: transform.incline.map(|(axis, angle)| (axis, angle.to_bits())),
            translation: translation.map(f32::to_bits),
            cells,
        }
    }
}

// This size-checked Host predicate is not a caller's claim about phase.
// It excludes nested owner-lent lookups and pure foreign proposals as well
// as all ordinary player callbacks.
pub(crate) fn serial(world: World<'_>) -> bool {
    world.in_content_tick()
}

// Ordinary player-use paths keep their existing immediate semantics when no
// Campfire is involved. A queued cooked inventory gesture is consumed without
// claiming placement; exactly one actual next game tick validates and acts.
pub(crate) enum DeferredAction {
    Station(crate::trains::station::DeferredAssembly),
    Bearing(crate::bearing::DeferredDisassembly),
}

pub(crate) fn queue(
    world: World<'_>,
    position: Pos,
    actor: moddedmc_api::entities::Entity<'_>,
    action: DeferredAction,
    kinetics: &mut crate::Kinetics,
) -> bool {
    moddedmc_api::content::DeferredBlockActor::capture(world, position, actor)
        .is_some_and(|actor| kinetics.mounted_campfire_actions.push(actor, action))
}

pub(crate) fn tick_actions(world: World<'_>, kinetics: &mut crate::Kinetics) {
    for (actor, action) in kinetics.mounted_campfire_actions.take() {
        let position = actor.position();
        let _ = actor.visit(world, |actor| {
            let result = match action {
                DeferredAction::Station(action) => action.run(world, position, actor, kinetics),
                DeferredAction::Bearing(action) => action.run(world, position, actor, kinetics),
            };
            if let Some(player) = actor.as_player() {
                player.action_bar(result.err().unwrap_or("Contraption action completed"));
            }
        });
    }
}

pub(crate) fn is_campfire(id: &str) -> bool {
    matches!(id, "minecraft:campfire" | "minecraft:soul_campfire")
}

/// The native Campfire block entity has four cooking cells and two four-slot
/// timer arrays. Never erase an opaque extra field or admit a copied inventory.
pub(crate) fn valid_payload(data: &HashMap<String, Value>) -> bool {
    if data.len() != 4
        || !matches!(data.get("id"), Some(Value::String(id)) if id == "minecraft:campfire")
    {
        return false;
    }
    let Some(Value::List(items)) = data.get("Items") else {
        return false;
    };
    if items.len() > 4
        || !["CookingTimes", "CookingTotalTimes"].iter().all(|key| {
            matches!(data.get(*key), Some(Value::IntArray(times))
                if times.len() == 4 && times.iter().all(|&time| time >= 0))
        })
    {
        return false;
    }
    let mut slots = [false; 4];
    items.iter().all(|item| {
        let Value::Compound(fields) = item else {
            return false;
        };
        let Some(Value::Byte(slot)) = fields.get("Slot") else {
            return false;
        };
        let Ok(slot) = usize::try_from(*slot) else {
            return false;
        };
        let Some(seen) = slots.get_mut(slot) else {
            return false;
        };
        if *seen
            || crate::belt_inventory::count(item) != 1
            || crate::processing_recipes::item_id(item).is_none()
        {
            return false;
        }
        *seen = true;
        true
    })
}

pub(crate) fn capture(world: World<'_>, pos: Pos) -> Option<HashMap<String, Value>> {
    let bytes = world.block_entity(pos)?;
    let mut data: HashMap<String, Value> = fastnbt::from_bytes(&bytes).ok()?;
    for (name, coordinate) in [("x", pos.x), ("y", pos.y), ("z", pos.z)] {
        if data.remove(name) != Some(Value::Int(coordinate)) {
            return None;
        }
    }
    valid_payload(&data).then_some(data)
}

fn smoke(entry: &PaletteEntry) -> Option<&'static str> {
    if !is_campfire(&entry.name) || entry.properties.get("lit")?.as_str() != "true" {
        return None;
    }
    match entry.properties.get("signal_fire")?.as_str() {
        "true" => Some("minecraft:campfire_signal_smoke"),
        "false" => Some("minecraft:campfire_cosy_smoke"),
        _ => None,
    }
}

// Like the released client RNG, this purely visual stream never consumes the
// native gameplay RNG. The per-actor seed separates nearby moving witnesses.
struct VisualRandom(u64);

impl VisualRandom {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
}

struct Burst {
    offsets: [[f64; 3]; 3],
    count: usize,
}

fn burst(mut random: impl FnMut() -> f64) -> Option<Burst> {
    if random() >= f64::from(0.11f32) {
        return None;
    }
    let count = 2 + usize::from(random() >= 0.5);
    let mut offsets = [[0.0; 3]; 3];
    for offset in &mut offsets[..count] {
        let x = random();
        let x_sign = if random() < 0.5 { 3.0 } else { -3.0 };
        let y = random() + random();
        let z = random();
        let z_sign = if random() < 0.5 { 3.0 } else { -3.0 };
        *offset = [x / x_sign, y, z / z_sign];
    }
    Some(Burst { offsets, count })
}

/// Runtime-only local indices. The saved palette, cooking image and disabled
/// actor set are the authority after a reload; this cache never enters cargo.
#[derive(Clone, Debug, Default)]
pub(crate) struct Actors {
    indices: Option<Vec<usize>>,
    last_tick: Option<(usize, i64)>,
}

impl Actors {
    pub(crate) fn tick(&mut self, world: World<'_>, blocks: &Blocks, frame: Frame) {
        let indices = self.indices.get_or_insert_with(|| {
            if !blocks.palette.iter().any(|entry| is_campfire(&entry.name)) {
                return Vec::new();
            }
            blocks
                .block_list
                .iter()
                .enumerate()
                .filter_map(|(index, block)| {
                    is_campfire(&blocks.palette.get(block.palette_index())?.name).then_some(index)
                })
                .collect()
        });
        if indices.is_empty() {
            return;
        }
        let (Some(now), Some(effects)) = (world.game_time(), EFFECTS.get()) else {
            return;
        };
        // Several actuators also update their contact frame while stalled.
        // Only one smoke trial per body per actual game tick, never one per call.
        if self.last_tick.replace((world.id(), now)) == Some((world.id(), now)) {
            return;
        }
        for &index in indices.iter() {
            let Some(block) = blocks.block_list.get(index) else {
                continue;
            };
            let Some(entry) = blocks.palette.get(block.palette_index()) else {
                continue;
            };
            if blocks.disabled_actors.disables(&entry.name) {
                continue;
            }
            let Some(particle) = smoke(entry) else {
                continue;
            };
            let center = frame.to_world(block.local_pos().map(|n| f64::from(n) + 0.5));
            if !center.iter().all(|v| v.is_finite()) {
                continue;
            }
            let [x, y, z] = center.map(|n| n.floor() as i32);
            if world.block_state(Pos { x, y, z }).is_none() {
                continue;
            }
            let seed = u64::from_ne_bytes(now.to_ne_bytes())
                ^ (world.id() as u64).rotate_left(17)
                ^ (index as u64).rotate_left(33)
                ^ center[0].to_bits().rotate_left(7)
                ^ center[1].to_bits().rotate_left(29)
                ^ center[2].to_bits().rotate_left(53);
            let mut random = VisualRandom(seed);
            let Some(sample) = burst(|| random.unit()) else {
                continue;
            };
            for offset in &sample.offsets[..sample.count] {
                let position = std::array::from_fn(|axis| center[axis] + offset[axis]);
                // Count zero is a single native directional particle. Its
                // velocity stays world-up even when the body rotates.
                effects.particles(world, particle, position, [0.0, 0.07, 0.0], 1.0, 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deferred_geometry_compares_cells_and_exact_mounted_frame() {
        let a = Pos { x: 1, y: 2, z: 3 };
        let b = Pos { x: 2, y: 2, z: 3 };
        let first: Geometry = [(a, 7), (b, 8)].into_iter().collect();
        let reversed: Geometry = [(b, 8), (a, 7)].into_iter().collect();
        assert_eq!(first, reversed);
        let changed: Geometry = [(a, 7), (b, 9)].into_iter().collect();
        assert_ne!(first, changed);
        let transform = crate::contraption::StructureTransform {
            incline: None, anchor: a, axis: 1, angle: 0.0,
        };
        let placed = MountedGeometry::new(transform, [0.0; 3], first.clone());
        let turned = MountedGeometry::new(
            crate::contraption::StructureTransform { angle: 90.0, ..transform },
            [0.0; 3], first.clone(),
        );
        assert_ne!(placed, turned);
        assert_ne!(placed, MountedGeometry::new(transform, [0.0, 0.0, 0.5], first));
    }

    #[test]
    fn release_smoke_variants_require_a_lit_native_campfire() {
        let mut entry = PaletteEntry {
            name: "minecraft:campfire".into(),
            properties: [
                ("lit".into(), "true".into()),
                ("signal_fire".into(), "false".into()),
            ]
            .into(),
        };
        assert_eq!(smoke(&entry), Some("minecraft:campfire_cosy_smoke"));
        entry.name = "minecraft:soul_campfire".into();
        entry.properties.insert("signal_fire".into(), "true".into());
        assert_eq!(smoke(&entry), Some("minecraft:campfire_signal_smoke"));
        entry.properties.insert("lit".into(), "false".into());
        assert_eq!(smoke(&entry), None);
        entry.properties.insert("lit".into(), "true".into());
        entry.name = "minecraft:furnace".into();
        assert_eq!(smoke(&entry), None);
    }

    #[test]
    fn smoke_probability_count_and_world_offsets_follow_the_release() -> Result<(), &'static str> {
        assert!(burst(|| f64::from(0.11f32)).is_none());
        let mut numbers = [0.0, 0.0, 0.6, 0.0, 0.25, 0.5, 0.9, 0.9].into_iter();
        // Each fixture prefix is followed by a constant stream.
        let sample = burst(|| numbers.next().unwrap_or(0.5)).ok_or("expected smoke")?;
        assert_eq!(sample.count, 2);
        let [x, y, z] = sample.offsets[0];
        assert!((x - 0.2).abs() < 1e-7);
        assert_eq!(y, 0.75);
        assert!((z + 0.3).abs() < 1e-7);
        let sample = burst(|| 0.1).ok_or("expected constant-sample smoke")?;
        assert_eq!(sample.count, 2);
        let mut numbers = [0.0, 0.9].into_iter();
        let sample = burst(|| numbers.next().unwrap_or(0.9)).ok_or("expected triple smoke")?;
        assert_eq!(sample.count, 3);
        Ok(())
    }

    #[test]
    fn native_cooking_payload_retains_all_slots_and_rejects_opaque_data() {
        let mut image = HashMap::from([
            ("id".into(), Value::String("minecraft:campfire".into())),
            (
                "Items".into(),
                Value::List(vec![fastnbt::nbt!({
                    "id": "minecraft:beef", "count": 1, "Slot": 2i8
                })]),
            ),
            (
                "CookingTimes".into(),
                Value::IntArray(fastnbt::IntArray::new(vec![0, 0, 17, 0])),
            ),
            (
                "CookingTotalTimes".into(),
                Value::IntArray(fastnbt::IntArray::new(vec![0, 0, 600, 0])),
            ),
        ]);
        assert!(valid_payload(&image));
        image.insert("opaque".into(), Value::Int(1));
        assert!(!valid_payload(&image));
        image.remove("opaque");
        let Some(Value::List(items)) = image.get_mut("Items") else {
            panic!("missing campfire items");
        };
        items.push(items[0].clone());
        assert!(!valid_payload(&image));
    }
}
