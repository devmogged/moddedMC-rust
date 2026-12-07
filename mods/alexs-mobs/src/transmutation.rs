//! Transmutation offers and the durable inventory, XP and table transfer.
use std::{
    collections::{BTreeMap, HashMap},
    sync::{LazyLock, Mutex, OnceLock},
};

use fastnbt::Value;
use moddedmc_api::{
    Menu, MenuButton, Player, Pos, RegistrationError, Registry, container_loot,
    content::{self, World},
    effects,
    entities::Entity,
    interaction::{self, BlockUseResult, PlayerDestroyed, UseBlock},
    mobs,
    player_transactions::{self, ArchiveEdit, SlotEdit},
    saved_data::{self, Key},
    stacks,
};

use super::{MobNbt, config, pack2_items, pack6n_table, random};

const CRITERION: &str = "alexsmobs:transmute_1000_items";
const ACTION: &str = "alexsmobs:transmute/";
const TABLES: [&str; 3] = [
    "alexsmobs:gameplay/transmutation_table_common",
    "alexsmobs:gameplay/transmutation_table_uncommon",
    "alexsmobs:gameplay/transmutation_table_rare",
];

type PlayerId = [u8; 16];
type Ledger = BTreeMap<String, Table>;
static KEY: OnceLock<Key> = OnceLock::new();
static QUOTES: LazyLock<Mutex<HashMap<PlayerId, Quote>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct ChoiceWeight {
    stack: Vec<u8>,
    weight: f64,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Table {
    marker: i64,
    total: u64,
    offers: [Vec<u8>; 3],
    profiles: BTreeMap<String, Vec<ChoiceWeight>>,
}

#[derive(Clone)]
struct Quote {
    nonce: u64,
    world: &'static str,
    position: Pos,
    marker: i64,
    player_slot: u8,
    input: Vec<u8>,
    offers: [Vec<u8>; 3],
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    player_transactions::require_archive_transfers().map_err(missing)?;
    player_transactions::require_archive_level_transfers().map_err(missing)?;
    container_loot::require().map_err(missing)?;
    let key = saved_data::require()
        .map_err(missing)?
        .register(reg, "transmutation_tables")?;
    KEY.set(key).map_err(|_| RegistrationError::DuplicateId)?;
    effects::require()
        .map_err(missing)?
        .require_block_explosion()
        .map_err(missing)?;
    interaction::require()
        .map_err(missing)?
        .on_player_destroyed(reg, destroyed)?;
    mobs::require()
        .map_err(missing)?
        .register_criterion_trigger(reg, CRITERION)
}

fn destroyed(event: &PlayerDestroyed<'_>) {
    if !config::transmuting_table_explodes()
        || event.player.is_none()
        || !content::require().is_ok_and(|content| {
            content
                .describe_state(event.state)
                .is_some_and(|state| state.split('[').next() == Some(pack6n_table::ID))
        })
    {
        return;
    }
    if let Ok(effects) = effects::require() {
        let point = [event.position.x, event.position.y, event.position.z]
            .map(|axis| f64::from(axis) + 0.5);
        effects.block_explosion(event.world, point, 3., false, "minecraft:explosion");
    }
}

fn table_record(world: World<'_>, pos: Pos, create: bool) -> Option<i64> {
    let snapshot = world.entity_snapshot(pos)?;
    let block = content::require().ok()?.describe_state(snapshot.state)?;
    if block.split('[').next() != Some(pack6n_table::ID) {
        return None;
    }
    let mut nbt = fastnbt::from_bytes::<MobNbt>(&snapshot.nbt).ok()?;
    if let Some(Value::Long(marker)) = nbt.get("TransmutationId") {
        return Some(*marker);
    }
    if !create {
        return None;
    }
    let marker = random(u64::MAX) as i64;
    nbt.insert("TransmutationId".into(), Value::Long(marker));
    world
        .compare_entity(pos, &snapshot, &fastnbt::to_bytes(&nbt).ok()?)
        .then_some(marker)
}

fn record_key(dimension: &str, pos: Pos) -> String {
    format!("{dimension}/{}/{}/{}", pos.x, pos.y, pos.z)
}

fn profile_key(uuid: PlayerId) -> String {
    uuid.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn nearby(player: Entity<'_>, pos: Pos) -> bool {
    let center = [pos.x, pos.y, pos.z].map(|axis| f64::from(axis) + 0.5);
    player
        .view()
        .is_some_and(|view| pack2_items::distance(view.position, center) <= 8.)
}

fn unit_random() -> f64 {
    (random(1 << 24) + 1) as f64 / (1 << 24) as f64
}

fn read_ledger(world: World<'_>) -> Option<(Option<Vec<u8>>, Ledger)> {
    let transfers = player_transactions::require_archive_transfers().ok()?;
    let current = transfers.read(world, *KEY.get()?)?;
    let entries = match current.as_deref() {
        Some(bytes) => serde_json::from_slice(bytes).ok()?,
        None => Ledger::new(),
    };
    Some((current, entries))
}

fn roll(
    world: World<'_>,
    pos: Pos,
    player: &Player<'_>,
    history: &[ChoiceWeight],
) -> Option<[Vec<u8>; 3]> {
    let loot = container_loot::require().ok()?;
    let mut choices = Vec::with_capacity(3);
    for table in TABLES {
        let stack = loot
            .generate(world, player, table, random(u64::MAX) as i64, pos, 1)?
            .into_iter()
            .next()
            .flatten()?;
        choices.push(stack);
    }
    let mut choices: [Vec<u8>; 3] = choices.try_into().ok()?;
    let (only_tables, _, _) = config::transmuting_weights();
    let weight: f64 = history.iter().map(|choice| choice.weight).sum();
    if !only_tables
        && unit_random() < (weight * 0.01875).min(0.2)
        && let Some((_, chosen)) = history
            .iter()
            .filter(|choice| choice.weight > 0.)
            .map(|choice| (-unit_random().ln() / choice.weight, choice))
            .min_by(|(a, _), (b, _)| a.total_cmp(b))
    {
        choices[random(2) as usize] = chosen.stack.clone();
    }
    Some(choices)
}

fn stack_named(stack: &[u8]) -> Option<(String, moddedmc_api::abi::StackInfo)> {
    let info = stacks::require().ok()?.info(stack)?;
    Some((pack2_items::item(stack)?, info))
}

fn result_for(input: &[u8], output: &[u8]) -> Option<Vec<u8>> {
    let (item, from) = stack_named(input)?;
    let (_, to) = stack_named(output)?;
    if from.max_count <= 1 || from.count == 0 || to.max_count == 0 || !config::can_transmute(&item)
    {
        return None;
    }
    let count = u64::from(from.count) * u64::from(to.max_count) / u64::from(from.max_count);
    let count = count.max(1).min(u64::from(to.max_count)) as i32;
    let mut result = fastnbt::from_bytes::<MobNbt>(output).ok()?;
    result.insert("count".into(), Value::Int(count));
    fastnbt::to_bytes(&result).ok()
}

fn weight_change(history: &mut Vec<ChoiceWeight>, stack: &[u8], amount: f64) {
    let Some(stack) = fastnbt::from_bytes::<MobNbt>(stack).ok() else {
        return;
    };
    let mut key = stack;
    key.insert("count".into(), Value::Int(1));
    let previous = history.iter_mut().find(|candidate| {
        fastnbt::from_bytes::<MobNbt>(&candidate.stack)
            .ok()
            .as_ref()
            == Some(&key)
    });
    if let Some(previous) = previous {
        previous.weight = (previous.weight + amount).max(0.);
    } else if amount > 0.
        && let Ok(stack) = fastnbt::to_bytes(&key)
    {
        history.push(ChoiceWeight {
            stack,
            weight: amount,
        });
    }
    history.retain(|choice| choice.weight > 0.);
}

fn open(world: World<'_>, at: Pos, entity: Entity<'_>) -> Option<()> {
    let player = entity.as_player()?;
    let uuid = mobs::require().ok()?.uuid(entity)?;
    let slot = u8::try_from(entity.player_selected_slot()?).ok()?;
    let input = entity.player_inventory_stack(u32::from(slot))?;
    let (item, from) = stack_named(&input)?;
    if from.max_count <= 1 || !config::can_transmute(&item) {
        return None;
    }
    let dimension = world.dimension_id()?;
    let marker = table_record(world, at, true)?;
    let (_, ledger) = read_ledger(world)?;
    let saved = ledger
        .get(&record_key(dimension, at))
        .filter(|table| table.marker == marker);
    let offers = match saved {
        Some(saved) if saved.offers.iter().all(|offer| !offer.is_empty()) => saved.offers.clone(),
        _ => {
            let existing = QUOTES
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&uuid)
                .filter(|quote| {
                    quote.world == dimension && quote.position == at && quote.marker == marker
                })
                .map(|quote| quote.offers.clone());
            if let Some(offers) = existing {
                offers
            } else {
                roll(world, at, &player, &[])?
            }
        }
    };
    let nonce = random(u64::MAX);
    let buttons = offers
        .iter()
        .enumerate()
        .map(|(index, offer)| {
            let output = result_for(&input, offer)?;
            let (name, count) = stack_named(&output)?;
            Some(MenuButton {
                label: format!("{} ? {}", count.count, name),
                tooltip: String::new(),
                action: format!("{ACTION}{nonce}/{index}"),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    QUOTES.lock().unwrap_or_else(|e| e.into_inner()).insert(
        uuid,
        Quote {
            nonce,
            world: dimension,
            position: at,
            marker,
            player_slot: slot,
            input,
            offers,
        },
    );
    player.show_menu(&Menu {
        title: "Transmutation Table".into(),
        body: format!(
            "{} ? {} ? {} levels",
            from.count,
            item,
            config::transmuting_experience_cost()
        ),
        buttons,
    });
    Some(())
}

pub(super) fn use_block(click: &UseBlock<'_>) -> BlockUseResult {
    let Some(player) = click.player else {
        return BlockUseResult::Pass;
    };
    if !click.main_hand {
        return BlockUseResult::Pass;
    }
    if open(click.world, click.position, player).is_none()
        && let Some(player) = player.as_player()
    {
        player.action_bar("Hold a stackable item to transmute it.");
    }
    BlockUseResult::Success
}

fn settle(
    world: World<'_>,
    player: &Player<'_>,
    entity: Entity<'_>,
    uuid: PlayerId,
    nonce: u64,
    index: usize,
) -> Option<()> {
    let quote = QUOTES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&uuid)
        .cloned()?;
    if quote.nonce != nonce
        || quote.world != world.dimension_id()?
        || !nearby(entity, quote.position)
        || quote.marker != table_record(world, quote.position, false)?
    {
        return None;
    }
    let (before, from) = stack_named(&quote.input)?;
    if !config::can_transmute(&before) {
        return None;
    }
    let output = result_for(&quote.input, quote.offers.get(index)?)?;
    let (_, to) = stack_named(&output)?;
    let (expected, mut ledger) = read_ledger(world)?;
    let table = ledger
        .entry(record_key(quote.world, quote.position))
        .or_default();
    if table.marker != quote.marker {
        *table = Table {
            marker: quote.marker,
            ..Table::default()
        };
    }
    if !table.offers.iter().all(Vec::is_empty) && table.offers != quote.offers {
        return None;
    }
    let profile = table.profiles.entry(profile_key(uuid)).or_default();
    let (_, add, remove) = config::transmuting_weights();
    weight_change(profile, &quote.input, f64::from(from.count).ln() * add);
    weight_change(profile, &output, -f64::from(to.count).ln() * remove);
    table.offers = roll(world, quote.position, player, profile)?;
    table.total = table.total.saturating_add(u64::from(from.count));
    let awarded = table.total >= 1000;
    let replacement = serde_json::to_vec(&ledger).ok()?;
    let edit = ArchiveEdit {
        key: *KEY.get()?,
        expected: expected.as_deref(),
        replacement: &replacement,
        slots: &[SlotEdit {
            slot: u32::from(quote.player_slot),
            expected: &quote.input,
            replacement: &output,
        }],
        selected: Some(quote.player_slot),
        selected_after: None,
        cursor: None,
        item: None,
    };
    if !player_transactions::require_archive_level_transfers()
        .ok()?
        .compare(
            world,
            entity,
            edit,
            None,
            i32::try_from(config::transmuting_experience_cost()).ok()?,
        )
    {
        return None;
    }
    QUOTES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&uuid);
    if awarded && let Ok(mobs) = mobs::require() {
        mobs.fire_criterion_trigger(entity, CRITERION, "{}");
    }
    if let Ok(effects) = effects::require() {
        effects.play_sound(
            world,
            [quote.position.x, quote.position.y, quote.position.z]
                .map(|axis| f64::from(axis) + 0.5),
            "alexsmobs:transmute_item",
            effects::SOUND_BLOCKS,
            1.,
            0.9 + random(20) as f32 * 0.01,
        );
    }
    open(world, quote.position, entity);
    Some(())
}

pub(super) fn menu_click(player: Player<'_>, action: &str) {
    let Some((nonce, choice)) = action
        .strip_prefix(ACTION)
        .and_then(|tail| tail.split_once('/'))
    else {
        return;
    };
    let (Ok(nonce), Ok(choice)) = (nonce.parse(), choice.parse()) else {
        return;
    };
    let success = player
        .with_entity_context(|world, entity| {
            let uuid = mobs::require().ok()?.uuid(entity)?;
            settle(world, &player, entity, uuid, nonce, choice)
        })
        .flatten()
        .is_some();
    if !success {
        player.action_bar(
            "Transmutation could not complete. Check the selected stack and experience.",
        );
    }
}
