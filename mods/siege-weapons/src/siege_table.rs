//! Release 0.2.5 table recipes and saved crafting state.
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    Player, Pos,
    abi::SOUND_NEUTRAL,
    content::{self, ContentEvent, World},
    interaction::{BlockItemPlaced, BlockUseResult, UseBlock},
    inventory_menu::{Access, Action, Control, ManagedSlots, Validity},
    native_entity::{Spawn, SpawnSource},
    player_transactions::{BlockEntityEdit, SlotEdit},
};
use serde::{Deserialize, Serialize};

const JOB_KEY: &str = "siegeweapons:job";
const NAME_KEY: &str = "siegeweapons:table_name";
type Sites = HashMap<String, HashSet<Pos>>;
static ACTIVE: OnceLock<Mutex<Sites>> = OnceLock::new();

fn active() -> &'static Mutex<Sites> {
    ACTIVE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Product {
    Catapult,
    Ballista,
    Bolt,
    Cluster,
    FirePot,
    ExplosionPot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Entity(&'static str),
    Item(&'static str, u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recipe {
    pub ticks: u32,
    pub materials: &'static [(&'static str, u32)],
    /// Quantity advertised by the release's recipe screen.
    pub amount: u32,
    /// The release completes a job by spawning one entity or one default item
    /// stack, even for the bolt recipe which advertises three.
    pub output: Output,
}

impl Product {
    pub const ALL: [Self; 6] = [
        Self::Catapult,
        Self::Ballista,
        Self::Bolt,
        Self::Cluster,
        Self::FirePot,
        Self::ExplosionPot,
    ];

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    fn browse(self, forward: bool) -> Self {
        let index = Self::ALL
            .iter()
            .position(|&product| product == self)
            .unwrap_or(0);
        let offset = if forward { 1 } else { Self::ALL.len() - 1 };
        Self::ALL[(index + offset) % Self::ALL.len()]
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Catapult => "Catapult",
            Self::Ballista => "Ballista",
            Self::Bolt => "Ballista bolts",
            Self::Cluster => "Cobble cluster",
            Self::FirePot => "Fire pot",
            Self::ExplosionPot => "Explosive pot",
        }
    }

    pub const fn recipe(self) -> Recipe {
        let (ticks, amount, materials): (_, _, &[_]) = match self {
            Self::Catapult => (
                8500,
                1,
                &[
                    ("minecraft:oak_log", 16),
                    ("minecraft:oak_planks", 64),
                    ("minecraft:string", 32),
                    ("minecraft:leather", 16),
                    ("minecraft:lead", 4),
                    ("minecraft:iron_ingot", 16),
                    ("minecraft:iron_nugget", 8),
                ],
            ),
            Self::Ballista => (
                4000,
                1,
                &[
                    ("minecraft:oak_planks", 16),
                    ("minecraft:string", 16),
                    ("minecraft:lead", 4),
                    ("minecraft:iron_ingot", 16),
                    ("minecraft:iron_nugget", 8),
                ],
            ),
            Self::Bolt => (
                30,
                3,
                &[
                    ("minecraft:oak_planks", 3),
                    ("minecraft:feather", 1),
                    ("minecraft:iron_ingot", 1),
                ],
            ),
            Self::Cluster => (10, 1, &[("minecraft:cobblestone", 1)]),
            Self::FirePot => (
                30,
                1,
                &[
                    ("minecraft:decorated_pot", 1),
                    ("minecraft:gunpowder", 1),
                    ("minecraft:wheat", 3),
                    ("minecraft:fire_charge", 1),
                ],
            ),
            Self::ExplosionPot => (
                30,
                1,
                &[
                    ("minecraft:decorated_pot", 1),
                    ("minecraft:gunpowder", 5),
                    ("minecraft:sand", 4),
                ],
            ),
        };
        Recipe {
            ticks,
            materials,
            amount,
            output: match self {
                Self::Catapult => Output::Entity("siegeweapons:catapult"),
                Self::Ballista => Output::Entity("siegeweapons:ballista"),
                Self::Bolt => Output::Item(crate::BALLISTA_BOLT, 1),
                Self::Cluster => Output::Item(crate::COBBLE_CLUSTER, 1),
                Self::FirePot => Output::Item(crate::FIRE_POT, 1),
                Self::ExplosionPot => Output::Item(crate::EXPLOSION_POT, 1),
            },
        }
    }
}

/// A fully planned debit; the caller must commit every preimage together with
/// the table's new NBT. Missing ingredients never produce a partial plan.
#[derive(Debug, PartialEq, Eq)]
pub struct Debit {
    pub slot: u32,
    pub before: Vec<u8>,
    pub after: Vec<u8>,
}

pub fn plan_debit(product: Product, slots: &[Option<Vec<u8>>]) -> Option<Vec<Debit>> {
    let mut needed: BTreeMap<_, _> = product.recipe().materials.iter().copied().collect();
    let mut edits = Vec::new();
    for (slot, before) in slots.iter().take(36).enumerate() {
        let Some(before) = before else { continue };
        let mut tag: BTreeMap<String, Value> = fastnbt::from_bytes(before).ok()?;
        let Some(Value::String(id)) = tag.get("id") else {
            return None;
        };
        let Some(remaining) = needed.get_mut(id.as_str()) else {
            continue;
        };
        if *remaining == 0 {
            continue;
        }
        let Some(Value::Int(count)) = tag.get_mut("count") else {
            return None;
        };
        let available = u32::try_from(*count).ok().filter(|n| *n > 0)?;
        let consumed = available.min(*remaining);
        *remaining -= consumed;
        *count -= consumed as i32;
        let after = if *count == 0 {
            Vec::new()
        } else {
            fastnbt::to_bytes(&tag).ok()?
        };
        edits.push(Debit {
            slot: slot as u32,
            before: before.clone(),
            after,
        });
    }
    needed.values().all(|&n| n == 0).then_some(edits)
}

/// Progress advances only while the table's chunk is loaded. A completed
/// job stays pending until a host transaction actually delivers its output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    product: Product,
    progress: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner: Option<[u8; 16]>,
}

impl Job {
    pub fn start(product: Product) -> Self {
        Self {
            product,
            progress: 1,
            owner: None,
        }
    }

    pub fn product(self) -> Product {
        self.product
    }

    pub fn progress(self) -> u32 {
        self.progress
    }

    pub fn valid(self) -> bool {
        (1..=self.product.recipe().ticks).contains(&self.progress)
    }

    pub fn tick(&mut self) -> bool {
        let finish = self.product.recipe().ticks;
        self.progress = self.progress.saturating_add(1).min(finish);
        self.progress == finish
    }
}

type TableTag = BTreeMap<String, Value>;

fn read_table(bytes: &[u8]) -> Option<(TableTag, Option<Job>)> {
    let tag: TableTag = if bytes.is_empty() {
        TableTag::new()
    } else {
        fastnbt::from_bytes(bytes).ok()?
    };
    let job = match tag.get(JOB_KEY) {
        None => None,
        Some(value) => {
            let job: Job = fastnbt::from_value(value).ok()?;
            if !job.valid() {
                return None;
            }
            Some(job)
        }
    };
    Some((tag, job))
}

fn name_from_item(item: &[u8]) -> Option<Value> {
    let mut item: TableTag = fastnbt::from_bytes(item).ok()?;
    let Value::Compound(mut components) = item.remove("components")? else {
        return None;
    };
    components.remove("minecraft:custom_name")
}

pub(super) fn placed(event: &mut BlockItemPlaced<'_>) {
    if !is_table(event.state) {
        return;
    }
    let Some(name) = name_from_item(event.original) else {
        return;
    };
    let Some(snapshot) = event.world.entity_snapshot(event.position) else {
        return;
    };
    if snapshot.state != event.state {
        return;
    }
    let Some((mut tag, _)) = read_table(&snapshot.nbt) else {
        return;
    };
    tag.insert(NAME_KEY.into(), name);
    if let Ok(bytes) = fastnbt::to_bytes(&tag) {
        event
            .world
            .compare_entity(event.position, &snapshot, &bytes);
    }
}

fn write_job(mut tag: TableTag, job: Job) -> Option<Vec<u8>> {
    tag.insert(JOB_KEY.to_owned(), fastnbt::to_value(job).ok()?);
    fastnbt::to_bytes(&tag).ok()
}

fn is_table(state: u32) -> bool {
    crate::APIS
        .get()
        .is_some_and(|api| api.content.state(crate::SIEGE_TABLE) == Some(state))
}

const SELECTION_KEY: &str = "siegeweapons:selection";
const TABLE_MENU_BIT: u64 = 1 << 63;
const MENU_SLOTS: usize = 18;
const CRAFT: u64 = 6;
const PREVIOUS: u64 = 16;
const NEXT: u64 = 17;
const ACCESS: [Access; MENU_SLOTS] = [Access {
    take: false,
    insert: false,
}; MENU_SLOTS];
#[derive(Clone, Copy)]
struct View {
    position: Pos,
    incarnation: u64,
    selection: Product,
    changed: bool,
}

type Views = HashMap<String, BTreeMap<u64, View>>;
static VIEWS: OnceLock<Mutex<Views>> = OnceLock::new();
static NEXT_VIEW: AtomicU64 = AtomicU64::new(1);
static JOB_LOCK: Mutex<()> = Mutex::new(());

fn views() -> &'static Mutex<Views> {
    VIEWS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn is_menu(id: u64) -> bool {
    id & TABLE_MENU_BIT != 0
}

fn context(pos: Pos, incarnation: u64) -> [u8; 20] {
    let mut bytes = [0; 20];
    for (index, value) in [pos.x, pos.y, pos.z].into_iter().enumerate() {
        bytes[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes[12..].copy_from_slice(&incarnation.to_le_bytes());
    bytes
}

fn position(bytes: &[u8]) -> Option<(Pos, u64)> {
    let bytes: &[u8; 20] = bytes.try_into().ok()?;
    Some((
        Pos {
            x: i32::from_le_bytes(bytes[0..4].try_into().ok()?),
            y: i32::from_le_bytes(bytes[4..8].try_into().ok()?),
            z: i32::from_le_bytes(bytes[8..12].try_into().ok()?),
        },
        u64::from_le_bytes(bytes[12..].try_into().ok()?),
    ))
}

fn selected(tag: &TableTag, job: Option<Job>) -> Product {
    job.map(Job::product)
        .or_else(|| {
            tag.get(SELECTION_KEY)
                .and_then(|value| fastnbt::from_value(value).ok())
        })
        .unwrap_or(Product::Catapult)
}

fn display_stack(id: &str, count: u32, name: &str) -> Option<Vec<u8>> {
    let mut tag = BTreeMap::from([
        ("id", Value::String(id.into())),
        ("count", Value::Int(count as i32)),
    ]);
    if !name.is_empty() {
        tag.insert(
            "components",
            Value::Compound(HashMap::from([(
                "minecraft:custom_name".into(),
                Value::String(name.into()),
            )])),
        );
    }
    fastnbt::to_bytes(&tag).ok()
}

fn icon(product: Product) -> &'static str {
    match product.recipe().output {
        Output::Entity("siegeweapons:catapult") => crate::CATAPULT_ITEM,
        Output::Entity(_) => crate::BALLISTA_ITEM,
        Output::Item(id, _) => id,
    }
}

fn menu_stacks(selection: Product, job: Option<Job>) -> Vec<Option<Vec<u8>>> {
    let selection = job.map_or(selection, Job::product);
    let recipe = selection.recipe();
    let mut slots = vec![None; MENU_SLOTS];
    for (i, product) in Product::ALL.into_iter().enumerate() {
        slots[i] = display_stack(
            icon(product),
            1,
            &format!(
                "{}{} ×{}",
                if product == selection {
                    "Selected: "
                } else {
                    ""
                },
                product.label(),
                product.recipe().amount
            ),
        );
    }
    slots[6] = display_stack(
        if job.is_some() {
            "minecraft:gray_dye"
        } else {
            "minecraft:lime_dye"
        },
        1,
        if job.is_some() {
            "Crafting..."
        } else {
            "Craft (uses your inventory)"
        },
    );
    let status = job.map_or_else(
        || format!("Duration: {} ticks", recipe.ticks),
        |job| {
            format!(
                "{}: {}% ({}/{})",
                selection.label(),
                job.progress() * 100 / recipe.ticks,
                job.progress(),
                recipe.ticks
            )
        },
    );
    slots[7] = if cfg!(feature = "release-assets") {
        display_stack(icon(selection), 1, selection.label())
    } else {
        display_stack("minecraft:clock", 1, &status)
    };
    let progress = job.map_or(0, |job| job.progress() * 180 / recipe.ticks);
    slots[8] = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "count": 1i32,
        "components": {
            "minecraft:custom_name": "Build progress",
            "minecraft:custom_data": {
                "moddedmc:screen_state": {
                    "progress": progress as i32,
                    "release_progress": job.map_or(0, |job| job.progress() * 110 / recipe.ticks) as i32,
                    "idle": i32::from(job.is_none()),
                    "busy": i32::from(job.is_some()),
                    "selection": format!("{}x {}", recipe.amount, selection.label()),
                },
            },
        },
    }))
    .ok();
    if job.is_none() {
        for (i, &(id, count)) in recipe.materials.iter().enumerate() {
            slots[9 + i] = display_stack(id, count, "");
        }
    }
    slots
}

fn reachable(player: &Player<'_>, pos: Pos) -> bool {
    let p = player.position();
    (p.x - f64::from(pos.x) - 0.5).powi(2)
        + (p.y - f64::from(pos.y) - 0.5).powi(2)
        + (p.z - f64::from(pos.z) - 0.5).powi(2)
        <= 64.0
}

fn table_snapshot(world: World<'_>, pos: Pos, incarnation: u64) -> Option<content::EntitySnapshot> {
    world
        .entity_snapshot(pos)
        .filter(|s| is_table(s.state) && s.incarnation == incarnation)
}

pub(super) fn valid(event: Validity<'_>) -> bool {
    position(event.context).is_some_and(|(pos, incarnation)| {
        reachable(&event.player, pos) && table_snapshot(event.world, pos, incarnation).is_some()
    })
}

fn refresh(world: World<'_>, pos: Pos, incarnation: u64, job: Option<Job>) {
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let list = views().lock().ok().and_then(|entries| {
        Some(
            entries
                .get(dimension)?
                .iter()
                .filter_map(|(&id, view)| {
                    (view.position == pos && view.incarnation == incarnation)
                        .then_some((id, view.selection))
                })
                .collect::<Vec<_>>(),
        )
    });
    for (id, selection) in list.into_iter().flatten() {
        refresh_view(world, id, selection, job);
    }
}

fn refresh_view(world: World<'_>, id: u64, selection: Product, job: Option<Job>) {
    let Some(runtime) = crate::RUNTIME.get() else {
        return;
    };
    runtime.apis.cart_menus.mutate(
        world,
        runtime.cart_menu,
        id,
        &ACCESS,
        &menu_stacks(selection, job),
        || true,
    );
}

fn settle_closed(runtime: &crate::Runtime, world: World<'_>, dimension: &str) {
    let Ok(mut entries) = views().lock() else {
        return;
    };
    let Some(entries) = entries.get_mut(dimension) else {
        return;
    };
    entries.retain(|&id, view| {
        if runtime
            .apis
            .cart_menus
            .is_open(world, runtime.cart_menu, id)
        {
            return true;
        }
        if view.changed
            && let Some(snapshot) = table_snapshot(world, view.position, view.incarnation)
            && let Some((mut tag, None)) = read_table(&snapshot.nbt)
            && let Ok(value) = fastnbt::to_value(view.selection)
        {
            tag.insert(SELECTION_KEY.into(), value);
            if let Ok(bytes) = fastnbt::to_bytes(&tag) {
                return !world.compare_entity(view.position, &snapshot, &bytes);
            }
        }
        false
    });
}

pub(super) fn used(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    if !ctx.main_hand || !is_table(ctx.state) {
        return BlockUseResult::Pass;
    }
    let Ok(_guard) = JOB_LOCK.try_lock() else {
        return BlockUseResult::Fail;
    };
    let (Some(runtime), Some(player), Some(dimension)) = (
        crate::RUNTIME.get(),
        ctx.player.and_then(|p| p.as_player()),
        ctx.world.dimension_id(),
    ) else {
        return BlockUseResult::Fail;
    };
    settle_closed(runtime, ctx.world, dimension);
    let Some(snapshot) = ctx.world.entity_snapshot(ctx.position) else {
        return BlockUseResult::Fail;
    };
    if snapshot.state != ctx.state || !reachable(&player, ctx.position) {
        return BlockUseResult::Fail;
    }
    let Some((tag, job)) = read_table(&snapshot.nbt) else {
        return BlockUseResult::Fail;
    };
    let inventory = NEXT_VIEW.fetch_add(1, Ordering::Relaxed) | TABLE_MENU_BIT;
    let selection = selected(&tag, job);
    let controls: Vec<_> = (0..=CRAFT)
        .chain([PREVIOUS, NEXT])
        .map(|tag| Control {
            slot: tag as u8,
            tag,
        })
        .collect();
    let title = tag
        .get(NAME_KEY)
        .and_then(|name| serde_json::to_string(name).ok())
        .and_then(|json| runtime.apis.text.resolve(&json));
    let title = moddedmc_api::inventory_menu::layout_title(
        if cfg!(feature = "release-assets") {
            "siegeweapons:release_workshop"
        } else {
            "siegeweapons:workshop"
        },
        title.as_deref().unwrap_or("Siege Table"),
    );
    let opened = runtime.apis.cart_menus.open(
        &player,
        runtime.cart_menu,
        inventory,
        &title,
        ManagedSlots {
            world: ctx.world,
            access: &ACCESS,
            controls: &controls,
            context: &context(ctx.position, snapshot.incarnation),
        },
        || Some(menu_stacks(selection, job)),
    );
    if opened {
        if let Ok(mut entries) = views().lock() {
            entries.entry(dimension.into()).or_default().insert(
                inventory,
                View {
                    position: ctx.position,
                    incarnation: snapshot.incarnation,
                    selection,
                    changed: false,
                },
            );
        }
        BlockUseResult::Consume
    } else {
        BlockUseResult::Fail
    }
}

pub(super) fn action(event: Action<'_>) {
    let (Some(runtime), Some(dimension)) = (crate::RUNTIME.get(), event.world.dimension_id())
    else {
        return;
    };
    let Ok(_guard) = JOB_LOCK.try_lock() else {
        return;
    };
    let Ok(mut entries) = views().lock() else {
        return;
    };
    let Some(view) = entries
        .get_mut(dimension)
        .and_then(|entries| entries.get_mut(&event.inventory))
    else {
        return;
    };
    let View {
        position: pos,
        incarnation,
        selection,
        ..
    } = *view;
    if !reachable(&event.player, pos) {
        return;
    }
    let Some(snapshot) = table_snapshot(event.world, pos, incarnation) else {
        return;
    };
    let Some((tag, job)) = read_table(&snapshot.nbt) else {
        return;
    };
    if job.is_some() {
        return;
    }
    let product = match event.tag {
        PREVIOUS | NEXT => Some(selection.browse(event.tag == NEXT)),
        tag => usize::try_from(tag).ok().and_then(Product::from_index),
    };
    if let Some(product) = product {
        view.selection = product;
        view.changed = true;
        drop(entries);
        refresh_view(event.world, event.inventory, product, None);
        return;
    }
    drop(entries);
    if event.tag != CRAFT {
        return;
    }
    let product = selection;
    let started = event
        .player
        .with_entity_context(|world, rider| {
            if world.dimension_id() != Some(dimension) || !rider.may_build() {
                return false;
            }
            let Some(owner) = runtime.apis.mobs.uuid(rider) else {
                return false;
            };
            let slots: Option<Vec<_>> = (0..36)
                .map(|slot| {
                    let stack = rider.player_inventory_stack(slot);
                    if stack.is_none() && rider.player_inventory_item(slot).is_some() {
                        None
                    } else {
                        Some(stack)
                    }
                })
                .collect();
            let Some(debits) = slots.and_then(|slots| plan_debit(product, &slots)) else {
                event.player.action_bar("Missing siege table materials.");
                return false;
            };
            let job = Job {
                owner: Some(owner),
                ..Job::start(product)
            };
            let Some(bytes) = write_job(tag.clone(), job) else {
                return false;
            };
            let edits: Vec<_> = debits
                .iter()
                .map(|debit| SlotEdit {
                    slot: debit.slot,
                    expected: &debit.before,
                    replacement: &debit.after,
                })
                .collect();
            runtime.apis.table_transactions.compare(
                world,
                rider,
                &edits,
                Some(BlockEntityEdit {
                    position: pos,
                    expected: &snapshot,
                    replacement: &bytes,
                }),
            )
        })
        .unwrap_or(false);
    if started {
        if let Ok(mut index) = active().lock() {
            index.entry(dimension.into()).or_default().insert(pos);
        }
        if let Some((_, job)) = event
            .world
            .entity_snapshot(pos)
            .and_then(|s| read_table(&s.nbt))
        {
            refresh(event.world, pos, incarnation, job);
        }
    }
}

fn output_position(pos: Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 1.5,
        f64::from(pos.z) + 0.5,
    ]
}

fn item_output_velocity(horizontal: [f64; 2]) -> [f64; 3] {
    [horizontal[0] * 0.2 - 0.1, 0.2, horizontal[1] * 0.2 - 0.1]
}

fn completion_pitch(sample: f32) -> f32 {
    (sample * 0.4 + 0.8).recip()
}

fn deliver(world: World<'_>, pos: Pos, job: Job, block: BlockEntityEdit<'_>) -> bool {
    let Some(runtime) = crate::RUNTIME.get() else {
        return false;
    };
    let position = output_position(pos);
    match job.product().recipe().output {
        Output::Item(id, count) => {
            let Some(stack) = display_stack(id, count, "") else {
                return false;
            };
            runtime.apis.table_output.item(
                world,
                block,
                &stack,
                position,
                item_output_velocity([rand::random(), rand::random()]),
            )
        }
        Output::Entity(_) => {
            let kind = match job.product() {
                Product::Catapult => crate::physics::WeaponKind::Catapult,
                Product::Ballista => crate::physics::WeaponKind::Ballista,
                _ => return false,
            };
            let Some(machine) = crate::physics::Machine::new_configured(
                kind,
                job.owner.unwrap_or_else(crate::new_actor_uuid),
                0.0,
                crate::config::get(),
            ) else {
                return false;
            };
            let Some(data) = crate::encode_actor(&crate::ActorData::Machine(machine)) else {
                return false;
            };
            let (width, height) = kind.dimensions();
            runtime.apis.actors.spawn_journaled(
                &world,
                runtime.actor_kind,
                &Spawn {
                    uuid: crate::new_actor_uuid(),
                    position,
                    width,
                    height,
                    physics: true,
                    data: &data,
                },
                SpawnSource::Block(block),
            )
        }
    }
}

pub(super) fn tick(world: World<'_>, _: u64, events: &[ContentEvent]) {
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let sites = {
        let Ok(mut index) = active().lock() else {
            return;
        };
        let sites = if let Some(existing) = index.get_mut(dimension) {
            existing
        } else if events.is_empty() {
            // Still need to run settle_closed below, so leave sites empty without allocating a key.
            drop(index);
            let Ok(_guard) = JOB_LOCK.try_lock() else {
                return;
            };
            if let Some(runtime) = crate::RUNTIME.get() {
                settle_closed(runtime, world, dimension);
            }
            return;
        } else {
            index.entry(dimension.into()).or_default()
        };
        for event in events {
            if event.reason == content::UNLOADED || !is_table(event.state) {
                sites.remove(&event.position);
            } else if world
                .entity_snapshot(event.position)
                .and_then(|s| read_table(&s.nbt))
                .is_some_and(|(_, job)| job.is_some())
            {
                sites.insert(event.position);
            }
        }
        sites.iter().copied().collect::<Vec<_>>()
    };
    let Ok(_guard) = JOB_LOCK.try_lock() else {
        return;
    };
    if let Some(runtime) = crate::RUNTIME.get() {
        settle_closed(runtime, world, dimension);
    }
    for pos in sites {
        let Some(snapshot) = world.entity_snapshot(pos).filter(|s| is_table(s.state)) else {
            continue;
        };
        let Some((mut tag, Some(mut job))) = read_table(&snapshot.nbt) else {
            if let Ok(mut index) = active().lock()
                && let Some(sites) = index.get_mut(dimension)
            {
                sites.remove(&pos);
            }
            continue;
        };
        if !job.tick() {
            if let Some(bytes) = write_job(tag.clone(), job)
                && world.compare_entity(pos, &snapshot, &bytes)
            {
                refresh(world, pos, snapshot.incarnation, Some(job));
            }
            continue;
        }
        // Both outputs publish from the exact saved block preimage.
        tag.remove(JOB_KEY);
        tag.remove(SELECTION_KEY);
        let Ok(cleared) = fastnbt::to_bytes(&tag) else {
            continue;
        };
        if deliver(
            world,
            pos,
            job,
            BlockEntityEdit {
                position: pos,
                expected: &snapshot,
                replacement: &cleared,
            },
        ) {
            if let Some(runtime) = crate::RUNTIME.get() {
                runtime.apis.effects.play_sound(
                    world,
                    [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)],
                    "minecraft:block.anvil.place",
                    SOUND_NEUTRAL,
                    3.0,
                    completion_pitch(rand::random()),
                );
            }
            refresh(world, pos, snapshot.incarnation, None);
            if let Ok(mut index) = active().lock()
                && let Some(sites) = index.get_mut(dimension)
            {
                sites.remove(&pos);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workshop_controls_wrap_and_publish_progress_to_companion() {
        assert_eq!(Product::Catapult.browse(false), Product::ExplosionPot);
        assert_eq!(Product::ExplosionPot.browse(true), Product::Catapult);
        assert_eq!(Product::Ballista.browse(true), Product::Bolt);
        let mut job = Job::start(Product::Bolt);
        for _ in 0..14 {
            job.tick();
        }
        let slots = menu_stacks(Product::Catapult, Some(job));
        let root: TableTag = fastnbt::from_bytes(slots[8].as_ref().unwrap()).unwrap();
        let Value::Compound(components) = &root["components"] else {
            panic!("missing components")
        };
        let Value::Compound(custom) = &components["minecraft:custom_data"] else {
            panic!("missing custom data")
        };
        let Value::Compound(state) = &custom["moddedmc:screen_state"] else {
            panic!("missing screen state")
        };
        assert_eq!(state["progress"], Value::Int(90));
        assert_eq!(state["release_progress"], Value::Int(55));
        assert_eq!(state["idle"], Value::Int(0));
        assert_eq!(state["busy"], Value::Int(1));
        assert_eq!(
            state["selection"],
            Value::String("3x Ballista bolts".into())
        );
    }

    #[test]
    fn menu_uses_player_inventory_and_read_only_recipe_displays() {
        let mut tag = TableTag::new();
        assert_eq!(selected(&tag, None), Product::Catapult);
        tag.insert(
            SELECTION_KEY.into(),
            fastnbt::to_value(Product::Bolt).unwrap(),
        );
        let slots = menu_stacks(selected(&tag, None), None);
        assert_eq!(slots.len(), MENU_SLOTS);
        assert!(ACCESS.iter().all(|slot| !slot.take && !slot.insert));
        for (i, &(id, count)) in Product::Bolt.recipe().materials.iter().enumerate() {
            let raw: TableTag = fastnbt::from_bytes(slots[9 + i].as_ref().unwrap()).unwrap();
            assert_eq!(raw["id"], Value::String(id.into()));
            assert_eq!(raw["count"], Value::Int(count as i32));
        }
        let job = Job {
            owner: Some([7; 16]),
            ..Job::start(Product::Cluster)
        };
        let bytes = write_job(tag.clone(), job).unwrap();
        let (saved, restored) = read_table(&bytes).unwrap();
        assert_eq!(restored, Some(job));
        assert_eq!(selected(&saved, restored), Product::Cluster);
        assert!(
            menu_stacks(Product::Bolt, restored)[9..]
                .iter()
                .all(Option::is_none)
        );
        assert_eq!(
            output_position(Pos { x: -2, y: 64, z: 3 }),
            [-1.5, 65.5, 3.5]
        );
        assert_eq!(
            position(&context(Pos { x: -2, y: 64, z: 3 }, 17)),
            Some((Pos { x: -2, y: 64, z: 3 }, 17))
        );
    }

    #[test]
    fn completion_feedback_uses_release_item_motion_and_anvil_pitch() {
        assert_eq!(item_output_velocity([0.0, 0.5]), [-0.1, 0.2, 0.0]);
        assert_eq!(item_output_velocity([0.5, 0.0]), [0.0, 0.2, -0.1]);
        assert!((item_output_velocity([0.75, 0.5])[0] - 0.05).abs() < f64::EPSILON);
        assert!((completion_pitch(0.0) - 1.25).abs() < f32::EPSILON);
        assert!((completion_pitch(0.5) - 1.0).abs() < f32::EPSILON);
        assert!((completion_pitch(1.0) - 1.0 / 1.2).abs() < f32::EPSILON);
    }

    #[test]
    fn all_recipes_complete_at_source_tick_and_never_advance_past_it() {
        for product in Product::ALL {
            let mut job = Job::start(product);
            for _ in 1..product.recipe().ticks - 1 {
                assert!(!job.tick());
            }
            assert!(job.tick());
            assert_eq!(job.progress(), product.recipe().ticks);
            assert!(job.tick());
            assert_eq!(job.progress(), product.recipe().ticks);
        }
    }

    fn stack(id: &str, count: i32) -> Vec<u8> {
        fastnbt::to_bytes(&BTreeMap::from([
            ("id", Value::String(id.into())),
            ("count", Value::Int(count)),
            ("components", Value::Compound(Default::default())),
        ]))
        .unwrap()
    }

    #[test]
    fn every_selectable_release_recipe_has_exact_inputs_duration_and_output() {
        // SiegeTableRecipe and the selection/output factories in SiegeWeapons
        // 0.2.5. The two unused cart constants are not menu selections.
        type Expected = (Product, u32, u32, Output, &'static [(&'static str, u32)]);
        let expected: [Expected; 6] = [
            (
                Product::Catapult,
                8500,
                1,
                Output::Entity("siegeweapons:catapult"),
                &[
                    ("minecraft:oak_log", 16),
                    ("minecraft:oak_planks", 64),
                    ("minecraft:string", 32),
                    ("minecraft:leather", 16),
                    ("minecraft:lead", 4),
                    ("minecraft:iron_ingot", 16),
                    ("minecraft:iron_nugget", 8),
                ],
            ),
            (
                Product::Ballista,
                4000,
                1,
                Output::Entity("siegeweapons:ballista"),
                &[
                    ("minecraft:oak_planks", 16),
                    ("minecraft:string", 16),
                    ("minecraft:lead", 4),
                    ("minecraft:iron_ingot", 16),
                    ("minecraft:iron_nugget", 8),
                ],
            ),
            (
                Product::Bolt,
                30,
                3,
                Output::Item("siegeweapons:ballista_projectile_item", 1),
                &[
                    ("minecraft:oak_planks", 3),
                    ("minecraft:feather", 1),
                    ("minecraft:iron_ingot", 1),
                ],
            ),
            (
                Product::Cluster,
                10,
                1,
                Output::Item("siegeweapons:cobble_cluster_item", 1),
                &[("minecraft:cobblestone", 1)],
            ),
            (
                Product::FirePot,
                30,
                1,
                Output::Item("siegeweapons:fire_pot_item", 1),
                &[
                    ("minecraft:decorated_pot", 1),
                    ("minecraft:gunpowder", 1),
                    ("minecraft:wheat", 3),
                    ("minecraft:fire_charge", 1),
                ],
            ),
            (
                Product::ExplosionPot,
                30,
                1,
                Output::Item("siegeweapons:explosion_pot_item", 1),
                &[
                    ("minecraft:decorated_pot", 1),
                    ("minecraft:gunpowder", 5),
                    ("minecraft:sand", 4),
                ],
            ),
        ];
        assert_eq!(Product::ALL, expected.map(|entry| entry.0));
        for (index, (product, ticks, amount, output, materials)) in expected.into_iter().enumerate()
        {
            assert_eq!(Product::from_index(index), Some(product));
            let recipe = product.recipe();
            assert_eq!(recipe.ticks, ticks, "{product:?}");
            assert_eq!(recipe.amount, amount, "{product:?}");
            assert_eq!(recipe.output, output, "{product:?}");
            assert_eq!(recipe.materials.len(), materials.len(), "{product:?}");
            assert_eq!(
                recipe.materials.iter().copied().collect::<BTreeMap<_, _>>(),
                materials.iter().copied().collect::<BTreeMap<_, _>>(),
                "{product:?}"
            );
        }
        assert_eq!(Product::from_index(6), None);
    }

    #[test]
    fn split_debit_preserves_components_and_never_uses_offhand() {
        let mut slots = vec![None; 41];
        slots[0] = Some(stack("minecraft:oak_planks", 1));
        slots[9] = Some(stack("minecraft:oak_planks", 5));
        slots[10] = Some(stack("minecraft:iron_ingot", 1));
        slots[40] = Some(stack("minecraft:feather", 1));
        assert!(plan_debit(Product::Bolt, &slots).is_none());
        slots[11] = slots[40].take();
        let edits = plan_debit(Product::Bolt, &slots).unwrap();
        assert_eq!(
            edits.iter().map(|e| e.slot).collect::<Vec<_>>(),
            [0, 9, 10, 11]
        );
        assert!(edits[0].after.is_empty());
        let tag: BTreeMap<String, Value> = fastnbt::from_bytes(&edits[1].after).unwrap();
        assert_eq!(tag["count"], Value::Int(3));
        assert!(tag.contains_key("components"));
        assert!(edits[2].after.is_empty() && edits[3].after.is_empty());
    }

    #[test]
    fn renamed_table_keeps_its_item_component_through_saved_jobs() {
        let name = Value::Compound(HashMap::from([
            ("text".into(), Value::String("East Workshop".into())),
            ("color".into(), Value::String("gold".into())),
        ]));
        let item = fastnbt::to_bytes(&TableTag::from([(
            "components".into(),
            Value::Compound(HashMap::from([(
                "minecraft:custom_name".into(),
                name.clone(),
            )])),
        )]))
        .unwrap();
        let tag = TableTag::from([(NAME_KEY.into(), name_from_item(&item).unwrap())]);
        let job = Job::start(Product::Bolt);
        let (saved, restored_job) = read_table(&write_job(tag, job).unwrap()).unwrap();
        assert_eq!(saved.get(NAME_KEY), Some(&name));
        assert_eq!(restored_job, Some(job));
        assert_eq!(name_from_item(&stack(crate::SIEGE_TABLE, 1)), None);
    }

    #[test]
    fn saved_job_resumes_and_completion_is_retryable() {
        let mut job = Job::start(Product::Cluster);
        for _ in 0..4 {
            assert!(!job.tick());
        }
        let bytes = fastnbt::to_bytes(&job).unwrap();
        let mut restored: Job = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(job, restored);
        assert!(restored.valid());
        for _ in 0..4 {
            assert!(!restored.tick());
        }
        assert!(restored.tick());
        assert!(restored.tick());
        assert_eq!(restored.progress(), 10);
    }

    #[test]
    fn table_state_preserves_other_fields_and_rejects_invalid_job() {
        let mut tag = TableTag::new();
        tag.insert("CustomName".into(), Value::String("Workshop".into()));
        let bytes = write_job(tag.clone(), Job::start(Product::Bolt)).unwrap();
        let (saved, job) = read_table(&bytes).unwrap();
        assert_eq!(saved["CustomName"], tag["CustomName"]);
        assert_eq!(job, Some(Job::start(Product::Bolt)));
        assert!(
            read_table(
                &write_job(
                    tag,
                    Job {
                        product: Product::Bolt,
                        progress: 0,
                        owner: None,
                    }
                )
                .unwrap()
            )
            .is_none()
        );
    }
}
