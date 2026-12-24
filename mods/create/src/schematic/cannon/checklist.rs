//! The released Schematicannon paper printer: a paid medium becomes a readable
//! snapshot of remaining materials and the supplies in the touching inventories.
use super::{execution, plan::Plan, storage::Machine};
use crate::{
    belt_inventory::{count, with_count},
    processing_recipes::item_id,
};
use fastnbt::{Value, nbt};
use moddedmc_api::{Pos, content::World};
use std::collections::BTreeMap;

pub(super) const BOOK: &str = "minecraft:book";
pub(super) const WRITTEN: &str = "minecraft:written_book";
pub(super) const CLIPBOARD: &str = crate::clipboard::ID;
const NAME: &str = "Material Checklist";
const WARN: &str =
    "* Disclaimer *\n\nMaterial List may be inaccurate due to relevant chunks not being loaded.";
const PRINT_TICKS: i64 = 21;
const MAX_ROWS: usize = 350;
const BOOK_ROWS: usize = 5;
const CLIPBOARD_ROWS: usize = 7;

pub(super) fn medium(item: &Value) -> bool {
    matches!(item_id(item), Some(BOOK | WRITTEN | CLIPBOARD))
}
pub(super) fn stack_capacity(item: &Value) -> i32 {
    match item_id(item) {
        Some(CLIPBOARD) => 1,
        Some(WRITTEN) => 16,
        _ => 64,
    }
}
pub(super) fn deadline(world: World<'_>) -> Option<i64> {
    world.game_time()?.checked_add(PRINT_TICKS)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    item: String,
    label: String,
    count: u32,
    missing: bool,
}

fn name(item: &str) -> String {
    let path = item.split_once(':').map_or(item, |(_, key)| key);
    path.split('_')
        .filter(|s| !s.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect::<String>()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn rows(required: BTreeMap<String, u32>, supplies: &BTreeMap<String, u32>) -> Vec<Row> {
    let mut rows = required
        .into_iter()
        .map(|(item, required)| {
            let short = required.saturating_sub(supplies.get(&item).copied().unwrap_or_default());
            let label = name(&item);
            Row {
                item,
                label,
                count: if short == 0 { required } else { short },
                missing: short != 0,
            }
        })
        .collect::<Vec<_>>();
    rows.sort_by_key(|r| (!r.missing, r.label.to_ascii_lowercase(), r.item.clone()));
    rows
}

fn line(row: &Row, book: bool) -> Value {
    let style = if row.missing {
        "blue"
    } else if book {
        "dark_green"
    } else {
        "black"
    };
    let done = if book && !row.missing { " ✓" } else { "" };
    let separator = if book { "\n" } else { " " };
    let end = if book { "\n" } else { "" };
    let label = format!("{}{done}", row.label);
    let count = format!("{separator} x{}", row.count);
    let units = format!(" | {}× +{}{end}", row.count / 64, row.count % 64);
    nbt!({
        "text": label,
        "color": style,
        "extra": [
            {"text": count, "color": "black"},
            {"text": units, "color": "gray"},
        ]
    })
}
fn warning() -> Value {
    nbt!({"text": WARN, "color": "red"})
}
fn marker(missing: bool) -> Value {
    let color = if missing { "blue" } else { "dark_green" };
    nbt!({"text": "\n >>>", "color": color})
}
fn entry(text: Value, row: Option<&Row>) -> Value {
    let checked = row.is_some_and(|r| !r.missing);
    let amount = row.filter(|r| r.missing).map_or(0, |r| r.count as i32);
    let icon = row.map_or_else(
        || nbt!({}),
        |r| nbt!({"id": r.item.as_str(), "count": 1_i32}),
    );
    nbt!({"text": text, "checked": i8::from(checked), "icon": icon, "item_amount": amount})
}

fn written_book(rows: &[Row], unloaded: bool) -> Value {
    let mut pages = Vec::new();
    if unloaded {
        pages.push(nbt!({"raw": warning()}));
    }
    for (i, part) in rows.chunks(BOOK_ROWS).enumerate() {
        let mut body = part.iter().map(|r| line(r, true)).collect::<Vec<_>>();
        if (i + 1) * BOOK_ROWS < rows.len() {
            body.push(marker(rows[(i + 1) * BOOK_ROWS].missing));
        }
        pages.push(nbt!({"raw": {"text": "", "extra": body}}));
    }
    if rows.is_empty() {
        pages.push(nbt!({"raw": {"text": ""}}));
    }
    nbt!({
        "id": WRITTEN, "count": 1_i32,
        "components": {
            "minecraft:custom_name": {"text": NAME, "color": "blue", "italic": 0_i8},
            "minecraft:written_book_content": {
                "title": "§9Material Checklist", "author": "Schematicannon",
                "generation": 0_i32, "resolved": 1_i8, "pages": pages
            }
        }
    })
}

fn written_clipboard(rows: &[Row], unloaded: bool) -> Value {
    let mut pages = vec![];
    for (i, part) in rows.chunks(CLIPBOARD_ROWS).enumerate() {
        let mut contents = Vec::with_capacity(CLIPBOARD_ROWS + 2);
        if i == 0 && unloaded {
            contents.push(entry(warning(), None));
        }
        contents.extend(part.iter().map(|r| entry(line(r, false), Some(r))));
        if (i + 1) * CLIPBOARD_ROWS < rows.len() {
            contents.push(entry(marker(rows[(i + 1) * CLIPBOARD_ROWS].missing), None));
        }
        pages.push(contents);
    }
    if pages.is_empty() {
        pages.push(if unloaded {
            vec![entry(warning(), None)]
        } else {
            vec![]
        });
    }
    nbt!({
        "id": CLIPBOARD, "count": 1_i32,
        "components": {
            "minecraft:custom_name": {"text": NAME, "italic": 0_i8},
            "minecraft:custom_data": {"create:clipboard_content":{
                "type": "written", "read_only": 1_i8, "previously_opened_page": 0_i32, "pages": pages
            }}
        }
    })
}

fn requirements(
    world: World<'_>,
    cannon: Pos,
    plan: &Plan,
    machine: &Machine,
) -> Option<(Vec<Row>, bool)> {
    let content = *crate::CONTENT.get()?;
    let mut required = BTreeMap::<String, u32>::new();
    let mut unloaded = false;
    for cell in &plan.template.cells {
        let index = plan.index(cell.at)?;
        let Some(shot) = plan.shot(content, index) else {
            continue;
        };
        match execution::target(world, cannon, &shot, machine.data.replace) {
            execution::Choice::Wait => unloaded = true,
            execution::Choice::Shoot(_) => {
                for (item, n) in shot.items {
                    let total = required.entry(item).or_default();
                    *total = total.checked_add(n)?;
                }
            }
            _ => (),
        }
    }
    if required.len() > MAX_ROWS {
        return None;
    }
    let mut gathered = BTreeMap::<String, u32>::new();
    execution::inspect_attached(world, cannon, |container, slot, raw| {
        let Ok(stack) = fastnbt::from_bytes::<Value>(raw) else {
            return;
        };
        let Some(item) = item_id(&stack).filter(|id| required.contains_key(*id)) else {
            return;
        };
        if container
            .extract(slot, 1, true)
            .is_none_or(|bytes| bytes.is_empty())
        {
            return;
        }
        let total = gathered.entry(item.to_owned()).or_default();
        *total = total.saturating_add(u32::try_from(count(&stack)).unwrap_or_default());
    });
    Some((rows(required, &gathered), unloaded))
}

pub(super) fn finish(world: World<'_>, pos: Pos, machine: &mut Machine) -> Option<bool> {
    let plan = Plan::read(machine.data.schematic.as_ref()?)?;
    if plan.world_empty() || !plan.near(pos) {
        return None;
    }
    let input = machine.data.checklist_in.as_ref()?;
    let clipboard = item_id(input) == Some(CLIPBOARD);
    if !medium(input) {
        return None;
    }
    if machine.data.checklist_out.as_ref().is_some_and(|previous| {
        count(previous) >= stack_capacity(previous)
            || item_id(previous) != Some(if clipboard { CLIPBOARD } else { WRITTEN })
    }) {
        return None;
    }
    let deadline = machine.data.checklist_due;
    if deadline == 0 || world.game_time()? < deadline {
        return None;
    }
    let (rows, unloaded) = requirements(world, pos, &plan, machine)?;
    let output = if clipboard {
        written_clipboard(&rows, unloaded)
    } else {
        written_book(&rows, unloaded)
    };
    let produced = if let Some(previous) = machine.data.checklist_out.as_ref() {
        let quantity = count(previous);
        // A different or full document never overrides previously printed work.
        if with_count(previous, 1) != output || quantity >= stack_capacity(previous) {
            return None;
        }
        with_count(&output, quantity + 1)
    } else {
        output
    };
    // Keep the original medium if the completed document could not fit in a
    // native player stack. Never consume the paper and strand its output.
    if fastnbt::to_bytes(&produced).ok()?.len() > moddedmc_api::abi::MAX_STACK_DATA {
        return None;
    }
    let remaining = count(input).checked_sub(1)?;
    machine.data.checklist_in = (remaining > 0).then(|| with_count(input, remaining));
    machine.data.checklist_out = Some(produced);
    machine.data.checklist_due = if remaining == 0 {
        0
    } else {
        self::deadline(world)?
    };
    machine.write(world, pos)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rows_count_only_shortfall_first_then_checked_totals() {
        let req = BTreeMap::from([
            ("minecraft:oak_planks".into(), 9),
            ("minecraft:polished_andesite".into(), 70),
            ("minecraft:spruce_slab".into(), 22),
        ]);
        let present = BTreeMap::from([
            ("minecraft:oak_planks".into(), 20),
            ("minecraft:polished_andesite".into(), 3),
        ]);
        let result = rows(req, &present);
        assert_eq!(
            result
                .iter()
                .map(|r| (r.label.as_str(), r.count, r.missing))
                .collect::<Vec<_>>(),
            [
                ("Polished Andesite", 67, true),
                ("Spruce Slab", 22, true),
                ("Oak Planks", 9, false)
            ]
        );
    }

    #[test]
    fn real_clipboard_shape_preserves_readonly_larger_pages_and_check_marks() {
        let req: BTreeMap<_, _> = (0..10)
            .map(|i| (format!("minecraft:sample_{i}"), 4))
            .collect();
        let rows = rows(req, &BTreeMap::from([("minecraft:sample_9".into(), 8)]));
        let item = written_clipboard(&rows, true);
        let data = crate::filtering::settings(&item, "create:clipboard_content").unwrap();
        assert_eq!(data.get("read_only"), Some(&Value::Byte(1)));
        let Value::List(pages) = &data["pages"] else {
            panic!("clipboard requires page list");
        };
        assert_eq!(pages.len(), 2);
        let Value::List(last) = &pages[1] else {
            panic!("clipboard requires row list");
        };
        assert_eq!(
            crate::filtering::compound(last.last().unwrap()).unwrap()["checked"],
            Value::Byte(1)
        );
        let book = written_book(&rows, true);
        assert_eq!(item_id(&book), Some(WRITTEN));
    }
}
