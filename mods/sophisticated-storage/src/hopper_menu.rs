//! Managed controls for Hopper Upgrade samples and advanced sides.

use fastnbt::Value;

use crate::{
    filters,
    hopper_upgrades::{self, Hopper, INPUT_FILTER, OUTPUT_FILTER, PULL_FACES, PUSH_FACES},
    inventory::{Compound, decode_stack},
    limited::Direction,
    pages::control_stack,
};

const ROW: usize = 9;
const PULL_SIDE: usize = 18;
const PUSH_SIDE: usize = 27;
const ENABLED: usize = 41;
const FACES: [&str; 6] = ["Down", "Up", "North", "South", "West", "East"];
// The stock menu keeps its existing mode and sided controls in place.
// Extra samples occupy the unused right-hand cells beside their direction row.
const INPUT_SAMPLES: [usize; 8] = [0, 1, 2, 3, 4, 24, 25, 26];
const OUTPUT_SAMPLES: [usize; 8] = [9, 10, 11, 12, 13, 33, 34, 35];

pub(crate) fn sampling_mask() -> u64 {
    INPUT_SAMPLES
        .into_iter()
        .chain(OUTPUT_SAMPLES)
        .fold(0, |mask, slot| mask | (1 << slot))
}

pub(crate) fn sample_counts(hopper: Hopper, settings: Option<&Compound>) -> [usize; 2] {
    [INPUT_FILTER, OUTPUT_FILTER].map(|key| {
        let push = key == OUTPUT_FILTER;
        settings
            .and_then(|data| filters::compound(data, key))
            .map_or(hopper.filter_slots(push), |filter| {
                hopper.effective_filter_slots(push, filter)
            })
    })
}

pub(crate) fn render(
    settings: &Compound,
    hopper: Hopper,
    direction: Direction,
    slots: &mut [Option<Vec<u8>>],
    counts: [usize; 2],
) -> Option<()> {
    let defaults = Compound::new();
    for (row, key, title, sample_slots, count) in [
        (0, INPUT_FILTER, "Pull", INPUT_SAMPLES, counts[0]),
        (ROW, OUTPUT_FILTER, "Push", OUTPUT_SAMPLES, counts[1]),
    ] {
        let filter = filters::compound(settings, key).unwrap_or(&defaults);
        let samples = filters::compound(filter, "filter_items");
        for (slot, projected) in sample_slots.into_iter().enumerate().take(count) {
            if let Some(sample) =
                samples.and_then(|samples| filters::compound(samples, &slot.to_string()))
            {
                slots[projected] = Some(fastnbt::to_bytes(sample).ok()?);
            }
        }
        let (item, mode) = if filters::flag(filter, "filter_by_storage") {
            (
                "minecraft:chest",
                if row == 0 {
                    "Match Storage Contents"
                } else {
                    "Match Destination Contents"
                },
            )
        } else if filters::flag(filter, "is_allow_list") {
            ("minecraft:lime_dye", "Allow List")
        } else {
            ("minecraft:red_dye", "Block List")
        };
        slots[row + 5] = Some(control_stack(item, &format!("{title} {mode}"))?);
        if hopper.is_advanced() {
            let primary = filters::string(filter, "primary_match", "item");
            let primary = if primary == "mod" {
                "Match Mod"
            } else {
                "Match Item"
            };
            slots[row + 6] = Some(control_stack(
                "minecraft:comparator",
                &format!("{title} {primary}"),
            )?);
            let components = if filters::flag(filter, "match_components") {
                "Match Components"
            } else {
                "Ignore Components"
            };
            slots[row + 7] = Some(control_stack(
                "minecraft:paper",
                &format!("{title} {components}"),
            )?);
            let durability = if filters::flag(filter, "match_durability") {
                "Match Durability"
            } else {
                "Ignore Durability"
            };
            slots[row + 8] = Some(control_stack(
                "minecraft:iron_pickaxe",
                &format!("{title} {durability}"),
            )?);
        }
    }
    let enabled = settings.get("enabled") != Some(&Value::Byte(0));
    slots[ENABLED] = Some(control_stack(
        "minecraft:redstone",
        if enabled { "Enabled" } else { "Disabled" },
    )?);
    if hopper.is_advanced() {
        let (bottom, top) = direction.bottom_top();
        for (start, key, default, title) in [
            (PULL_SIDE, PULL_FACES, top, "Pull"),
            (PUSH_SIDE, PUSH_FACES, bottom, "Push"),
        ] {
            let faces = hopper_upgrades::faces(settings, key, default);
            for (face, direction) in FACES.iter().enumerate() {
                let item = if faces.contains(&(face as u8)) {
                    "minecraft:lime_dye"
                } else {
                    "minecraft:gray_dye"
                };
                slots[start + face] = Some(control_stack(item, &format!("{title} {direction}"))?);
            }
        }
    }
    Some(())
}

pub(crate) fn change(
    settings: &mut Compound,
    hopper: Hopper,
    direction: Direction,
    slot: usize,
    cursor: &[u8],
    counts: [usize; 2],
) -> Option<()> {
    let flag = |value: bool| Value::Byte(i8::from(value));
    if slot == ENABLED {
        let was_disabled = settings.get("enabled") == Some(&Value::Byte(0));
        settings.insert("enabled".into(), flag(was_disabled));
        return Some(());
    }
    for (sample_slots, key, count) in [
        (INPUT_SAMPLES, INPUT_FILTER, counts[0]),
        (OUTPUT_SAMPLES, OUTPUT_FILTER, counts[1]),
    ] {
        if let Some(index) = sample_slots.iter().position(|&projected| projected == slot) {
            let filter = filters::make_compound(settings, key)?;
            if index >= count {
                return None;
            }
            let items = filters::make_compound(filter, "filter_items")?;
            if cursor.is_empty() {
                items.remove(&index.to_string());
            } else {
                let mut item = decode_stack(cursor)?;
                item.insert("count".into(), Value::Int(1));
                items.insert(index.to_string(), Value::Compound(item));
            }
            return Some(());
        }
    }
    if slot >= PULL_SIDE {
        if !hopper.is_advanced() {
            return None;
        }
        let (bottom, top) = direction.bottom_top();
        let (key, default, face) = if (PULL_SIDE..PULL_SIDE + 6).contains(&slot) {
            (PULL_FACES, top, slot - PULL_SIDE)
        } else if (PUSH_SIDE..PUSH_SIDE + 6).contains(&slot) {
            (PUSH_FACES, bottom, slot - PUSH_SIDE)
        } else {
            return None;
        };
        let mut faces = hopper_upgrades::faces(settings, key, default);
        let face = face as u8;
        if let Some(index) = faces.iter().position(|found| *found == face) {
            faces.remove(index);
        } else {
            faces.push(face);
        }
        settings.insert(
            key.into(),
            Value::List(
                faces
                    .into_iter()
                    .map(|face| Value::Byte(face as i8))
                    .collect(),
            ),
        );
        return Some(());
    }
    let key = if slot < ROW {
        INPUT_FILTER
    } else {
        OUTPUT_FILTER
    };
    let filter = filters::make_compound(settings, key)?;
    let index = slot % ROW;
    match index {
        5 => {
            let storage = filters::flag(filter, "filter_by_storage");
            let allow = filters::flag(filter, "is_allow_list");
            filter.insert("filter_by_storage".into(), flag(!allow && !storage));
            filter.insert("is_allow_list".into(), flag(storage));
        }
        6 if hopper.is_advanced() => {
            let primary = filters::string(filter, "primary_match", "item");
            let next = if primary == "mod" { "item" } else { "mod" };
            filter.insert("primary_match".into(), Value::String(next.into()));
        }
        7 | 8 if hopper.is_advanced() => {
            let key = if index == 7 {
                "match_components"
            } else {
                "match_durability"
            };
            filter.insert(key.into(), flag(!filters::flag(filter, key)));
        }
        _ => return None,
    }
    Some(())
}
