//! The released Schematicannon paper printer: a paid medium becomes a readable
//! snapshot of remaining materials and the supplies in the touching inventories.
use super::{execution, plan::Plan, storage::Machine};
use crate::{
    belt_inventory::{count, with_count},
    processing_recipes::item_id,
};
use fastnbt::{Value, nbt};
use moddedmc_api::{Pos, content::World};
use std::{collections::BTreeMap, sync::Arc};

pub(super) const BOOK: &str = "minecraft:book";
pub(super) const WRITTEN: &str = "minecraft:written_book";
pub(super) const CLIPBOARD: &str = crate::clipboard::ID;
const NAME: &str = "Material Checklist";
const BOOK_TITLE: &str = "§9Material Checklist";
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
// The ordinary Cannon break transaction can include its own one-item drop
// and the four other saved stack rows (schematic, powder, paper, blank).
// A Clipboard is a physical singleton, so reserve those rows of the native
// atomic drop list. Paid in-flight/pending parts are outside this new scope.
const ORDINARY_OTHER_DROP_ROWS: usize = 5;

fn family_capacity(clipboard: bool) -> i32 {
    if clipboard {
        i32::try_from(
            moddedmc_api::abi::MAX_BLOCK_BREAK_DROPS - ORDINARY_OTHER_DROP_ROWS,
        )
        .unwrap_or_default()
    } else {
        99
    }
}

/// Conservative ordinary non-archive journal headroom. Reserve the largest
/// native source block-entity image, one native stack envelope for cell and
/// journal framing, and the other five potential stack publications. A new
/// default native ItemEntity adds only fixed metadata to its exact stack;
/// use the native entity data ceiling as a generous per-publication reserve.
/// This is not an admission for arbitrary custom loot or in-flight parts.
fn clipboard_capacity(item: &Value) -> i32 {
    use moddedmc_api::abi::{
        MAX_BLOCK_ENTITY_BYTES, MAX_ENTITY_DATA_BYTES, MAX_SAVED_DATA_BYTES, MAX_STACK_BYTES,
    };
    let Ok(bytes) = fastnbt::to_bytes(&with_count(item, 1)) else {
        return 0;
    };
    let budget = MAX_SAVED_DATA_BYTES.saturating_sub(
        MAX_BLOCK_ENTITY_BYTES
            + MAX_STACK_BYTES
            + ORDINARY_OTHER_DROP_ROWS * (MAX_STACK_BYTES + MAX_ENTITY_DATA_BYTES),
    );
    let per_copy = bytes.len().saturating_add(MAX_ENTITY_DATA_BYTES);
    // Keep the original single Clipboard admission. Additional copies are
    // bounded by both the real native publication rows and byte headroom.
    i32::try_from((budget / per_copy).max(1))
        .unwrap_or(i32::MAX)
        .min(family_capacity(true))
}

/// Internal aggregate and legal physical stack sizes are distinct. The
/// written-book ceiling is unchanged; ordinary Clipboard aggregates obey
/// the existing native atomic-drop bounds, not the released larger ceiling.
pub(super) fn output_capacity(item: &Value) -> i32 {
    match item_id(item) {
        Some(WRITTEN) => family_capacity(false),
        Some(CLIPBOARD) => clipboard_capacity(item),
        _ => 0,
    }
}

struct PaperAdmission {
    copies: i32,
    capacity: i32,
    expanded: bool,
}

fn paper_admission(output: Option<&Value>, clipboard: bool) -> Option<PaperAdmission> {
    let copies = match output {
        Some(item) => output_count(item)?,
        None => 0,
    };
    // The release uses the newly paid medium's family and replaces the
    // existing output image, retaining its paid count plus this one copy.
    // Only a cross-family or additional Clipboard copy is newly admitted.
    let family = if clipboard { CLIPBOARD } else { WRITTEN };
    Some(PaperAdmission {
        copies,
        capacity: family_capacity(clipboard),
        expanded: output.is_some_and(|item| clipboard || item_id(item) != Some(family)),
    })
}

/// Additional Clipboard copies use the bounded ordinary settled drop
/// budget. Prevent a later print from admitting extra paid flight rows
/// until the player withdraws enough copies through the existing menu.
pub(super) fn multiple_clipboards(output: Option<&Value>) -> bool {
    output.is_some_and(|item| item_id(item) == Some(CLIPBOARD) && count(item) > 1)
}

pub(super) fn output_count(item: &Value) -> Option<i32> {
    let n = count(item);
    (1..=output_capacity(item)).contains(&n).then_some(n)
}

/// Earlier Cannon outputs saved the generated filterable title in its accepted
/// short form. The native exact drop codec writes the same text in raw form.
/// Restrict the migration to this Cannon's own authored checklist identity.
pub(super) fn canonical_output(item: &Value) -> Value {
    let mut image = item.clone();
    let Some(WRITTEN) = item_id(item) else {
        return image;
    };
    if let Value::Compound(fields) = &mut image
        && let Some(Value::Compound(components)) = fields.get_mut("components")
        && let Some(Value::Compound(book)) = components.get_mut("minecraft:written_book_content")
        && matches!(book.get("author"), Some(Value::String(author)) if author == "Schematicannon")
        && matches!(book.get("title"), Some(Value::String(title)) if title == BOOK_TITLE)
    {
        book.insert("title".into(), nbt!({"raw": {"text": BOOK_TITLE}}));
    }
    image
}

/// Expose only legal physical stacks, never the internal aggregate.
pub(super) fn physical_output(item: &Value) -> Option<Vec<Vec<u8>>> {
    let item = canonical_output(item);
    let mut remaining = output_count(&item)?;
    let maximum = stack_capacity(&item);
    let mut parts = Vec::new();
    while remaining > 0 {
        let n = remaining.min(maximum);
        parts.push(fastnbt::to_bytes(&with_count(&item, n)).ok()?);
        remaining -= n;
    }
    Some(parts)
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
                "title": {"raw": {"text": BOOK_TITLE}}, "author": "Schematicannon",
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

/// One loaded Cannon's continuous paper run, discarded on unload or refill.
pub(super) struct PaperSeries {
    incarnation: u64,
    rows: Vec<Row>,
    unloaded: bool,
}

pub(super) enum PaperResult {
    Closed,
    Continuing(Arc<PaperSeries>),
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

pub(super) fn finish(
    world: World<'_>,
    pos: Pos,
    machine: &mut Machine,
    previous: Option<Arc<PaperSeries>>,
) -> Option<PaperResult> {
    let plan = Plan::read(machine.data.schematic.as_ref()?)?;
    if plan.world_empty() || !plan.near(pos) {
        return None;
    }
    let input = machine.data.checklist_in.as_ref()?;
    let clipboard = item_id(input) == Some(CLIPBOARD);
    if !medium(input) {
        return None;
    }
    let admission = paper_admission(machine.data.checklist_out.as_ref(), clipboard)?;
    if admission.expanded {
        // Only an ordinary paused plan with no already-paid pending or
        // in-flight parts can add a new family/Clipboard aggregate here.
        // A concurrent printer start changes the guarded Cannon preimage.
        let feed = super::storage::SavedFeed::read(world, pos)?.feed();
        if machine.data.running || !feed.pending.is_empty() || !feed.flights.is_empty() {
            return None;
        }
    }
    if admission.copies >= admission.capacity {
        // The released full written-book output and the bounded ordinary
        // Clipboard output refuse without consuming another physical medium.
        machine.data.checklist_due = 0;
        return machine.write(world, pos)?.then_some(PaperResult::Closed);
    }
    let deadline = machine.data.checklist_due;
    if deadline == 0 || world.game_time()? < deadline {
        return None;
    }
    let series = if let Some(series) =
        previous.filter(|series| series.incarnation == machine.before.incarnation)
    {
        series
    } else {
        let (rows, unloaded) = requirements(world, pos, &plan, machine)?;
        Arc::new(PaperSeries {
            incarnation: machine.before.incarnation,
            rows,
            unloaded,
        })
    };
    let output = if clipboard {
        written_clipboard(&series.rows, series.unloaded)
    } else {
        written_book(&series.rows, series.unloaded)
    };
    // Each newly paid medium replaces the document family and preserves
    // the existing paid copies as the release does.
    let produced = with_count(&output, admission.copies.checked_add(1)?);
    if count(&produced) > output_capacity(&produced) {
        // The prospective new document may need more bytes than the old
        // one. Keep the paid input and let withdrawal reopen the headroom.
        machine.data.checklist_due = 0;
        return machine.write(world, pos)?.then_some(PaperResult::Closed);
    }
    // Keep the original medium if the completed document could not fit in a
    // native player stack. Never consume the paper and strand its output.
    if fastnbt::to_bytes(&produced).ok()?.len() > moddedmc_api::abi::MAX_STACK_DATA {
        return None;
    }
    let remaining = count(input).checked_sub(1)?;
    let continuing = remaining > 0 && count(&produced) < output_capacity(&produced);
    machine.data.checklist_in = (remaining > 0).then(|| with_count(input, remaining));
    machine.data.checklist_out = Some(produced);
    machine.data.checklist_due = if continuing {
        self::deadline(world)?
    } else {
        0
    };
    machine.write(world, pos)?.then_some(if continuing {
        PaperResult::Continuing(series)
    } else {
        PaperResult::Closed
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paid_family_replaces_the_image_with_all_copies_and_legal_drop_rows() {
        let book = written_book(&[], false);
        let clipboard = written_clipboard(&[], false);
        let Some(to_clipboard) = paper_admission(Some(&book), true) else {
            panic!("ordinary cross-family output");
        };
        assert_eq!(to_clipboard.copies, 1);
        assert!(to_clipboard.expanded);
        let two = with_count(&clipboard, to_clipboard.copies + 1);
        assert!(multiple_clipboards(Some(&two)));
        assert!(!multiple_clipboards(Some(&clipboard)));
        assert!(!multiple_clipboards(Some(&with_count(&book, 99))));
        assert!(!multiple_clipboards(None));
        let Some(to_book) = paper_admission(Some(&two), false) else {
            panic!("ordinary reverse-family output");
        };
        assert_eq!(to_book.copies, 2);
        assert!(to_book.expanded);
        assert_eq!(to_book.capacity, 99);
        assert_eq!(
            count(&with_count(&book, to_book.copies + 1)),
            3
        );
        let limit = output_capacity(&clipboard);
        assert_eq!(
            usize::try_from(limit).unwrap_or_default() + ORDINARY_OTHER_DROP_ROWS,
            moddedmc_api::abi::MAX_BLOCK_BREAK_DROPS
        );
        let full = with_count(&clipboard, limit);
        let Some(parts) = physical_output(&full) else {
            panic!("legal ordinary Clipboard drops");
        };
        assert_eq!(parts.len(), usize::try_from(limit).unwrap_or_default());
        for part in parts {
            assert_eq!(fastnbt::from_bytes::<Value>(&part).ok(), Some(clipboard.clone()));
        }
        assert!(physical_output(&with_count(&clipboard, limit + 1)).is_none());
        // A larger ordinary document reserves native byte headroom rather
        // than admitting all row slots blindly. The original singleton still
        // remains a legal physical output.
        let mut larger = clipboard.clone();
        let Value::Compound(fields) = &mut larger else {
            panic!("clipboard stack");
        };
        let Some(Value::Compound(components)) = fields.get_mut("components") else {
            panic!("clipboard components");
        };
        let Some(Value::Compound(data)) = components.get_mut("minecraft:custom_data") else {
            panic!("clipboard custom data");
        };
        data.insert("test_padding".into(), Value::ByteArray(fastnbt::ByteArray::new(
            vec![0; moddedmc_api::abi::MAX_STACK_DATA / 2],
        )));
        let larger_limit = output_capacity(&larger);
        assert!(larger_limit > 0 && larger_limit < limit);
        assert!(physical_output(&larger).is_some());
        assert!(physical_output(&with_count(&larger, larger_limit + 1)).is_none());
        let Some(unchanged) = paper_admission(Some(&with_count(&book, 99)), false) else {
            panic!("existing book capacity");
        };
        assert_eq!(unchanged.copies, unchanged.capacity);
        assert!(!unchanged.expanded);
    }

    #[test]
    fn written_book_aggregate_splits_to_native_limits_without_changing_components() {
        let book = written_book(&[], false);
        let full = with_count(&book, 99);
        assert_eq!(output_capacity(&full), 99);
        assert_eq!(output_count(&full), Some(99));
        assert!(output_count(&with_count(&book, 100)).is_none());
        let parts = physical_output(&full).unwrap();
        let stacks = parts
            .iter()
            .map(|bytes| fastnbt::from_bytes::<Value>(bytes).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            stacks.iter().map(count).collect::<Vec<_>>(),
            [16, 16, 16, 16, 16, 16, 3]
        );
        assert!(stacks.iter().all(|stack| with_count(stack, 1) == book));
        let mut legacy = full;
        let Value::Compound(fields) = &mut legacy else {
            panic!("book image")
        };
        let Some(Value::Compound(components)) = fields.get_mut("components") else {
            panic!("components")
        };
        let Some(Value::Compound(content)) = components.get_mut("minecraft:written_book_content")
        else {
            panic!("written content")
        };
        content.insert("title".into(), Value::String(BOOK_TITLE.into()));
        assert_eq!(canonical_output(&legacy), with_count(&book, 99));
        assert_eq!(
            physical_output(&legacy)
                .unwrap()
                .iter()
                .map(|bytes| fastnbt::from_bytes::<Value>(bytes).unwrap())
                .collect::<Vec<_>>(),
            stacks
        );
    }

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
