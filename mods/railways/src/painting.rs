use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    block_output::CellEdit,
    content::{self, BlockUpdate, Content, World, WorldExtension},
    entities::{self, EntitiesExtension},
    interaction::{BlockUseResult, UseBlock},
    multi_entity_cas,
    player_transactions::{self, BlockEntityEdit, SlotEdit},
    stacks, tags,
};

const BRUSH: &str = "railways:paint_brush";
const OFFHAND_SLOT: u32 = 40;

pub(super) type Stack = HashMap<String, Value>;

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
    let mut plan = Vec::new();
    let copycat = if let Some(kind) = super::copycat::copycat_kind(content, context.state) {
        // This new path is the ordinary paid two-hand operation. Keep other
        // Copycat owners, creative material, and the projectile path separate.
        if context.creative || !can_paint(kind) {
            return None;
        }
        Some(super::copycat::plan_brush_repaint(
            world,
            content,
            context.position,
            context.state,
            |material| {
                repainted_state(content, &content.describe_state(material)?, color)
                    .map(|(_, state)| state)
            },
        )?)
    } else {
        plan.push(paint_cell(
            world,
            content,
            context.position,
            context.state,
            color,
        )?);
        match other_door_half(world, content, context.position, context.state, color) {
            Ok(Some(other)) => plan.push(other),
            Ok(None) => {}
            Err(()) => return Some(BlockUseResult::Fail),
        }
        None
    };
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
    let applied = if let Some((expected, replacement)) = copycat {
        let applied = player_transactions::require().ok()?.compare(
            world,
            player,
            &slots,
            Some(BlockEntityEdit {
                position: context.position,
                expected: &expected,
                replacement: &replacement,
            }),
        );
        if applied {
            super::copycat::refresh(world, content, context.position);
        }
        applied
    } else {
        let cells = plan.iter().map(Repaint::edit).collect::<Vec<_>>();
        multi_entity_cas::require_player_replacement()
            .ok()?
            .replace(world, player, &slots, &cells, None)
    };
    Some(if applied {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}

pub(super) fn item(stack: &Stack) -> Option<&str> {
    if let Value::String(id) = stack.get("id")? {
        Some(id)
    } else {
        None
    }
}

fn consume_paint(pitcher: &mut Stack) -> Option<()> {
    if unbreakable(pitcher) {
        return Some(());
    }
    set_levels(pitcher, levels(pitcher)? - 1)
}

pub(super) fn unbreakable(pitcher: &Stack) -> bool {
    matches!(pitcher.get("components"), Some(Value::Compound(values)) if values.contains_key("minecraft:unbreakable"))
}

pub(super) fn levels(pitcher: &Stack) -> Option<i32> {
    let max = super::release_items::MAX_LEVELS;
    let data = match pitcher.get("components") {
        Some(Value::Compound(components)) => components.get("minecraft:custom_data"),
        None => None,
        _ => return None,
    };
    match data {
        Some(Value::Compound(data)) => match data.get("FillLevel") {
            Some(Value::Int(level)) if *level > 0 => Some((*level).min(max)),
            None => Some(max),
            _ => None,
        },
        None => Some(max),
        _ => None,
    }
}

pub(super) fn set_levels(pitcher: &mut Stack, level: i32) -> Option<()> {
    let components = pitcher
        .entry("components".to_owned())
        .or_insert_with(|| Value::Compound(HashMap::new()));
    let Value::Compound(components) = components else {
        return None;
    };
    let data = components
        .entry("minecraft:custom_data".to_owned())
        .or_insert_with(|| Value::Compound(HashMap::new()));
    let Value::Compound(data) = data else {
        return None;
    };
    if level > 0 {
        data.insert("FillLevel".to_owned(), Value::Int(level));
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

    fn apply(&self, world: World<'_>) -> bool {
        if let Some((before, after)) = &self.entity {
            return world.compare_replace_entity(self.position, before, self.after, Some(after));
        }
        world.compare_transition(
            BlockUpdate {
                position: self.position,
                state: self.after,
                flags: content::UPDATE_CLIENTS | content::UPDATE_KNOWN_SHAPE,
            },
            self.before,
            None,
        )
    }

    fn undo(&self, world: World<'_>) -> bool {
        if let Some((before, _)) = &self.entity {
            return world.entity_snapshot(self.position).is_some_and(|after| {
                after.state == self.after
                    && world.compare_replace_entity(
                        self.position,
                        &after,
                        self.before,
                        Some(&before.nbt),
                    )
            });
        }
        world.compare_transition(
            BlockUpdate {
                position: self.position,
                state: self.before,
                flags: content::UPDATE_CLIENTS | content::UPDATE_KNOWN_SHAPE,
            },
            self.after,
            None,
        )
    }
}

fn can_paint(id: &str) -> bool {
    tags::require().is_ok_and(|tags| !tags.contains("block", "railways:painting_blacklist", id))
}

fn paint_cell(
    world: World<'_>,
    content: Content,
    position: Pos,
    before: u32,
    color: &str,
) -> Option<Repaint> {
    let selector = content.describe_state(before)?;
    let (id, _) = selector.split_once('[').unwrap_or((&selector, ""));
    if !can_paint(id) {
        return None;
    }
    let (_, after) = repainted_state(content, &selector, color)?;
    if before == after {
        return None;
    }
    let entity = match world.entity_snapshot(position) {
        Some(snapshot) => {
            let mut nbt = fastnbt::from_bytes::<Stack>(&snapshot.nbt).ok()?;
            if item(&nbt)? == id {
                let replacement = content.describe_state(after)?;
                let id = replacement.split('[').next()?;
                nbt.insert("id".to_owned(), Value::String(id.to_owned()));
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

fn palette_style(id: &str) -> Option<(&'static str, &str)> {
    let path = id.strip_prefix("railways:")?;
    if !path.contains("locometal") {
        return None;
    }
    Some(
        super::palettes::COLORS
            .iter()
            .filter(|&&(key, _, _)| key != "netherite")
            .filter_map(|&(color, _, _)| {
                Some((color, path.strip_prefix(color)?.strip_prefix('_')?))
            })
            .min_by_key(|(_, suffix)| suffix.len())
            .unwrap_or(("netherite", path)),
    )
}

fn repainted_state(content: Content, selector: &str, color: &str) -> Option<(&'static str, u32)> {
    let id = selector.split('[').next()?;
    let (before, style) = palette_style(id)?;
    let prefix = if color == "netherite" {
        String::new()
    } else {
        format!("{color}_")
    };
    let after = content.state(&format!(
        "railways:{prefix}{style}{}",
        &selector[id.len()..]
    ))?;
    Some((before, after))
}

fn other_door_half(
    world: World<'_>,
    content: Content,
    position: Pos,
    state: u32,
    color: &str,
) -> Result<Option<Repaint>, ()> {
    let selector = content.describe_state(state).ok_or(())?;
    let Some((id, half)) = door_half(&selector) else {
        return Ok(None);
    };
    let (delta, opposite) = if half == "lower" {
        (1, "upper")
    } else {
        (-1, "lower")
    };
    let other = Pos {
        y: position.y.checked_add(delta).ok_or(())?,
        ..position
    };
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[other], &mut state)
        || content
            .describe_state(state[0])
            .as_deref()
            .and_then(door_half)
            != Some((id, opposite))
    {
        return Err(());
    }
    paint_cell(world, content, other, state[0], color)
        .map(Some)
        .ok_or(())
}

fn projectile_target(
    world: World<'_>,
    content: Content,
    position: Pos,
) -> Option<(u32, String, Option<u32>)> {
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[position], &mut state) {
        return None;
    }
    let selector = content.describe_state(state[0])?;
    let id = selector.split('[').next()?;
    if !can_paint(id) {
        return None;
    }
    let material = if matches!(id, super::copycat::ID | super::vent::ID) {
        Some(super::copycat::paint_material(world, content, position)?)
    } else {
        None
    };
    Some((state[0], selector, material))
}

pub(super) fn projectile_color(
    world: World<'_>,
    content: Content,
    position: Pos,
) -> Option<&'static str> {
    let (_, selector, material) = projectile_target(world, content, position)?;
    let selector = match material {
        Some(material) => content.describe_state(material)?,
        None => selector,
    };
    palette_style(selector.split('[').next()?).map(|(color, _)| color)
}

pub(super) fn projectile_repaint(
    world: World<'_>,
    content: Content,
    position: Pos,
    color: &str,
) -> bool {
    let Some((before, _, copycat)) = projectile_target(world, content, position) else {
        return false;
    };
    if let Some(material) = copycat {
        return content
            .describe_state(material)
            .and_then(|selector| repainted_state(content, &selector, color))
            .is_some_and(|(_, next)| {
                next != material
                    && super::copycat::repaint_material(world, content, position, material, next)
            });
    }
    let Some(cell) = paint_cell(world, content, position, before, color) else {
        return false;
    };
    let Ok(other) = other_door_half(world, content, position, before, color) else {
        return false;
    };
    if !cell.apply(world) {
        return false;
    }
    if let Some(other) = other {
        if !other.apply(world) {
            cell.undo(world);
            return false;
        }
        world.update_neighbors(other.position);
    }
    world.update_neighbors(position);
    true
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
