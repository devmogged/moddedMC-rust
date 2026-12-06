use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    block_output::CellEdit,
    content::{self, Content, World, WorldExtension},
    entities::{self, EntitiesExtension},
    interaction::{BlockUseResult, UseBlock},
    multi_entity_cas,
    player_transactions::SlotEdit,
    stacks, tags,
};

const BRUSH: &str = "railways:paint_brush";
const OFFHAND_SLOT: u32 = 40;

type Stack = HashMap<String, Value>;

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::ContentEntityTransaction)?;
    multi_entity_cas::require_player_replacement()?;
    entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
    stacks::require()?;
    tags::require()?;
    Ok(())
}

pub(super) fn use_brush(context: &UseBlock<'_>) -> Option<BlockUseResult> {
    if !context.with_item || !context.main_hand {
        return None;
    }
    let player = context.player.filter(|player| player.may_build())?;
    let brush = context.stack.read()?;
    if item(&fastnbt::from_bytes::<Stack>(&brush).ok()?)? != BRUSH {
        return None;
    }

    let selected = player.player_selected_slot()?;
    let offhand = player.player_inventory_stack(OFFHAND_SLOT)?;
    let mut pitcher = fastnbt::from_bytes::<Stack>(&offhand).ok()?;
    let color = item(&pitcher)?
        .strip_prefix("railways:")?
        .strip_suffix("_paint_pitcher")?;
    let color = super::palettes::COLORS
        .iter()
        .find(|&&(key, _, _)| key == color && key != "netherite")?
        .0;
    let content = content::require().ok()?;
    let world = context.world;
    let mut plan = vec![paint_cell(
        world,
        content,
        context.position,
        context.state,
        color,
    )?];
    let selector = content.describe_state(context.state)?;
    if let Some((id, half)) = door_half(&selector) {
        let (delta, opposite) = if half == "lower" {
            (1, "upper")
        } else {
            (-1, "lower")
        };
        let other = Pos {
            y: context.position.y.checked_add(delta)?,
            ..context.position
        };
        let mut state = [content::UNLOADED_STATE];
        if !world.read(&[other], &mut state)
            || content
                .describe_state(state[0])
                .as_deref()
                .and_then(door_half)
                != Some((id, opposite))
        {
            return Some(BlockUseResult::Fail);
        }
        let Some(other) = paint_cell(world, content, other, state[0], color) else {
            return Some(BlockUseResult::Fail);
        };
        plan.push(other);
    }
    let cells = plan.iter().map(Repaint::edit).collect::<Vec<_>>();
    let (brush_after, paint_after) = if context.creative {
        (brush.clone(), offhand.clone())
    } else {
        let worn = stacks::require().ok()?.damage(&brush, 1)?;
        consume_paint(&mut pitcher)?;
        (worn, fastnbt::to_bytes(&pitcher).ok()?)
    };
    let slots = [
        SlotEdit {
            slot: selected,
            expected: &brush,
            replacement: &brush_after,
        },
        SlotEdit {
            slot: OFFHAND_SLOT,
            expected: &offhand,
            replacement: &paint_after,
        },
    ];
    let applied = multi_entity_cas::require_player_replacement()
        .ok()?
        .replace(world, player, &slots, &cells, None);
    Some(if applied {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}

fn item(stack: &Stack) -> Option<&str> {
    if let Value::String(id) = stack.get("id")? {
        Some(id)
    } else {
        None
    }
}

fn consume_paint(pitcher: &mut Stack) -> Option<()> {
    let components = pitcher
        .entry("components".to_owned())
        .or_insert_with(|| Value::Compound(HashMap::new()));
    let Value::Compound(components) = components else {
        return None;
    };
    if components.contains_key("minecraft:unbreakable") {
        return Some(());
    }
    let data = components
        .entry("minecraft:custom_data".to_owned())
        .or_insert_with(|| Value::Compound(HashMap::new()));
    let Value::Compound(data) = data else {
        return None;
    };
    let level = match data.get("FillLevel") {
        Some(Value::Int(level)) => *level,
        _ => super::release_items::MAX_LEVELS,
    };
    if level > 1 {
        data.insert("FillLevel".to_owned(), Value::Int(level - 1));
    } else {
        data.remove("FillLevel");
        components.remove("minecraft:max_stack_size");
        components.remove("minecraft:consumable");
        pitcher.insert(
            "id".to_owned(),
            Value::String("railways:empty_paint_pitcher".to_owned()),
        );
    }
    Some(())
}

struct Repaint {
    position: Pos,
    before: u32,
    after: u32,
    entity: Option<(content::EntitySnapshot, Vec<u8>)>,
}

impl Repaint {
    fn edit(&self) -> CellEdit<'_> {
        CellEdit {
            position: self.position,
            state: self.before,
            incarnation: self
                .entity
                .as_ref()
                .map_or(0, |(before, _)| before.incarnation),
            expected: self
                .entity
                .as_ref()
                .map(|(before, _)| before.nbt.as_slice()),
            replacement_state: self.after,
            replacement: self.entity.as_ref().map(|(_, after)| after.as_slice()),
        }
    }
}

fn paint_cell(
    world: World<'_>,
    content: Content,
    position: Pos,
    before: u32,
    color: &str,
) -> Option<Repaint> {
    let selector = content.describe_state(before)?;
    let (id, properties) = selector
        .split_once('[')
        .map_or((selector.as_str(), ""), |(id, _)| {
            (id, &selector[id.len()..])
        });
    if tags::require()
        .ok()?
        .contains("block", "railways:painting_blacklist", id)
    {
        return None;
    }
    let path = id.strip_prefix("railways:")?;
    let style = super::palettes::COLORS
        .iter()
        .filter(|&&(key, _, _)| key != "netherite")
        .filter_map(|&(key, _, _)| path.strip_prefix(key)?.strip_prefix('_'))
        .min_by_key(|suffix| suffix.len())
        .unwrap_or(path);
    if !style.contains("locometal") {
        return None;
    }
    let replacement = format!("railways:{color}_{style}");
    let after = content.state(&format!("{replacement}{properties}"))?;
    if before == after {
        return None;
    }
    let entity = match world.entity_snapshot(position) {
        Some(snapshot) => {
            let mut nbt = fastnbt::from_bytes::<Stack>(&snapshot.nbt).ok()?;
            if item(&nbt)? == id {
                nbt.insert("id".to_owned(), Value::String(replacement));
            }
            Some((snapshot, fastnbt::to_bytes(&nbt).ok()?))
        }
        None => None,
    };
    Some(Repaint {
        position,
        before,
        after,
        entity,
    })
}

fn door_half(selector: &str) -> Option<(&str, &str)> {
    let (id, properties) = selector.strip_suffix(']')?.split_once('[')?;
    if !id.ends_with("locometal_door") {
        return None;
    }
    let half = properties
        .split(',')
        .find_map(|property| property.strip_prefix("half="))?;
    matches!(half, "lower" | "upper").then_some((id, half))
}
