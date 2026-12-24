//! The released physical schematic input and output are owned by this table.
use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    Menu, MenuButton, Player, Pos,
    block_output::{self, BreakDecision, CellEdit, NonPlayerBreak, PlayerBreak},
    content::{EntitySnapshot, World},
    interaction::{BlockUseResult, UseBlock},
    inventory_menu::{Access, Action, Control, ManagedChange, ManagedSlots, Validity},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::Read,
    sync::{
        LazyLock, Mutex, OnceLock, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

pub(crate) const ID: &str = "create:schematic_table";
const EMPTY: &str = "create:empty_schematic";
const SLOTS: usize = 9;
const CHOOSE: usize = 2;
const PAYLOAD: &str = "SchematicTable";
const PICKER: &str = "create:schematic_table_files";
const TRANSFER: &str = "create:schematic_table/";
// Absolute ceilings of the existing authenticated PackScreen channel.
const MAX_FILE_BYTES: usize = 256 * 1024;
const MAX_PART_BYTES: usize = 32_000;
// The resulting carried blueprint must also fit the table's live cell.
const CELL_TEMPLATE_BYTES: usize = 56 * 1024;
const UPLOAD_TICKS: u64 = 600;

#[derive(Clone, Copy)]
struct UploadSettings {
    max_bytes: usize,
    part_bytes: usize,
    max_files: usize,
}

impl UploadSettings {
    fn from_source(source: &str) -> Self {
        let parsed = toml::from_str::<toml::Value>(source).ok();
        let schematics = parsed.as_ref().and_then(|value| value.get("schematics"));
        let knob = |key: &str, fallback| {
            schematics
                .and_then(|value| value.get(key))
                .and_then(toml::Value::as_integer)
                .unwrap_or(fallback)
        };
        // Create uses decimal kilobytes. Keep the authenticated host and
        // carried-cell ceilings independent of the release's config range.
        let file = knob("maxTotalSchematicSize", 256)
            .max(16)
            .saturating_mul(1000);
        let part = knob("maxSchematicPacketSize", 1024).clamp(256, MAX_PART_BYTES as i64);
        Self {
            max_bytes: file.min(MAX_FILE_BYTES as i64) as usize,
            part_bytes: part as usize,
            max_files: usize::try_from(knob("maxSchematics", 10).max(1)).unwrap_or(usize::MAX),
        }
    }
}

static UPLOAD_SETTINGS: LazyLock<UploadSettings> =
    LazyLock::new(|| UploadSettings::from_source(crate::server_settings::source()));

pub(super) fn max_upload_bytes() -> usize {
    UPLOAD_SETTINGS.max_bytes
}

pub(super) fn max_named_files() -> usize {
    UPLOAD_SETTINGS.max_files
}

const ALLOW: Access = Access {
    take: true,
    insert: true,
};
const OUTPUT: Access = Access {
    take: true,
    insert: false,
};
const LOCK: Access = Access {
    take: false,
    insert: false,
};
const ACCESS: [Access; SLOTS] = [ALLOW, OUTPUT, LOCK, LOCK, LOCK, LOCK, LOCK, LOCK, LOCK];
static TICKETS: LazyLock<Mutex<HashMap<[u8; 16], Ticket>>> = LazyLock::new(Mutex::default);
static NEXT_TICKET: AtomicU64 = AtomicU64::new(1);

struct Ticket {
    owner: [u8; 16],
    nonce: u64,
    pos: Pos,
    incarnation: u64,
    world: usize,
    payer: Value,
    deadline: u64,
}

#[derive(Default, Deserialize, Serialize)]
struct Slots {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    blank: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    blueprint: Option<Value>,
}

fn blank(item: &Value) -> bool {
    crate::processing_recipes::item_id(item) == Some(EMPTY)
        && crate::belt_inventory::count(item) >= 1
}

fn decode(data: &[u8]) -> Option<Value> {
    fastnbt::from_bytes(data).ok()
}

fn bytes(value: Option<&Value>) -> Option<Option<Vec<u8>>> {
    value.map_or(Some(None), |value| fastnbt::to_bytes(value).ok().map(Some))
}

fn chooser() -> Value {
    fastnbt::nbt!({
        "id": "minecraft:paper",
        "count": 1_i32,
        "components": {
            "minecraft:custom_name": "Choose a schematic file"
        }
    })
}

impl Slots {
    fn load(&self) -> Option<Vec<Option<Vec<u8>>>> {
        let mut slots = vec![None; SLOTS];
        slots[0] = bytes(self.blank.as_ref())?;
        slots[1] = bytes(self.blueprint.as_ref())?;
        slots[CHOOSE] = bytes(Some(&chooser()))?;
        Some(slots)
    }

    fn matches<'a>(&self, mut old: impl ExactSizeIterator<Item = Option<&'a [u8]>>) -> bool {
        old.len() == SLOTS
            && old.next().flatten().and_then(decode) == self.blank
            && old.next().flatten().and_then(decode) == self.blueprint
    }

    fn replace(&self, snapshot: &EntitySnapshot) -> Option<Vec<u8>> {
        let mut root = fastnbt::from_bytes::<HashMap<String, Value>>(&snapshot.nbt).ok()?;
        let record = fastnbt::to_bytes(self).ok().and_then(|raw| decode(&raw))?;
        root.insert(PAYLOAD.to_owned(), record);
        fastnbt::to_bytes(&root).ok()
    }
}

fn is_table(state: u32) -> bool {
    static STATES: OnceLock<[Option<u32>; 4]> = OnceLock::new();
    let Some(content) = crate::CONTENT.get() else {
        return false;
    };
    STATES
        .get_or_init(|| {
            ["north", "south", "east", "west"]
                .map(|side| content.state(&format!("{ID}[facing={side}]")))
        })
        .contains(&Some(state))
}

fn snapshot(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, Slots)> {
    let image = world.entity_snapshot(pos)?;
    if !is_table(image.state) || image.incarnation == 0 {
        return None;
    }
    let mut root = fastnbt::from_bytes::<HashMap<String, Value>>(&image.nbt).ok()?;
    let slots = if let Some(value) = root.remove(PAYLOAD) {
        fastnbt::from_bytes(&fastnbt::to_bytes(&value).ok()?).ok()?
    } else {
        Slots::default()
    };
    Some((image, slots))
}

fn context(pos: Pos) -> [u8; 13] {
    let mut bytes = [b'S'; 13];
    for (chunk, coordinate) in bytes[1..]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip([pos.x, pos.y, pos.z])
    {
        chunk.copy_from_slice(&coordinate.to_le_bytes());
    }
    bytes
}

pub(crate) fn menu_context(bytes: &[u8]) -> bool {
    bytes.len() == 13 && bytes[0] == b'S'
}

fn position(bytes: &[u8]) -> Option<Pos> {
    menu_context(bytes).then_some(())?;
    Some(Pos {
        x: i32::from_le_bytes(bytes[1..5].try_into().ok()?),
        y: i32::from_le_bytes(bytes[5..9].try_into().ok()?),
        z: i32::from_le_bytes(bytes[9..13].try_into().ok()?),
    })
}

fn tile_tag(pos: Pos) -> u64 {
    let [x, y, z] = [pos.x, pos.y, pos.z].map(|value| u64::from(value.cast_unsigned()));
    (x & 0x3ff_ffff) << 38 | (z & 0x3ff_ffff) << 12 | y & 0xfff
}

fn tagged_position(tag: u64) -> Pos {
    let signed =
        |bits: u64, width: u32| ((bits << (64 - width)).cast_signed() >> (64 - width)) as i32;
    Pos {
        x: signed(tag >> 38, 26),
        y: signed(tag & 0xfff, 12),
        z: signed((tag >> 12) & 0x3ff_ffff, 26),
    }
}

fn reachable(world: World<'_>, player: &Player<'_>, pos: Pos) -> bool {
    let target = player.position();
    world.dimension_id() == Some(player.dimension())
        && (target.x - f64::from(pos.x) - 0.5).powi(2)
            + (target.y - f64::from(pos.y) - 0.5).powi(2)
            + (target.z - f64::from(pos.z) - 0.5).powi(2)
            <= 64.
}

pub(crate) fn menu_valid(view: Validity<'_>) -> bool {
    position(view.context).is_some_and(|pos| {
        reachable(view.world, &view.player, pos)
            && snapshot(view.world, pos)
                .is_some_and(|(image, _)| image.incarnation == view.inventory)
    })
}

pub(crate) fn menu_accepts(bytes: &[u8], slot: u8) -> bool {
    slot == 0 && decode(bytes).is_some_and(|item| blank(&item))
}

pub(crate) fn menu_changed(mut event: ManagedChange<'_>) {
    let world = event.change.world;
    let Some(pos) = position(event.context) else {
        return;
    };
    let Some((before, slots)) = snapshot(world, pos) else {
        return;
    };
    if before.incarnation != event.change.inventory
        || event.change.overflow().len() != 0
        || !event
            .change
            .before_slots()
            .is_some_and(|old| slots.matches(old))
    {
        return;
    }
    let mut next = event.change.slots();
    if next.len() != SLOTS {
        return;
    }
    let Some(blank_slot) = next.next() else {
        return;
    };
    let Some(output_slot) = next.next() else {
        return;
    };
    let parse = |slot: Option<&[u8]>| slot.map_or(Some(None), |value| decode(value).map(Some));
    let (Some(blank_value), Some(blueprint)) = (parse(blank_slot), parse(output_slot)) else {
        return;
    };
    drop(next);
    if blank_value.as_ref().is_some_and(|value| !blank(value))
        || blueprint.is_some() && blueprint != slots.blueprint
    {
        return;
    }
    let new = Slots {
        blank: blank_value,
        blueprint,
    };
    if let Some(replacement) = new.replace(&before) {
        let _ = event.commit_block_entity(pos, &before, &replacement);
    }
}

fn open(world: World<'_>, player: &Player<'_>, pos: Pos) -> bool {
    let action = || {
        let (menus, kind) = crate::logistics_port::managed_menu()?;
        let (image, _) = snapshot(world, pos)?;
        let opened = menus.open(
            player,
            kind,
            image.incarnation,
            "Schematic Table",
            ManagedSlots {
                world,
                access: &ACCESS,
                controls: &[Control {
                    slot: CHOOSE as u8,
                    tag: tile_tag(pos),
                }],
                context: &context(pos),
            },
            || {
                let (latest, state) = snapshot(world, pos)?;
                (latest.incarnation == image.incarnation).then_some(())?;
                state.load()
            },
        );
        opened.then_some(())
    };
    action().is_some()
}

pub(crate) fn use_block(click: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    if !is_table(click.state) || !click.main_hand || click.sneaking {
        return None;
    }
    Some(
        if click
            .player
            .filter(|actor| actor.may_build())
            .and_then(|actor| actor.as_player())
            .is_some_and(|player| open(click.world, &player, click.position))
        {
            BlockUseResult::Success
        } else {
            BlockUseResult::Fail
        },
    )
}

pub(crate) fn action(event: Action<'_>) {
    let pos = tagged_position(event.tag);
    let Some((before, slots)) = snapshot(event.world, pos) else {
        return;
    };
    if before.incarnation != event.inventory || !reachable(event.world, &event.player, pos) {
        return;
    }
    let Some(payer) = slots
        .blank
        .filter(blank)
        .filter(|_| slots.blueprint.is_none())
    else {
        event
            .player
            .action_bar("Insert an empty Schematic and leave the output empty.");
        return;
    };
    let _ = event.player.with_entity_context(|world, actor| {
        if world.id() != event.world.id() || !actor.may_build() {
            return;
        }
        let Some(owner) = moddedmc_api::mobs::require()
            .ok()
            .and_then(|mobs| mobs.uuid(actor))
        else {
            return;
        };
        let now = moddedmc_api::tick_count();
        let nonce = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
        let mut tickets = TICKETS.lock().unwrap_or_else(PoisonError::into_inner);
        tickets.retain(|_, entry| entry.deadline > now);
        tickets.insert(
            owner,
            Ticket {
                owner,
                nonce,
                pos,
                incarnation: before.incarnation,
                world: world.id(),
                payer,
                deadline: now.saturating_add(UPLOAD_TICKS),
            },
        );
        drop(tickets);
        event.player.show_menu(&Menu {
            title: "Choose a Schematic".into(),
            body: "Select a local schematic to upload.".into(),
            buttons: vec![MenuButton {
                label: String::new(),
                action: "moddedmc:pack_screen".into(),
                tooltip: serde_json::json!({
                    "id": PICKER,
                    "state": {"keyboard_rows": true, "rows": []},
                    "actions": {},
                    "upload": {
                        "action": format!("{TRANSFER}{nonce}/load"),
                        "max_bytes": UPLOAD_SETTINGS.max_bytes,
                        "part_bytes": UPLOAD_SETTINGS.part_bytes
                    }
                })
                .to_string(),
            }],
        });
    });
}

fn compressed(hex: &str) -> Option<Vec<u8>> {
    fn digit(value: u8) -> Option<u8> {
        match value {
            b'0'..=b'9' => Some(value - b'0'),
            b'a'..=b'f' => Some(value - b'a' + 10),
            _ => None,
        }
    }
    if hex.len() > UPLOAD_SETTINGS.max_bytes * 2 || !hex.len().is_multiple_of(2) {
        return None;
    }
    hex.as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| Some(digit(pair[0])? << 4 | digit(pair[1])?))
        .collect()
}

fn install(
    world: World<'_>,
    ticket: &Ticket,
    filename: &str,
    hex: &str,
) -> Result<(), &'static str> {
    const CHANGED: &str = "The table or its input changed. No blank was spent.";
    const FORMAT: &str = "The selected file is not a readable compressed schematic.";
    let (image, mut slots) = snapshot(world, ticket.pos).ok_or(CHANGED)?;
    if image.incarnation != ticket.incarnation
        || slots.blank.as_ref() != Some(&ticket.payer)
        || slots.blueprint.is_some()
    {
        return Err(CHANGED);
    }
    if hex.len() > UPLOAD_SETTINGS.max_bytes * 2 {
        return Err("The selected schematic exceeds the configured upload size.");
    }
    let source = compressed(hex).ok_or(FORMAT)?;
    let mut data = Vec::new();
    flate2::read::GzDecoder::new(source.as_slice())
        .take(CELL_TEMPLATE_BYTES as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| FORMAT)?;
    let (label, extension) = filename.rsplit_once('.').ok_or(FORMAT)?;
    if label.trim().is_empty()
        || !extension.eq_ignore_ascii_case("nbt")
        || !super::archive::file_name(filename)
    {
        return Err(FORMAT);
    }
    if data.len() > CELL_TEMPLATE_BYTES {
        return Err("The structure is too large for this table.");
    }
    let template = super::template::Template::read(&data)
        .ok_or("The schematic contains unsupported structure data.")?;
    let payload = ByteArray::new(data.into_iter().map(u8::cast_signed).collect());
    slots.blueprint = Some(fastnbt::nbt!({
        "id": super::SCHEMATIC, "count": 1_i32,
        "components": {"minecraft:custom_data": {super::KEY: {
            "Name": label, "Bounds": template.size, "Deployed": 0_i8, "Template": payload,
            "SourceOwner": super::archive::owner_bytes(ticket.owner), "SourceFile": filename
        }}}
    }));
    let remaining = crate::belt_inventory::count(&ticket.payer)
        .checked_sub(1)
        .ok_or(CHANGED)?;
    slots.blank =
        (remaining > 0).then(|| crate::belt_inventory::with_count(&ticket.payer, remaining));
    let after = slots.replace(&image).ok_or(FORMAT)?;
    let view = slots.load().ok_or(FORMAT)?;
    let (menus, kind) = crate::logistics_port::managed_menu().ok_or(CHANGED)?;
    // One journal owns the paid cell and named game archive, then publishes
    // the exact managed projections to all current viewers. No independent
    // overwrite or eviction can precede a refused payment.
    super::archive::publish(
        world,
        ticket.owner,
        filename,
        &source,
        max_named_files(),
        super::archive::Admission::Table,
        |archive| {
            menus.replace_journaled(
                world,
                kind,
                image.incarnation,
                &ACCESS,
                &view,
                None,
                Some(archive),
                Some(CellEdit {
                    position: ticket.pos,
                    state: image.state,
                    incarnation: image.incarnation,
                    expected: Some(&image.nbt),
                    replacement_state: image.state,
                    replacement: Some(&after),
                }),
            )
        },
    )
    .ok_or(CHANGED)
}

pub(crate) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, body)) = action
        .strip_prefix(TRANSFER)
        .and_then(|body| body.split_once("/load/"))
    else {
        return;
    };
    let (Ok(nonce), Some((filename, data))) = (nonce.parse::<u64>(), body.split_once('/')) else {
        return;
    };
    let _ = player.with_entity_context(|world, actor| {
        let Some(owner) = moddedmc_api::mobs::require()
            .ok()
            .and_then(|mobs| mobs.uuid(actor))
        else {
            return;
        };
        let ticket = {
            let mut tickets = TICKETS.lock().unwrap_or_else(PoisonError::into_inner);
            if tickets
                .get(&owner)
                .is_none_or(|ticket| ticket.nonce != nonce)
            {
                return;
            }
            tickets.remove(&owner)
        };
        if let Some(ticket) = ticket.filter(|ticket| {
            ticket.world == world.id()
                && actor.may_build()
                && ticket.deadline > moddedmc_api::tick_count()
                && reachable(world, player, ticket.pos)
        }) {
            let message = match install(world, &ticket, filename, data) {
                Ok(()) => "Upload Finished!",
                Err(reason) => reason,
            };
            player.action_bar(message);
            let _ = open(world, player, ticket.pos);
        }
    });
}

fn break_with(
    world: World<'_>,
    pos: Pos,
    mut drops: Vec<Vec<u8>>,
    keep_contents: bool,
) -> Option<BreakDecision> {
    let (before, slots) = snapshot(world, pos)?;
    if keep_contents {
        drops.extend(bytes(slots.blank.as_ref())?);
        drops.extend(bytes(slots.blueprint.as_ref())?);
    }
    let air = crate::CONTENT.get()?.state("minecraft:air")?;
    let stacks: Vec<_> = drops.iter().map(Vec::as_slice).collect();
    let paid = block_output::require().ok()?.break_drops(
        world,
        CellEdit {
            position: pos,
            state: before.state,
            incarnation: before.incarnation,
            expected: Some(&before.nbt),
            replacement_state: air,
            replacement: None,
        },
        &stacks,
    );
    Some(if paid {
        BreakDecision::Committed
    } else {
        BreakDecision::Denied
    })
}

pub(crate) fn player_break(event: &PlayerBreak<'_>) -> Option<BreakDecision> {
    is_table(event.state).then(|| {
        let action = || {
            event.allowed.then_some(())?;
            let has_tool_drops = event.drop_block
                && moddedmc_api::mobs::require()
                    .ok()?
                    .game_mode(event.player)?
                    != 1;
            let drops = if has_tool_drops {
                let tool = event
                    .player
                    .player_inventory_stack(event.player.player_selected_slot()?);
                event.world.block_drops(event.position, tool.as_deref())?
            } else {
                Vec::new()
            };
            break_with(event.world, event.position, drops, true)
        };
        action().unwrap_or(BreakDecision::Denied)
    })
}

pub(crate) fn non_player_break(event: &NonPlayerBreak<'_>) -> Option<BreakDecision> {
    is_table(event.state).then(|| {
        let action = || {
            let drops = if event.drop_items {
                event.drops_at(event.position, event.state)?
            } else {
                Vec::new()
            };
            break_with(event.world, event.position, drops, event.drop_items)
        };
        action().unwrap_or(BreakDecision::Denied)
    })
}

#[cfg(test)]
mod upload_tests {
    use super::{MAX_FILE_BYTES, MAX_PART_BYTES, UploadSettings};

    #[test]
    fn table_upload_uses_decimal_kb_and_retains_authenticated_transport_bounds() {
        let defaults = UploadSettings::from_source("");
        assert_eq!(defaults.max_bytes, 256_000);
        assert_eq!(defaults.part_bytes, 1024);
        assert_eq!(defaults.max_files, 10);
        assert_eq!(
            UploadSettings::from_source("[schematics]\nmaxSchematics = 2").max_files,
            2
        );
        assert_eq!(
            UploadSettings::from_source("[schematics]\nmaxSchematics = 0").max_files,
            1
        );
        let valid = UploadSettings::from_source(
            "[schematics]\nmaxTotalSchematicSize = 16\nmaxSchematicPacketSize = 512",
        );
        assert_eq!(valid.max_bytes, 16_000);
        assert_eq!(valid.part_bytes, 512);
        let limited = UploadSettings::from_source(
            "[schematics]\nmaxTotalSchematicSize = 90000000000\nmaxSchematicPacketSize = 32767",
        );
        assert_eq!(limited.max_bytes, MAX_FILE_BYTES);
        assert_eq!(limited.part_bytes, MAX_PART_BYTES);
    }
}
