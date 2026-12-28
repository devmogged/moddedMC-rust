//! Create 6.0.10 clipboard: attached block, persistent item and settings capture.
use std::collections::{HashMap, HashSet};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, Content, ContentEvent, Placement, ShapeBox, State, World},
    entities::Entity,
    interaction::{
        BlockAttackStart, BlockUseResult, ItemUse, ItemUsePhase, ItemUseResult, PlayerWillDestroy,
        UseBlock, UseOnBlock, UseResult,
    },
};
use serde::{Deserialize, Serialize};

use crate::{
    CONTENT, DIRECTIONS, STACKS, StateIds,
    belt_inventory::with_count,
    belt_tunnel::{read, shift},
    filtering::{Compound, compound, settings, settings_mut},
    processing_recipes::item_id,
};

pub(crate) const ID: &str = "create:clipboard";
const KEY: &str = "create:clipboard_content";
#[path = "clipboard_editor.rs"]
mod editor;

pub(crate) fn click(player: &moddedmc_api::Player<'_>, action: &str) {
    editor::click(player, action);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Clipboard {
    support: u8,
    facing: u8,
    wet: bool,
    written: bool,
}

impl Clipboard {
    fn all() -> impl Iterator<Item = Self> {
        (2..6).flat_map(|facing| {
            [0, 1, facing ^ 1].into_iter().flat_map(move |support| {
                (0..4).map(move |bits| Self {
                    support,
                    facing,
                    wet: bits & 1 != 0,
                    written: bits & 2 != 0,
                })
            })
        })
    }
    fn props(self) -> String {
        let face = match self.support {
            0 => "floor",
            1 => "ceiling",
            _ => "wall",
        };
        format!(
            "face={face},facing={},waterlogged={},written={}",
            DIRECTIONS[self.facing as usize], self.wet, self.written
        )
    }
    fn id(self, content: Content) -> Option<u32> {
        content.state(&format!("{ID}[{}]", self.props()))
    }
    fn rotations(self) -> (i16, i16) {
        let yaw = match self.facing {
            2 => 0,
            3 => 180,
            4 => 270,
            _ => 90,
        };
        match self.support {
            0 => (0, yaw),
            1 => (180, (yaw + 180) % 360),
            _ => (90, yaw),
        }
    }
    fn shape(self) -> [ShapeBox; 1] {
        let (min, max) = match self.support {
            0 | 1 => {
                let (low, high) = if self.support == 0 { (0, 1) } else { (15, 16) };
                if self.facing < 4 {
                    ([3, low, 1], [13, high, 15])
                } else {
                    ([1, low, 3], [15, high, 13])
                }
            }
            2 => ([3, 1, 0], [13, 15, 1]),
            3 => ([3, 1, 15], [13, 15, 16]),
            4 => ([0, 1, 3], [1, 15, 13]),
            _ => ([15, 1, 3], [16, 15, 13]),
        };
        [ShapeBox { min, max }]
    }
    fn supported(self, world: World<'_>, pos: Pos, states: &StateIds) -> bool {
        crate::release_support::CLIPBOARD.check(world, pos, self.support, |state| {
            states.replaceable.contains(&state)
        }) == Some(true)
    }
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let rows: Vec<_> = Clipboard::all()
        .map(|state| {
            (
                state,
                state.props(),
                format!("minecraft:iron_chain[axis=y,waterlogged={}]", state.wet),
                state.shape(),
            )
        })
        .collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(state, props, physical, shape)| {
            let (x, y) = state.rotations();
            State {
                properties: props,
                physical,
                model: "",
                rotating_model: if state.written {
                    "create:block/clipboard/block_written"
                } else {
                    "create:block/clipboard/block_empty"
                },
                x: 0,
                y: 0,
                orientation: crate::directed_detector::orientation(x, y),
                shape,
            }
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Clipboard",
            entity: ID,
            item_model: "create:item/clipboard",
            states: &states,
        },
        Some(crate::placed_state),
    )
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for state in Clipboard::all() {
        states.add(content, ID, &state.props(), None);
        if let Some(id) = state.id(content) {
            states.clipboards.insert(id, state);
        }
    }
}

pub(crate) fn place(args: Placement<'_>, states: &StateIds) -> Option<u32> {
    if args.face >= 6 {
        return None;
    }
    let horizontal = crate::nearest_looking_direction(args.yaw, 0.0);
    let state = Clipboard {
        support: args.face,
        facing: if args.face < 2 {
            horizontal ^ 1
        } else {
            args.face ^ 1
        },
        wet: args.world.fluid_id(args.position).as_deref() == Some("minecraft:water"),
        written: false,
    };
    state
        .supported(args.world, args.position, states)
        .then(|| state.id(*CONTENT.get()?))
        .flatten()
}

fn blank() -> Value {
    Value::Compound(HashMap::from([
        ("id".into(), Value::String(ID.into())),
        ("count".into(), Value::Int(1)),
    ]))
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Data {
    #[serde(rename = "Clipboard", skip_serializing_if = "Option::is_none")]
    item: Option<Value>,
}

impl Data {
    fn load(world: World<'_>, pos: Pos) -> Self {
        world
            .entity(pos)
            .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
            .unwrap_or_default()
    }
    fn stack(&self) -> Value {
        self.item
            .as_ref()
            .filter(|item| item_id(item) == Some(ID))
            .map_or_else(blank, |item| with_count(item, 1))
    }
    fn written(&self) -> bool {
        self.item
            .as_ref()
            .and_then(|item| settings(item, KEY))
            .is_some()
    }
}

#[derive(Default)]
pub(crate) struct Active {
    pending: HashMap<(i32, Pos), Value>,
    support_checks: HashSet<Pos>,
}

pub(crate) fn use_on_block(context: &mut UseOnBlock<'_>, states: &StateIds) -> UseResult {
    if !context.sneaking {
        return if context.player.is_some_and(|player| {
            editor::held(context.world, player, context.stack.read().as_deref())
        }) {
            UseResult::Success
        } else {
            UseResult::Pass
        };
    }
    let Some(player) = context.player.filter(|player| player.may_build()) else {
        return UseResult::Fail;
    };
    if context.face >= 6 {
        return UseResult::Fail;
    }
    let Some(item) = context
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
    else {
        return UseResult::Fail;
    };
    if item_id(&item) != Some(ID) {
        return UseResult::Fail;
    }
    let pos = if states
        .replaceable
        .contains(&read(context.world, context.position))
    {
        context.position
    } else {
        shift(context.position, context.face)
    };
    crate::with_world(context.world, |kinetics| {
        kinetics
            .clipboards
            .pending
            .insert((player.id(), pos), with_count(&item, 1));
    });
    UseResult::Pass
}

pub(crate) fn use_item(context: &mut ItemUse<'_>) -> ItemUseResult {
    if context.main_hand && matches!(context.phase, ItemUsePhase::Start) {
        if context.player.is_some_and(|player| {
            editor::held(context.world, player, context.stack.read().as_deref())
        }) {
            ItemUseResult::Handled
        } else {
            ItemUseResult::Pass
        }
    } else {
        ItemUseResult::Pass
    }
}

pub(crate) fn player_placed(world: World<'_>, player: Entity<'_>, pos: Pos) {
    let item = crate::with_world(world, |kinetics| {
        kinetics.clipboards.pending.remove(&(player.id(), pos))
    });
    if let Some(item) = item
        && let Some(state) =
            crate::states().and_then(|states| states.clipboards.get(&read(world, pos)).copied())
        && !install(world, pos, state, item.clone())
        && let Some(snapshot) = world.entity_snapshot(pos)
        && let Some(destination) = removed_state(state)
        && world.compare_replace_entity(pos, &snapshot, destination, None)
    {
        // Return the payload when initialization fails and removal succeeds.
        drop_stack(world, pos, &item);
    }
}

fn install(world: World<'_>, pos: Pos, state: Clipboard, item: Value) -> bool {
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return false;
    };
    let data = Data { item: Some(item) };
    let Some(destination) = CONTENT.get().and_then(|&c| {
        Clipboard {
            written: data.written(),
            ..state
        }
        .id(c)
    }) else {
        return false;
    };
    let Ok(mut saved) = fastnbt::from_bytes::<Compound>(&snapshot.nbt) else {
        return false;
    };
    if let Some(item) = data.item {
        saved.insert("Clipboard".into(), item);
    }
    let Ok(bytes) = fastnbt::to_bytes(&saved) else {
        return false;
    };
    if snapshot.state == destination {
        world.compare_entity(pos, &snapshot, &bytes)
    } else {
        world.compare_replace_entity(pos, &snapshot, destination, Some(&bytes))
    }
}

impl Active {
    pub(crate) fn event(&mut self, states: &StateIds, event: &ContentEvent) {
        if event.reason == content::UNLOADED || !states.clipboards.contains_key(&event.state) {
            self.support_checks.remove(&event.position);
        } else if event.reason == content::NEIGHBOR_CHANGED || event.reason == content::LOADED {
            self.support_checks.insert(event.position);
        }
    }
    pub(crate) fn tick(&mut self, world: World<'_>, states: &StateIds) {
        self.pending.clear();
        self.support_checks.retain(|&pos| {
            let block = read(world, pos);
            let Some(&state) = states.clipboards.get(&block) else {
                return false;
            };
            let support = read(world, shift(pos, state.support));
            if support == content::UNLOADED_STATE {
                // A loaded clipboard can outlive the chunk containing its
                // supporting face. Unavailable is not support loss.
                return true;
            }
            if !states.replaceable.contains(&support) {
                return false;
            }
            let Some(snapshot) = world
                .entity_snapshot(pos)
                .filter(|saved| saved.state == block)
            else {
                return true;
            };
            let (Ok(data), Some(replacement_state), Ok(output)) = (
                fastnbt::from_bytes::<Data>(&snapshot.nbt),
                removed_state(state),
                moddedmc_api::block_output::require(),
            ) else {
                return false;
            };
            if output.require_break_drops().is_err() {
                return false;
            }
            if data
                .item
                .as_ref()
                .is_some_and(|item| item_id(item) != Some(ID))
                || state.written && !data.written()
            {
                // Never turn a malformed written original into a blank payout.
                return false;
            }
            let Ok(bytes) = fastnbt::to_bytes(&data.stack()) else {
                return false;
            };
            // Settle from the same saved image used to make the payout. A
            // rejected compare leaves both the cell and its clipboard intact.
            !output.break_drops(
                world,
                moddedmc_api::block_output::CellEdit {
                    position: pos,
                    state: block,
                    incarnation: snapshot.incarnation,
                    expected: Some(&snapshot.nbt),
                    replacement_state,
                    replacement: None,
                },
                &[&bytes],
            )
        });
    }
}

fn drop_stack(world: World<'_>, pos: Pos, item: &Value) {
    if let (Some(stacks), Ok(bytes)) = (STACKS.get(), fastnbt::to_bytes(item)) {
        stacks.spawn(
            world,
            [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5),
            [0.0, 0.125, 0.0],
            &bytes,
        );
    }
}

pub(crate) fn player_will_destroy(context: &PlayerWillDestroy<'_>, states: &StateIds) {
    if !context.creative && states.clipboards.contains_key(&context.state) {
        drop_stack(
            context.world,
            context.position,
            &Data::load(context.world, context.position).stack(),
        );
    }
}

fn encode_copied(bytes: &[u8], copied: Compound) -> Option<Vec<u8>> {
    let mut item = fastnbt::from_bytes::<Value>(bytes).ok()?;
    let data = settings_mut(&mut item, KEY)?;
    data.insert("type".into(), Value::String("written".into()));
    data.entry("pages".into()).or_insert(Value::List(vec![]));
    data.entry("read_only".into()).or_insert(Value::Byte(0));
    data.entry("previously_opened_page".into())
        .or_insert(Value::Int(0));
    data.insert("copied_values".into(), Value::Compound(copied));
    fastnbt::to_bytes(&item).ok()
}

fn copy_values(context: &mut UseBlock<'_>, copied: Compound) -> BlockUseResult {
    if context
        .stack
        .read()
        .and_then(|bytes| encode_copied(&bytes, copied))
        .is_some_and(|bytes| context.stack.write(&bytes))
    {
        context.action_bar("Copied settings to clipboard");
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

/// The clipboard item owns pre-use on add-on blocks as well as Create blocks.
pub(crate) fn pre_use(context: &mut UseOnBlock<'_>) -> Option<UseResult> {
    if context.item != ID || context.sneaking {
        return None;
    }
    let player = context.player.filter(|p| p.may_build())?;
    if player
        .player_selected_slot()
        .and_then(|slot| player.player_inventory_item(slot))
        .as_deref()
        != Some(ID)
    {
        return None;
    }
    let copied =
        crate::value_settings::copy(context.world, context.position, context.face, context.hit)?;
    Some(
        if context
            .stack
            .read()
            .and_then(|bytes| encode_copied(&bytes, copied))
            .is_some_and(|bytes| context.stack.write(&bytes))
        {
            context.action_bar("Copied settings to clipboard");
            UseResult::Success
        } else {
            UseResult::Fail
        },
    )
}

/// Paste registered scroll settings before native mining starts. The live
/// provider owns its value conversion and guarded write, including add-ons.
pub(crate) fn attack_start(context: &BlockAttackStart<'_>) -> bool {
    if context.sneaking || !context.player.may_build() || context.face >= 6 {
        return false;
    }
    let Ok(item) = fastnbt::from_bytes::<Value>(context.stack_nbt) else {
        return false;
    };
    if item_id(&item) != Some(ID) {
        return false;
    }
    let Some(copied) = settings(&item, KEY)
        .and_then(|data| data.get("copied_values"))
        .and_then(compound)
    else {
        return false;
    };
    match crate::value_settings::paste(
        context.world,
        context.position,
        context.state,
        context.face,
        copied,
    ) {
        Some(applied) => {
            if applied && let Some(player) = context.player.as_player() {
                player.action_bar("Pasted settings from clipboard");
            }
            // The release cancels attacks on a clipboard-capable target even
            // if its key is missing or the provider declines the write.
            true
        }
        None => false,
    }
}

fn removed_state(state: Clipboard) -> Option<u32> {
    CONTENT.get()?.state(if state.wet {
        "minecraft:water"
    } else {
        "minecraft:air"
    })
}

fn plain_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::List(parts) => parts.iter().map(plain_text).collect(),
        Value::Compound(fields) => {
            let mut text = fields.get("text").map(plain_text).unwrap_or_default();
            if let Some(extra) = fields.get("extra") {
                text.push_str(&plain_text(extra));
            }
            text
        }
        _ => String::new(),
    }
}

fn pages(item: &Value) -> Vec<Vec<Value>> {
    let Some(Value::List(pages)) = settings(item, KEY).and_then(|data| data.get("pages")) else {
        return vec![];
    };
    pages
        .iter()
        .filter_map(|page| match page {
            Value::List(entries) => Some(entries.clone()),
            _ => None,
        })
        .collect()
}

fn merge_pages(to: &mut Vec<Vec<Value>>, from: Vec<Vec<Value>>) -> bool {
    // The release collects additions against the destination before appending
    // any of them. Repeated entries on the source page are preserved.
    let seen: HashSet<_> = to
        .iter()
        .flatten()
        .filter_map(|entry| compound(entry)?.get("text").map(plain_text))
        .collect();
    let mut changed = false;
    for entry in from.into_iter().flatten() {
        let Some(fields) = compound(&entry) else {
            continue;
        };
        let Some(text) = fields.get("text") else {
            continue;
        };
        if seen.contains(&plain_text(text)) {
            continue;
        }
        let copied = Value::Compound(HashMap::from([
            ("text".into(), text.clone()),
            (
                "checked".into(),
                fields.get("checked").cloned().unwrap_or(Value::Byte(0)),
            ),
            ("icon".into(), Value::Compound(HashMap::new())),
            ("item_amount".into(), Value::Int(0)),
        ]));
        if let Some(page) = to.iter_mut().find(|page| page.len() < 12) {
            page.push(copied);
        } else {
            to.push(vec![copied]);
        }
        changed = true;
    }
    changed
}

/// Package ports copy their address into the first non-full clipboard page.
pub(crate) fn append_address(item: &mut Value, address: &str) -> Option<bool> {
    if item_id(item) != Some(ID) {
        return None;
    }
    if address.trim().is_empty() {
        return Some(false);
    }
    let mut target = pages(item);
    let text = format!("#{address}");
    let spaced = format!("# {address}");
    if target.iter().flatten().any(|entry| {
        compound(entry)
            .and_then(|fields| fields.get("text"))
            .is_some_and(|value| {
                let existing = plain_text(value);
                existing == text || existing == spaced
            })
    }) {
        return Some(false);
    }
    let entry = Value::Compound(HashMap::from([
        ("text".into(), Value::String(text)),
        ("checked".into(), Value::Byte(0)),
        ("icon".into(), Value::Compound(HashMap::new())),
        ("item_amount".into(), Value::Int(0)),
    ]));
    if let Some(page) = target.iter_mut().find(|page| page.len() < 12) {
        page.push(entry);
    } else {
        target.push(vec![entry]);
    }
    let data = settings_mut(item, KEY)?;
    data.insert("type".into(), Value::String("written".into()));
    data.insert(
        "pages".into(),
        Value::List(target.into_iter().map(Value::List).collect()),
    );
    data.entry("read_only".into()).or_insert(Value::Byte(0));
    data.entry("previously_opened_page".into())
        .or_insert(Value::Int(0));
    Some(true)
}

// Nixie tubes use the original component of the first entry; boards instead
// flatten and split each entry into literal text.
pub(crate) fn first_text(item: &Value) -> Option<String> {
    let pages = pages(item);
    if pages.is_empty() {
        return None;
    }
    let page = match settings(item, KEY)?.get("previously_opened_page") {
        Some(Value::Int(page)) => (*page).max(0) as usize,
        _ => 0,
    }
    .min(pages.len() - 1);
    let text = compound(pages[page].first()?)?.get("text")?;
    serde_json::to_string(text)
        .ok()
        .filter(|text| text.len() <= 8192)
}

/// Release FlapDisplayBlock uses the last viewed page, flattening each entry's
/// plain component text and splitting on newlines (Java String.split).
pub(crate) fn display_lines(item: &Value, limit: usize) -> Vec<String> {
    let pages = pages(item);
    if pages.is_empty() {
        return vec![];
    }
    let page = match settings(item, KEY).and_then(|data| data.get("previously_opened_page")) {
        Some(Value::Int(page)) => (*page).max(0) as usize,
        _ => 0,
    }
    .min(pages.len() - 1);
    let mut lines = Vec::new();
    for entry in &pages[page] {
        let Some(text) = compound(entry).and_then(|fields| fields.get("text")) else {
            continue;
        };
        let text = plain_text(text);
        let trimmed = text.trim_end_matches('\n');
        if !text.is_empty() && trimmed.is_empty() {
            continue;
        }
        for line in trimmed.split('\n') {
            if lines.len() == limit {
                return lines;
            }
            // A literal component, not the original styling or item icon.
            let encoded = serde_json::to_string(line).unwrap_or_default();
            if encoded.len() <= 8192 {
                lines.push(encoded);
            } else {
                // Keep the line index even when a payload exceeds our NBT budget.
                lines.push("\"\"".into());
            }
        }
    }
    lines
}

pub(crate) fn copy_from(context: &mut UseBlock<'_>, states: &StateIds) -> Option<BlockUseResult> {
    if !context.main_hand || !context.with_item || context.sneaking {
        return None;
    }
    let item = fastnbt::from_bytes::<Value>(&context.stack.read()?).ok()?;
    if item_id(&item) != Some(ID) {
        return None;
    }
    if states.clipboards.contains_key(&context.state) {
        let mut item = item;
        let mut target = pages(&item);
        let source = Data::load(context.world, context.position).stack();
        let changed = merge_pages(&mut target, pages(&source));
        if changed {
            let data = settings_mut(&mut item, KEY)?;
            data.insert("type".into(), Value::String("written".into()));
            data.insert(
                "pages".into(),
                Value::List(target.into_iter().map(Value::List).collect()),
            );
            data.entry("read_only".into()).or_insert(Value::Byte(0));
            data.entry("previously_opened_page".into())
                .or_insert(Value::Int(0));
            if !fastnbt::to_bytes(&item).is_ok_and(|bytes| context.stack.write(&bytes)) {
                return Some(BlockUseResult::Fail);
            }
        }
        context.action_bar("Copied entries from clipboard");
        return Some(BlockUseResult::Success);
    }
    if let Some(diode) = states.brass_diodes.get(&context.state) {
        let copied = HashMap::from([
            (
                "Block".into(),
                Value::Compound(HashMap::from([(
                    "Inverted".into(),
                    Value::Byte(i8::from(diode.inverted())),
                )])),
            ),
            (
                "Timings".into(),
                crate::brass_diodes::clipboard_timing(context.world, context.position, *diode),
            ),
        ]);
        return Some(copy_values(context, copied));
    }
    if states.links.contains_key(&context.state) {
        let frequencies = crate::with_world(context.world, |kinetics| {
            kinetics
                .redstone_links
                .get(&context.position)
                .map(crate::redstone_link::Link::clipboard_frequencies)
        })
        .or_else(|| {
            let tag: Compound =
                fastnbt::from_bytes(&context.world.entity(context.position)?).ok()?;
            Some(["FrequencyFirst", "FrequencyLast"].map(|key| {
                tag.get(key)
                    .cloned()
                    .unwrap_or_else(|| Value::Compound(HashMap::new()))
            }))
        })?;
        let [first, last] = frequencies;
        return Some(copy_values(
            context,
            HashMap::from([(
                "Frequencies".into(),
                Value::Compound(HashMap::from([
                    ("First".into(), first),
                    ("Last".into(), last),
                ])),
            )]),
        ));
    }
    None
}

pub(crate) fn use_block(context: &mut UseBlock<'_>, state: Clipboard) -> BlockUseResult {
    if !context.main_hand {
        return BlockUseResult::Pass;
    }
    if context.with_item {
        return BlockUseResult::TryEmptyHand;
    }
    if !context.sneaking {
        return if context
            .player
            .is_some_and(|player| editor::placed(context.world, player, context.position))
        {
            BlockUseResult::Success
        } else {
            BlockUseResult::Fail
        };
    }
    if !context.player.is_some_and(|p| p.may_build()) {
        return BlockUseResult::Fail;
    }
    let world = context.world;
    let pos = context.position;
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return BlockUseResult::Fail;
    };
    let item = Data::load(world, pos).stack();
    let Some(destination) = removed_state(state) else {
        return BlockUseResult::Fail;
    };
    let Ok(bytes) = fastnbt::to_bytes(&item) else {
        return BlockUseResult::Fail;
    };
    if !world.compare_replace_entity(pos, &snapshot, destination, None) {
        return BlockUseResult::Fail;
    }
    if !context.give(&bytes) {
        drop_stack(world, pos, &item);
    }
    BlockUseResult::Success
}
