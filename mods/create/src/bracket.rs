//! Wooden and metal brackets attached to shafts, cogwheels and pipes.

use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, Content, ContentEvent, State, World},
    effects::SOUND_BLOCKS,
    interaction::{BlockUseResult, UseBlock, UseOnBlock, UseResult},
    player_transactions::{self, BlockEntityEdit, SlotEdit},
    stacks::ItemDisplay,
};

use crate::{
    DIRECTIONS, EFFECTS, SHAFT, STACKS, StateIds, WRENCH, belt,
    belt_tunnel::read,
    contraption::{PaletteEntry, StructureTransform},
    directed_detector::orientation,
    display_model::ModelDisplay,
    fluids::runtime,
    kinetics::{Kind, face_axis},
    manual_machine_pickup::same_saved_stack,
    nearest_looking_direction, with_world,
};

const BRACKET: &str = "Bracket";
const ALONG_FIRST: &str = "axis_along_first";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Material {
    Wooden,
    Metal,
}

impl Material {
    const fn id(self) -> &'static str {
        match self {
            Self::Wooden => "create:wooden_bracket",
            Self::Metal => "create:metal_bracket",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        [Self::Wooden, Self::Metal]
            .into_iter()
            .find(|material| material.id() == id)
    }

    const fn path(self) -> &'static str {
        match self {
            Self::Wooden => "wooden",
            Self::Metal => "metal",
        }
    }

    const fn block(self) -> &'static str {
        match self {
            Self::Wooden => "minecraft:scaffolding",
            Self::Metal => "minecraft:netherite_block",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Profile {
    Pipe,
    Cog,
    Shaft,
}

impl Profile {
    const ALL: [Self; 3] = [Self::Pipe, Self::Cog, Self::Shaft];

    const fn name(self) -> &'static str {
        match self {
            Self::Pipe => "pipe",
            Self::Cog => "cog",
            Self::Shaft => "shaft",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Attachment {
    material: Material,
    profile: Profile,
    facing: u8,
    along_first: bool,
}

impl Attachment {
    /// BracketBlock.getSuitableBracket.
    fn suitable(material: Material, profile: Profile, axis: u8, facing: u8) -> Option<Self> {
        let face_axis = face_axis(facing);
        (face_axis != axis).then_some(Self {
            material,
            profile,
            facing,
            along_first: axis != if face_axis == 2 { 1 } else { 2 },
        })
    }

    fn properties(self) -> String {
        format!(
            "{ALONG_FIRST}={},facing={},type={}",
            self.along_first,
            DIRECTIONS[usize::from(self.facing)],
            self.profile.name()
        )
    }

    fn variant(self) -> String {
        let mount = if self.facing < 2 { "ground" } else { "wall" };
        format!("{}/{mount}_{}", self.profile.name(), self.material.path())
    }

    fn angles(self) -> (i16, i16) {
        match self.facing {
            0 | 1 => (
                if self.facing == 0 { 180 } else { 0 },
                i16::from(self.along_first) * 90,
            ),
            face => (
                i16::from((face_axis(face) == 0) == self.along_first) * 90,
                (450 - belt::horizontal_angle(face)) % 360,
            ),
        }
    }

    fn palette(self) -> PaletteEntry {
        PaletteEntry::parse(&format!("{}[{}]", self.material.id(), self.properties()))
    }

    fn from_palette(palette: &PaletteEntry) -> Option<Self> {
        let props = &palette.properties;
        Some(Self {
            material: Material::from_id(&palette.name)?,
            profile: Profile::ALL.into_iter().find(|profile| {
                props
                    .get("type")
                    .is_some_and(|value| value == profile.name())
            })?,
            facing: DIRECTIONS
                .iter()
                .position(|&value| props.get("facing").is_some_and(|prop| prop == value))?
                as u8,
            along_first: props.get(ALONG_FIRST)?.parse().ok()?,
        })
    }

    pub(crate) fn saved(nbt: &HashMap<String, Value>) -> Option<Self> {
        Self::from_palette(&fastnbt::from_value(nbt.get(BRACKET)?).ok()?)
    }

    fn show(
        self,
        world: World<'_>,
        position: [f64; 3],
        display: &mut ModelDisplay,
        transform: impl FnOnce(ItemDisplay) -> ItemDisplay,
    ) {
        let (x, y) = self.angles();
        display.show(
            world,
            &format!("create:moddedmc/parts/bracket/{}", self.variant()),
            &transform(ItemDisplay {
                position,
                rotation: orientation(x, y),
                scale: 1.0,
                context: 0,
                interpolation: 0,
            }),
        );
    }

    fn stack(self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(&fastnbt::nbt!({"id": self.material.id(), "count": 1i32})).ok()
    }

    fn drop(self, world: World<'_>, pos: Pos) {
        if let (Some(stacks), Some(stack)) = (STACKS.get(), self.stack()) {
            stacks.spawn(world, center(pos), [0.0, 0.125, 0.0], &stack);
        }
    }
}

fn center(pos: Pos) -> [f64; 3] {
    pos.center()
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (material, name) in [
        (Material::Wooden, "Wooden Bracket"),
        (Material::Metal, "Metal Bracket"),
    ] {
        let variants: Vec<_> = Profile::ALL
            .into_iter()
            .flat_map(|profile| {
                [2, 0, 1, 3, 4, 5].into_iter().flat_map(move |facing| {
                    [true, false].map(|along_first| Attachment {
                        material,
                        profile,
                        facing,
                        along_first,
                    })
                })
            })
            .map(|bracket| {
                (
                    bracket,
                    bracket.properties(),
                    format!("create:block/bracket/{}", bracket.variant()),
                )
            })
            .collect();
        let states: Vec<_> = variants
            .iter()
            .map(|(bracket, properties, model)| {
                let (x, y) = bracket.angles();
                State {
                    properties,
                    physical: "minecraft:stone",
                    model,
                    rotating_model: "",
                    x,
                    y,
                    orientation: orientation(x, y),
                    shape: &[],
                }
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id: material.id(),
                display_name: name,
                entity: material.id(),
                item_model: &format!("create:item/{}_bracket", material.path()),
                states: &states,
            },
            None,
        )?;
        content.set_block_material(
            registry,
            material.id(),
            &content::BlockMaterial {
                template: material.block(),
                hardness: Some(0.0),
                map_color: None,
            },
        )?;
    }
    Ok(())
}

fn support(states: &StateIds, state: u32) -> Option<(Profile, Option<u8>)> {
    match states.kind(state) {
        Some(Kind::Shaft(axis)) => Some((Profile::Shaft, Some(axis))),
        Some(Kind::Small(axis) | Kind::Large(axis)) => Some((Profile::Cog, Some(axis))),
        _ => runtime::bracket_axis(state).map(|axis| (Profile::Pipe, axis)),
    }
}

fn plain_stack(material: Material, count: i32) -> Value {
    fastnbt::nbt!({"id": material.id(), "count": count})
}

/// The native give route prefers an existing identical stack, then the first
/// empty main slot. This branch has a real selected Wrench and empty offhand,
/// so neither can merge and neither is an empty main destination.
fn return_slot(
    material: Material,
    slots: &[(u32, Vec<u8>)],
    capacity: impl Fn(&[u8], u32) -> Option<u32>,
) -> Result<Option<(usize, Vec<u8>)>, ()> {
    for (index, (_, bytes)) in slots.iter().enumerate() {
        if bytes.is_empty() {
            continue;
        }
        let item: Value = fastnbt::from_bytes(bytes).map_err(|_| ())?;
        let count = crate::belt_inventory::count(&item);
        let count_u32 = u32::try_from(count).map_err(|_| ())?;
        if count_u32 == 0 {
            return Err(());
        }
        if !same_saved_stack(&plain_stack(material, count), bytes) {
            continue;
        }
        let next = count.checked_add(1).ok_or(())?;
        let limit = capacity(bytes, count_u32).ok_or(())?;
        if count_u32 > limit {
            return Err(());
        }
        if u32::try_from(next).map_err(|_| ())? <= limit {
            let credit = fastnbt::to_bytes(&plain_stack(material, next)).map_err(|_| ())?;
            return Ok(Some((index, credit)));
        }
    }
    let Some(index) = slots
        .iter()
        .position(|(slot, bytes)| *slot < 36 && bytes.is_empty())
    else {
        return Ok(None);
    };
    let credit = fastnbt::to_bytes(&plain_stack(material, 1)).map_err(|_| ())?;
    Ok(Some((index, credit)))
}

/// Read the physical ordinary slots for a staged block use. The archive
/// snapshot and overflow-give APIs are deliberately unavailable during this
/// callback; the block transaction compares every observed slot at commit.
fn paid_return(
    context: &UseBlock<'_>,
    selected: u32,
    hand: &[u8],
    cell: &content::EntitySnapshot,
    replacement: &[u8],
    material: Material,
) -> Option<bool> {
    let player = context.player?;
    let mut slots = Vec::with_capacity(37);
    for slot in (0..36).chain([40]) {
        let bytes = match (player.player_inventory_item(slot), player.player_inventory_stack(slot)) {
            (None, None) => Vec::new(),
            (Some(_), Some(bytes)) => bytes,
            _ => return Some(false),
        };
        slots.push((slot, bytes));
    }
    if slots.get(selected as usize)?.1 != hand || !slots.last()?.1.is_empty() {
        return Some(false);
    }
    let Some(stacks) = STACKS.get() else {
        return Some(false);
    };
    let (index, credit) = match return_slot(material, &slots, |bytes, count| {
        let info = stacks.info(bytes)?;
        (info.count == count && info.count <= info.max_count).then_some(info.max_count)
    }) {
        Ok(plan) => plan?,
        Err(()) => return Some(false),
    };
    let Some(info) = stacks.info(&credit) else {
        return Some(false);
    };
    let Ok(item) = fastnbt::from_bytes::<Value>(&credit) else {
        return Some(false);
    };
    if info.count == 0
        || info.count > info.max_count
        || u32::try_from(crate::belt_inventory::count(&item)).ok() != Some(info.count)
        || !stacks
            .damage(&credit, 0)
            .is_some_and(|native| same_saved_stack(&item, &native))
    {
        return Some(false);
    }
    let edits: Vec<_> = slots
        .iter()
        .enumerate()
        .map(|(i, (slot, before))| SlotEdit {
            slot: *slot,
            expected: before,
            replacement: if i == index { &credit } else { before },
        })
        .collect();
    Some(player_transactions::require().is_ok_and(|transactions| {
        transactions.compare(
            context.world,
            player,
            &edits,
            Some(BlockEntityEdit {
                position: context.position,
                expected: cell,
                replacement,
            }),
        )
    }))
}

/// A stopped plain shaft's first ordinary bracket and subsequent Wrench
/// return change real player custody and the same loaded entity in one
/// existing journal. Other profiles, replacements, hands and overflow
/// keep the old item-use route.
pub(crate) fn ordinary_use_block(
    context: &UseBlock<'_>,
    states: &StateIds,
) -> Option<BlockUseResult> {
    let known = states.by_id.get(&context.state)?;
    let Kind::Shaft(axis) = known.kind? else {
        return None;
    };
    let player = context.player?;
    if known.block != SHAFT
        || !context.with_item
        || !context.main_hand
        || context.creative
        || context.sneaking
        || !player.may_build()
        || context.stack.count() != 1
    {
        return None;
    }
    let selected = player.player_selected_slot().filter(|&slot| slot < 9)?;
    let hand = context.stack.read()?;
    if player.player_inventory_item(40).is_some()
        || player.player_inventory_stack(selected)? != hand
    {
        return None;
    }
    let item: Value = fastnbt::from_bytes(&hand).ok()?;
    let id = crate::processing_recipes::item_id(&item)?;
    let material = Material::from_id(id);
    if material.is_none() && id != WRENCH {
        return None;
    }
    let pos = context.position;
    let world = context.world;
    let (result, next) = with_world(world, |kinetics| {
        let live = kinetics.get(pos)?;
        if live.dirty || live.speed != 0.0 || live.kind != Kind::Shaft(axis) {
            return None;
        }
        let cell = world.entity_snapshot(pos)?;
        if cell.state != context.state {
            return None;
        }
        let mut nbt: HashMap<String, Value> = fastnbt::from_bytes(&cell.nbt).ok()?;
        if nbt.get("Speed") != Some(&Value::Float(0.0)) {
            return None;
        }
        let old = Attachment::saved(&nbt);
        if nbt.contains_key(BRACKET) != old.is_some()
            || kinetics.brackets.saved(pos) != old.map(Attachment::palette)
        {
            return None;
        }
        let (next, paid) = if let Some(material) = material {
            if old.is_some() || !same_saved_stack(&plain_stack(material, 1), &hand) {
                return None;
            }
            // Only the direct suitable face is selected here. The original
            // looking-direction fallback remains available on the old route.
            let next = Attachment::suitable(material, Profile::Shaft, axis, context.face)?;
            let replacement = bracket_image(&mut nbt, Some(next))?;
            (
                Some(next),
                context.compare_hand_block(&hand, &[], &cell, &replacement),
            )
        } else {
            let old = old?;
            if Attachment::suitable(old.material, Profile::Shaft, axis, old.facing) != Some(old)
                || nbt.get(BRACKET) != Some(&fastnbt::to_value(old.palette()).ok()?)
            {
                return None;
            }
            let replacement = bracket_image(&mut nbt, None)?;
            (
                None,
                paid_return(context, selected, &hand, &cell, &replacement, old.material)?,
            )
        };
        if !paid {
            // Fail would permit native item-use fallback. Consume this
            // selected action without a second write or payment.
            return Some((BlockUseResult::Consume, None));
        }
        kinetics.brackets.update(world, pos, next);
        Some((BlockUseResult::Success, next))
    })?;
    if result == BlockUseResult::Success {
        play_attachment_sound(world, pos, next);
        world.update_neighbors(pos);
    }
    Some(result)
}

pub(crate) fn use_on_block(context: &mut UseOnBlock<'_>, states: &StateIds) -> Option<UseResult> {
    let material = Material::from_id(context.item);
    let remove = context.item == WRENCH && !context.sneaking;
    if material.is_none() && !remove {
        return None;
    }
    let world = context.world;
    let pos = context.position;
    let Some((profile, axis)) = support(states, read(world, pos)) else {
        return material.map(|_| UseResult::Fail);
    };
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return material.map(|_| UseResult::Fail);
    };
    let Ok(mut nbt) = fastnbt::from_bytes::<HashMap<String, Value>>(&snapshot.nbt) else {
        return Some(UseResult::Fail);
    };
    let old = Attachment::saved(&nbt);
    let new = if let Some(material) = material {
        let Some(axis) = axis else {
            return Some(UseResult::Success);
        };
        let Some(new) = Attachment::suitable(material, profile, axis, context.face).or_else(|| {
            let player = context.player?.view()?;
            Attachment::suitable(
                material,
                profile,
                axis,
                nearest_looking_direction(player.yaw, player.pitch) ^ 1,
            )
        }) else {
            return Some(UseResult::Success);
        };
        Some(new)
    } else {
        old?;
        None
    };
    if old == new {
        return Some(UseResult::Success);
    }
    if !context.player.is_some_and(|player| player.may_build())
        || !write(world, pos, &snapshot, &mut nbt, new)
    {
        return Some(UseResult::Fail);
    }
    if !context.creative {
        if new.is_some() {
            context.stack.shrink(1);
        }
        if let Some(old) = old
            && !old.stack().is_some_and(|bytes| context.give(&bytes))
        {
            old.drop(world, pos);
        }
    }
    with_world(world, |kinetics| kinetics.brackets.update(world, pos, new));
    play_attachment_sound(world, pos, new);
    if new.is_none() && profile == Profile::Pipe {
        runtime::refresh_pipe(world, pos, snapshot.state);
    }
    world.update_neighbors(pos);
    Some(UseResult::Success)
}

fn write(
    world: World<'_>,
    pos: Pos,
    snapshot: &content::EntitySnapshot,
    nbt: &mut HashMap<String, Value>,
    bracket: Option<Attachment>,
) -> bool {
    bracket_image(nbt, bracket).is_some_and(|bytes| world.compare_entity(pos, snapshot, &bytes))
}

fn bracket_image(
    nbt: &mut HashMap<String, Value>,
    bracket: Option<Attachment>,
) -> Option<Vec<u8>> {
    if let Some(bracket) = bracket {
        nbt.insert(BRACKET.into(), fastnbt::to_value(bracket.palette()).ok()?);
    } else {
        nbt.remove(BRACKET);
    }
    fastnbt::to_bytes(nbt).ok()
}

fn play_attachment_sound(world: World<'_>, pos: Pos, bracket: Option<Attachment>) {
    if let Some(bracket) = bracket
        && let Some(effects) = EFFECTS.get()
    {
        let sound = match bracket.material {
            Material::Wooden => "minecraft:block.scaffolding.place",
            Material::Metal => "minecraft:block.netherite_block.place",
        };
        effects.play_sound(world, center(pos), sound, SOUND_BLOCKS, 0.75, 1.0);
    }
}

pub(crate) fn at(world: World<'_>, pos: Pos) -> Option<Attachment> {
    let bytes = world.entity(pos)?;
    Attachment::saved(&fastnbt::from_bytes(&bytes).ok()?)
}

#[derive(Default)]
pub(crate) struct Active(HashMap<Pos, (Attachment, ModelDisplay)>);

impl Active {
    pub(crate) fn contains(&self, pos: Pos) -> bool {
        self.0.contains_key(&pos)
    }

    pub(crate) fn saved(&self, pos: Pos) -> Option<PaletteEntry> {
        self.0.get(&pos).map(|(bracket, _)| bracket.palette())
    }

    fn update(&mut self, world: World<'_>, pos: Pos, new: Option<Attachment>) {
        if let Some(new) = new {
            let (old, display) = self
                .0
                .entry(pos)
                .or_insert_with(|| (new, ModelDisplay::default()));
            if *old != new || display.entity_id().is_none() {
                new.show(world, center(pos), display, |shown| shown);
                *old = new;
            }
        } else if let Some((_, mut display)) = self.0.remove(&pos) {
            display.clear(world);
        }
    }

    pub(crate) fn event(&mut self, world: World<'_>, states: &StateIds, event: &ContentEvent) {
        if event.reason == content::NEIGHBOR_CHANGED {
            return;
        }
        let pos = event.position;
        let Some((profile, _)) = support(states, event.state) else {
            self.update(world, pos, None);
            return;
        };
        let bracket = at(world, pos);
        // The relay onRemove override exempts a waterlogging-only state change.
        let requires_drop = event.reason == content::STATE_CHANGED
            && event.state != event.previous
            && if profile == Profile::Pipe {
                runtime::bracket_pipe_changed(event.previous, event.state)
            } else {
                states
                    .kind(event.previous)
                    .zip(states.kind(event.state))
                    .is_some_and(|(before, after)| before.same_block(after))
                    && states.wet(event.previous) == states.wet(event.state)
            };
        if requires_drop
            && let Some(bracket) = bracket
            && let Some(snapshot) = world.entity_snapshot(pos)
            && snapshot.state == event.state
            && let Ok(mut nbt) = fastnbt::from_bytes(&snapshot.nbt)
            && write(world, pos, &snapshot, &mut nbt, None)
        {
            self.update(world, pos, None);
            bracket.drop(world, pos);
            world.update_neighbors(pos);
        } else {
            self.update(world, pos, bracket);
        }
    }
}

pub(crate) fn replaced(world: World<'_>, states: &StateIds, event: &ContentEvent) {
    if event.reason == content::STATE_CHANGED
        && support(states, event.previous).is_some()
        && let Some(bracket) = at(world, event.position)
    {
        bracket.drop(world, event.position);
    }
}

pub(crate) fn render_moved(
    world: World<'_>,
    local: [i32; 3],
    bracket: Attachment,
    display: &mut ModelDisplay,
    transform: StructureTransform,
    translation: [f32; 3],
) {
    bracket.show(
        world,
        local.map(|coord| f64::from(coord) + 0.5),
        display,
        |mut shown| {
            shown.interpolation = 1;
            transform.item_display(shown, translation)
        },
    );
}

pub(crate) fn moved_nbt(
    name: &str,
    nbt: &HashMap<String, Value>,
    transform: StructureTransform,
) -> fastnbt::error::Result<Vec<u8>> {
    // StraightPipeBlockEntity has no transform hook, unlike FluidPipeBlockEntity.
    if name != crate::fluids::blocks::GLASS_PIPE
        && transform.quarter_turns() != 0
        && let Some(mut bracket) = Attachment::saved(nbt)
    {
        bracket.facing = transform.rotate_face(bracket.facing);
        if transform.axis == 1 && transform.quarter_turns() % 2 == 1 {
            bracket.along_first = !bracket.along_first;
        }
        let mut nbt = nbt.clone();
        nbt.insert(BRACKET.into(), fastnbt::to_value(bracket.palette())?);
        return fastnbt::to_bytes(&nbt);
    }
    fastnbt::to_bytes(nbt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_bracket_return_merges_before_first_free_and_keeps_components_exact() {
        let bytes = |value| fastnbt::to_bytes(&value).unwrap();
        let mut slots = vec![
            (0, Vec::new()),
            (1, bytes(fastnbt::nbt!({
                "id": "create:wooden_bracket", "count": 1i32,
                "components": {"minecraft:custom_data": {"different": 4i32}}
            }))),
            (4, bytes(plain_stack(Material::Wooden, 1))),
            (40, Vec::new()),
        ];
        let (index, credit) = return_slot(Material::Wooden, &slots, |_, _| Some(64)).unwrap().unwrap();
        assert_eq!(index, 2);
        assert!(same_saved_stack(&plain_stack(Material::Wooden, 2), &credit));
        let (index, credit) = return_slot(Material::Wooden, &slots, |_, _| Some(1)).unwrap().unwrap();
        assert_eq!(index, 0);
        assert!(same_saved_stack(&plain_stack(Material::Wooden, 1), &credit));
        slots[0].1 = bytes(plain_stack(Material::Metal, 64));
        assert_eq!(return_slot(Material::Wooden, &slots, |_, _| Some(1)), Ok(None));
        assert!(return_slot(Material::Wooden, &slots, |_, _| None).is_err());
    }

    #[test]
    fn ordinary_bracket_saved_image_changes_only_the_attachment() {
        let mut nbt = HashMap::from([
            ("Speed".into(), Value::Float(0.0)),
            ("Other".into(), Value::Int(73)),
        ]);
        let original = nbt.clone();
        let attachment = Attachment::suitable(Material::Metal, Profile::Shaft, 0, 1).unwrap();
        let attached = bracket_image(&mut nbt, Some(attachment)).unwrap();
        let fields = fastnbt::from_bytes::<HashMap<String, Value>>(&attached).unwrap();
        assert_eq!(Attachment::saved(&fields), Some(attachment));
        assert_eq!(
            fastnbt::from_bytes::<HashMap<String, Value>>(&bracket_image(&mut nbt, None).unwrap())
                .unwrap(),
            original
        );
    }
}
