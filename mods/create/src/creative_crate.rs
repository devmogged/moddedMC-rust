//! Create's Creative Crate supplies its configured sample without depletion and voids inputs.
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, Content, ContentEvent, Placement, ShapeBox, State, World},
    interaction::{BlockUseResult, UseBlock},
    item_input::{Offer, Take},
};

use crate::{
    CONTENT, DIRECTIONS, STACKS, StateIds, WRENCH,
    belt_inventory::{self, TransportedItemStack, count, with_count},
    belt_tunnel::read,
    filtering::{self, Filter},
    processing_recipes::item_id,
};

pub(crate) const ID: &str = "create:creative_crate";
type Tag = HashMap<String, Value>;

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let props: Vec<_> = DIRECTIONS
        .iter()
        .map(|facing| format!("facing={facing}"))
        .collect();
    let states: Vec<_> = props
        .iter()
        .map(|properties| State {
            properties,
            physical: "minecraft:iron_block",
            model: "",
            rotating_model: "create:block/crate/creative/single",
            x: 0,
            y: 0,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: &[ShapeBox {
                min: [1, 0, 1],
                max: [15, 14, 15],
            }],
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Creative Crate",
            entity: ID,
            item_model: "create:item/creative_crate",
            states: &states,
        },
        Some(crate::placed_state),
    )
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for facing in DIRECTIONS {
        states.add(content, ID, &format!("facing={facing}"), None);
    }
}

pub(crate) fn is_crate(states: &StateIds, id: u32) -> bool {
    states.by_id.get(&id).is_some_and(|entry| entry.block == ID)
}

pub(crate) fn place(args: Placement<'_>) -> Option<u32> {
    let facing = crate::nearest_looking_direction(args.yaw, args.pitch);
    CONTENT
        .get()?
        .state(&format!("{ID}[facing={}]", DIRECTIONS[usize::from(facing)]))
}

fn load(world: World<'_>, pos: Pos) -> Option<Tag> {
    fastnbt::from_bytes(&world.entity(pos)?).ok()
}

fn sample(tag: &Tag) -> Option<&Value> {
    tag.get("Filter")
        .filter(|item| item_id(item).is_some_and(|id| id != "minecraft:air") && count(item) > 0)
}

pub(crate) fn mounted_sample(tag: &Tag) -> Option<&Value> {
    sample(tag)
}

pub(crate) fn capture_mounted(world: World<'_>, pos: Pos) -> Option<Tag> {
    let mut tag = load(world, pos)?;
    for key in ["x", "y", "z"] {
        tag.remove(key);
    }
    Some(tag)
}

fn sample_pose(pos: [i32; 3], interpolation: i32) -> moddedmc_api::stacks::ItemDisplay {
    let mut shown = belt_inventory::item_display(
        [
            f64::from(pos[0]) + 0.5,
            f64::from(pos[1]) + 13.5 / 16.0,
            f64::from(pos[2]) + 0.5,
        ],
        0,
        true,
    );
    shown.rotation = [
        -std::f32::consts::FRAC_1_SQRT_2,
        0.0,
        0.0,
        std::f32::consts::FRAC_1_SQRT_2,
    ];
    shown.scale = 0.24;
    shown.interpolation = interpolation;
    shown
}

#[derive(Clone, Debug)]
pub(crate) struct MountedSample {
    local: [i32; 3],
    sample: TransportedItemStack,
}

impl MountedSample {
    pub(crate) fn capture(
        local: [i32; 3],
        entry: &crate::contraption::PaletteEntry,
        tag: &Tag,
    ) -> Option<Self> {
        (entry.name == ID).then_some(())?;
        Some(Self {
            local,
            sample: TransportedItemStack::new(sample(tag)?.clone()),
        })
    }
    pub(crate) fn show(
        &mut self,
        world: World<'_>,
        transform: crate::contraption::StructureTransform,
        translation: [f32; 3],
        interpolation: i32,
    ) {
        if let Some(&displays) = crate::DISPLAYS.get() {
            belt_inventory::render_stack(
                world,
                displays,
                &mut self.sample,
                transform.item_display(sample_pose(self.local, interpolation), translation),
            );
        }
    }
    pub(crate) fn clear(self, world: World<'_>) {
        belt_inventory::remove_display(world, &self.sample);
    }
}

fn supply(tag: &Tag, slot: u32, amount: i32, max: i32, expected: Option<&Value>) -> Option<Value> {
    if slot != 0 || amount <= 0 || max <= 0 {
        return None;
    }
    let item = sample(tag)?;
    if expected.is_some_and(|expected| !filtering::same_item(item, expected, true)) {
        return None;
    }
    Some(with_count(item, amount.min(max)))
}

pub(crate) fn receive(offer: Offer<'_>) -> u32 {
    if is_at(offer.world, offer.position)
        && fastnbt::from_bytes::<Value>(offer.stack).is_ok_and(|item| valid(&item))
    {
        1
    } else {
        0
    }
}

pub(crate) fn is_at(world: World<'_>, pos: Pos) -> bool {
    crate::states().is_some_and(|states| is_crate(states, read(world, pos)))
}

fn valid(item: &Value) -> bool {
    item_id(item).is_some_and(|id| id != "minecraft:air") && count(item) > 0
}

fn owned_filter(item: &Value) -> bool {
    item_id(item)
        .is_some_and(|id| matches!(id, crate::list_filter::ID | crate::attribute_filter::ID))
}

pub(crate) fn insert(item: &Value) -> i32 {
    if valid(item) { count(item) } else { 0 }
}

pub(crate) fn extract_batch(
    world: World<'_>,
    pos: Pos,
    amount: i32,
    accepts: Option<&dyn Fn(&Value) -> bool>,
) -> Option<Value> {
    let tag = load(world, pos)?;
    let item = sample(&tag)?;
    let max = STACKS
        .get()?
        .info(&fastnbt::to_bytes(item).ok()?)?
        .max_count as i32;
    supply(&tag, 0, amount, max, None).filter(|item| accepts.is_none_or(|test| test(item)))
}

// Host automation probes and takes from the same bottomless sample. Native
// Create transfers use extract_batch directly and do not re-enter host callbacks.
pub(crate) fn extract(take: Take<'_>) -> Option<Vec<u8>> {
    if !is_at(take.world, take.position) {
        return None;
    }
    let expected = take
        .expected
        .map(fastnbt::from_bytes::<Value>)
        .transpose()
        .ok()?;
    if take.slot != 0 {
        return None;
    }
    fastnbt::to_bytes(&extract_batch(
        take.world,
        take.position,
        1,
        Some(&|item| {
            expected
                .as_ref()
                .is_none_or(|e| filtering::same_item(item, e, true))
        }),
    )?)
    .ok()
}

pub(crate) fn use_block(context: &mut UseBlock<'_>) -> BlockUseResult {
    // Release ValueSettingsInputHandler ignores crouching and passes the
    // interaction's actual hand to FilteringBehaviour.onShortInteract.
    if context.sneaking {
        return BlockUseResult::Pass;
    }
    if context.face != 1 || !context.player.is_some_and(|player| player.may_build()) {
        return BlockUseResult::TryEmptyHand;
    }
    let item = context
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
        .filter(valid);
    if item
        .as_ref()
        .and_then(item_id)
        .is_some_and(|id| id == WRENCH || id == crate::arm::ID)
    {
        return BlockUseResult::Pass;
    }
    let [x, y, z] = context.hit;
    if (x - 0.5).powi(2) + (y - 13.5 / 16.0).powi(2) + (z - 0.5).powi(2) >= 0.25_f32.powi(2) {
        return BlockUseResult::TryEmptyHand;
    }
    let Some(mut tag) = load(context.world, context.position) else {
        return BlockUseResult::Fail;
    };
    let previous = tag.remove("Filter");
    if let Some(item) = &item {
        tag.insert("Filter".into(), with_count(item, 1));
    }
    if !fastnbt::to_bytes(&tag)
        .is_ok_and(|bytes| context.world.set_entity(context.position, &bytes))
    {
        return BlockUseResult::Fail;
    }
    // Commit the replacement before returning an installed filter or consuming a new one.
    if !context.creative && item.as_ref().is_some_and(owned_filter) {
        context.stack.shrink(1);
    }
    if let Some(previous) = previous.filter(owned_filter) {
        let already_owned = context.creative
            && context.player.is_some_and(|player| {
                (0..36).any(|slot| {
                    player
                        .player_inventory_stack(slot)
                        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
                        .is_some_and(|stack| filtering::same_item(&previous, &stack, true))
                })
            });
        if !already_owned && !fastnbt::to_bytes(&previous).is_ok_and(|bytes| context.give(&bytes)) {
            let mut filter = Filter::default();
            filter.stack = Some(previous);
            filter.drop_item(context.world, context.position);
        }
    }
    context.action_bar(&format!(
        "Supply: {}",
        item.as_ref().and_then(item_id).unwrap_or("empty")
    ));
    BlockUseResult::Success
}

#[derive(Default)]
pub(crate) struct Visuals {
    active: HashMap<Pos, Option<TransportedItemStack>>,
}

impl Visuals {
    pub(crate) fn event(&mut self, world: World<'_>, states: &StateIds, event: &ContentEvent) {
        if !is_crate(states, event.state) && !is_crate(states, event.previous) {
            return;
        }
        let pos = event.position;
        if event.reason != content::UNLOADED && is_crate(states, read(world, pos)) {
            self.active.entry(pos).or_default();
        } else if let Some(Some(display)) = self.active.remove(&pos) {
            belt_inventory::remove_display(world, &display);
        }
    }

    pub(crate) fn tick(&mut self, world: World<'_>, states: &StateIds, time: u64) {
        if !time.is_multiple_of(5) {
            return;
        }
        self.active.retain(|&pos, display| {
            if !is_crate(states, read(world, pos)) {
                if let Some(display) = display.take() {
                    belt_inventory::remove_display(world, &display);
                }
                return false;
            }
            let tag = load(world, pos).unwrap_or_default();
            let mut shown = belt_inventory::item_display(
                [
                    f64::from(pos.x) + 0.5,
                    f64::from(pos.y) + 13.5 / 16.0,
                    f64::from(pos.z) + 0.5,
                ],
                0,
                true,
            );
            shown.rotation = [
                -std::f32::consts::FRAC_1_SQRT_2,
                0.0,
                0.0,
                std::f32::consts::FRAC_1_SQRT_2,
            ];
            shown.scale = 0.24;
            filtering::render(world, sample(&tag), display, shown);
            true
        });
    }
}

pub(crate) fn replaced(world: World<'_>, event: &ContentEvent) {
    let Some(states) = crate::states() else {
        return;
    };
    if matches!(
        event.reason,
        content::UNLOADED | content::MOVED_STATE_CHANGED
    ) || !is_crate(states, event.previous)
        || is_crate(states, event.state)
    {
        return;
    }
    let Some(tag) = load(world, event.position) else {
        return;
    };
    let mut filter = Filter::default();
    filter.stack = sample(&tag).cloned();
    filter.drop_item(world, event.position);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_component_supply_is_bottomless_and_slot_one_is_empty() {
        let item = fastnbt::nbt!({"id":"minecraft:shears","count":1i32,"components":{"minecraft:damage":5i32}});
        let other = fastnbt::nbt!({"id":"minecraft:shears","count":1i32,"components":{"minecraft:damage":6i32}});
        let tag = Tag::from([("Filter".into(), item.clone())]);
        for _ in 0..100 {
            assert_eq!(supply(&tag, 0, 64, 1, Some(&item)), Some(item.clone()));
        }
        assert_eq!(supply(&tag, 1, 1, 1, None), None);
        assert_eq!(supply(&tag, 0, 1, 1, Some(&other)), None);
        assert_eq!(sample(&tag), Some(&item));
        assert_eq!(supply(&Tag::new(), 0, 1, 64, None), None);
    }

    #[test]
    fn supply_caps_at_native_limit_and_voiding_does_not_change_sample() {
        let item = fastnbt::nbt!({"id":"minecraft:diamond","count":1i32});
        let tag = Tag::from([("Filter".into(), item.clone())]);
        assert_eq!(supply(&tag, 0, 128, 64, None), Some(with_count(&item, 64)));
        assert_eq!(supply(&tag, 0, 0, 64, None), None);
        assert_eq!(insert(&with_count(&item, 37)), 37);
        assert_eq!(insert(&with_count(&item, 0)), 0);
        assert_eq!(sample(&tag), Some(&item));
    }
}
