//! Managed controls for Hopper Upgrade samples and advanced sides.

use fastnbt::Value;

use crate::{
    filter_menu::TagPicker,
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

// The first ghost slot becomes a private tag sample; the other seven
// display tags. Side selectors and the other row remain accessible.
const TAGS_PER_PAGE: usize = INPUT_SAMPLES.len() - 1;
const FILTERS: [(&str, [usize; 8]); 2] = [
    (INPUT_FILTER, INPUT_SAMPLES),
    (OUTPUT_FILTER, OUTPUT_SAMPLES),
];

pub(crate) fn clamp_pages(settings: Option<&Compound>, pickers: &mut [TagPicker; 2]) {
    for ((key, _), picker) in FILTERS.into_iter().zip(pickers) {
        picker.clamp(
            settings.and_then(|data| filters::compound(data, key)),
            TAGS_PER_PAGE,
        );
    }
}

/// Return true only for a session-only change. Nonempty cursor clicks on
/// tag choices must never select a tag or replace a saved item sample.
pub(crate) fn private_action(
    settings: &Compound,
    slot: usize,
    cursor: &[u8],
    pickers: &mut [TagPicker; 2],
) -> Option<bool> {
    for ((key, samples), picker) in FILTERS.into_iter().zip(pickers) {
        let Some(filter) = filters::compound(settings, key) else {
            continue;
        };
        if filters::Primary::read(filter) != filters::Primary::Tags {
            continue;
        }
        if slot == samples[0] {
            picker.set_sample(cursor)?;
            return Some(true);
        }
        if samples.contains(&slot) && !cursor.is_empty() {
            return None;
        }
        if slot == samples[0] + 8 {
            picker.advance(filter, TAGS_PER_PAGE)?;
            return Some(true);
        }
    }
    Some(false)
}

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
    pickers: &[TagPicker; 2],
) -> Option<()> {
    let defaults = Compound::new();
    for (row, key, title, sample_slots, count) in [
        (0, INPUT_FILTER, "Pull", INPUT_SAMPLES, counts[0]),
        (ROW, OUTPUT_FILTER, "Push", OUTPUT_SAMPLES, counts[1]),
    ] {
        let filter = filters::compound(settings, key).unwrap_or(&defaults);
        let policy = filters::FilterKind::Contents.resolve(filter);
        if hopper.is_advanced() && policy.primary == filters::Primary::Tags {
            let picker = &pickers[row / ROW];
            slots[row] = picker.icon();
            picker.render(filter, slots, &sample_slots[1..], row + 8)?;
        } else if policy.list != filters::ListMode::Storage {
            let samples = filters::compound(filter, "filter_items");
            for (slot, projected) in sample_slots.into_iter().enumerate().take(count) {
                if let Some(sample) =
                    samples.and_then(|samples| filters::compound(samples, &slot.to_string()))
                {
                    slots[projected] = Some(fastnbt::to_bytes(sample).ok()?);
                }
            }
        }
        let (item, mode) = if policy.list == filters::ListMode::Storage {
            (
                "minecraft:chest",
                if row == 0 {
                    "Match Storage Contents"
                } else {
                    "Match Destination Contents"
                },
            )
        } else if policy.list == filters::ListMode::Allow {
            ("minecraft:lime_dye", "Allow List")
        } else {
            ("minecraft:red_dye", "Block List")
        };
        slots[row + 5] = Some(control_stack(item, &format!("{title} {mode}"))?);
        if hopper.is_advanced() {
            let primary = match policy.primary {
                filters::Primary::Mod => "Match Mod",
                filters::Primary::Tags => "Match Tags",
                filters::Primary::Item => "Match Item",
            };
            slots[row + 6] = Some(control_stack(
                "minecraft:comparator",
                &format!("{title} {primary}"),
            )?);
            if policy.primary == filters::Primary::Tags {
                let mode = if policy.any_tag {
                    "Match Any Tag"
                } else {
                    "Match All Tags"
                };
                slots[row + 7] = Some(control_stack(
                    "minecraft:comparator",
                    &format!("{title} {mode}"),
                )?);
                continue;
            }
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
    pickers: &[TagPicker; 2],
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
            let policy = filters::FilterKind::Contents.resolve(filter);
            if hopper.is_advanced() && policy.primary == filters::Primary::Tags {
                if !cursor.is_empty() {
                    return None;
                }
                let value = pickers[sample_slots[0] / ROW].toggled(
                    filter,
                    index.checked_sub(1)?,
                    TAGS_PER_PAGE,
                )?;
                filter.insert("tag_keys".into(), value);
                return Some(());
            }
            if index >= count || policy.list == filters::ListMode::Storage {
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
        let mut pull = hopper_upgrades::faces(settings, PULL_FACES, top);
        let mut push = hopper_upgrades::faces(settings, PUSH_FACES, bottom);
        let (faces, face) = if (PULL_SIDE..PULL_SIDE + 6).contains(&slot) {
            (&mut pull, slot - PULL_SIDE)
        } else if (PUSH_SIDE..PUSH_SIDE + 6).contains(&slot) {
            (&mut push, slot - PUSH_SIDE)
        } else {
            return None;
        };
        let face = face as u8;
        if let Some(index) = faces.iter().position(|found| *found == face) {
            faces.remove(index);
        } else {
            faces.push(face);
        }
        // One released Side IO edit persists both direction sets.
        hopper_upgrades::write_faces(settings, PULL_FACES, pull);
        hopper_upgrades::write_faces(settings, PUSH_FACES, push);
        return Some(());
    }
    let key = if slot < ROW {
        INPUT_FILTER
    } else {
        OUTPUT_FILTER
    };
    let filter = filters::make_compound(settings, key)?;
    let index = slot % ROW;
    let kind = filters::FilterKind::Contents;
    let policy = kind.resolve(filter);
    policy.normalize(filter);
    match index {
        5 => policy.cycle_list(filter),
        6 if hopper.is_advanced() => {
            filter.insert(
                "primary_match".into(),
                Value::String(policy.primary.next().into()),
            );
            kind.resolve(filter).normalize(filter);
        }
        7 if hopper.is_advanced() && policy.primary == filters::Primary::Tags => {
            filter.insert("match_any_tag".into(), flag(!policy.any_tag));
        }
        7 | 8 if hopper.is_advanced() && policy.primary != filters::Primary::Tags => {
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
