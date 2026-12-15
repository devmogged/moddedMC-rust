//! Opt-in recipe catalog and placement for the current managed menu only.
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashSet},
    ffi::c_void,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use moddedmc_api::abi::{self, Str};
use pumpkin_core::{
    entity::player::Player,
    plugin::{
        BoxFuture, EventPriority, EventRwHandler,
        api::events::inventory::inventory_interact::InventoryInteractEvent,
        player::{player_custom_payload::PlayerCustomPayloadEvent, player_leave::PlayerLeaveEvent},
    },
    server::Server,
};
use pumpkin_data::{item::Item, item_stack::ItemStack, packet::CURRENT_MC_VERSION};
use pumpkin_inventory::screen_handler::ScreenHandler;
use pumpkin_protocol::{
    codec::item_stack_seralizer::ItemStackSerializer, java::client::play::CCustomPayload,
};
use serde::{Deserialize, Serialize};

use super::{invoke_callback, managed, open_player};
use crate::{lock, stacks};
use managed::screen::ManagedScreen;

const CHANNEL: &str = "moddedmc:managed_recipe_book";
const VERSION: u8 = 1;
const MAX_BYTES: usize = 512 * 1024;
const MAX_RECIPES: usize = 512;
const MAX_ALTERNATIVES: usize = 128;
static NEXT: AtomicU64 = AtomicU64::new(1);
static CLIENTS: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(Mutex::default);

pub static TABLE: abi::ManagedRecipeBookV1 = abi::ManagedRecipeBookV1 {
    size: size_of::<abi::ManagedRecipeBookV1>(),
    attach,
};

#[derive(Clone)]
pub(super) struct Layout {
    pub inputs: Vec<usize>,
    pub result: usize,
    pub container: Option<usize>,
}

#[derive(Deserialize)]
struct Definition {
    id: String,
    #[serde(default)]
    group: String,
    category: String,
    #[serde(default)]
    shaped: bool,
    #[serde(default)]
    always: bool,
    ingredients: Vec<Vec<String>>,
    result: Vec<u8>,
    #[serde(default)]
    container: Option<Vec<u8>>,
}

pub(super) struct Recipe {
    id: String,
    group: String,
    category: String,
    pub shaped: bool,
    always: bool,
    pub ingredients: Vec<Vec<&'static Item>>,
    result: ItemStack,
    container: Option<ItemStack>,
}

pub(super) struct Book {
    pub layout: Layout,
    token: u64,
    sequence: u32,
    generation: Option<u64>,
    provider: abi::ManagedRecipeCatalogFn,
    recipes: Vec<Recipe>,
    last_query: Option<Instant>,
    last_sent: Option<(u64, usize)>,
}

pub(super) fn valid_id(id: &str) -> bool {
    id.len() <= 256
        && id.split_once(':').is_some_and(|(ns, path)| {
            !ns.is_empty()
                && !path.is_empty()
                && ns
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
                && path.split('/').all(|part| {
                    !part.is_empty()
                        && part != "."
                        && part != ".."
                        && part.bytes().all(|b| {
                            b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b)
                        })
                })
        })
}

fn decode_recipe(def: Definition, inputs: usize) -> Option<Recipe> {
    if !valid_id(&def.id)
        || def.group.len() > 128
        || def.category.is_empty()
        || def.category.len() > 64
        || !def
            .category
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
        || def.ingredients.is_empty()
        || def.ingredients.len() > inputs
        || def.ingredients.iter().all(Vec::is_empty)
    {
        return None;
    }
    let ingredients = def
        .ingredients
        .into_iter()
        .map(|ids| {
            if ids.len() > MAX_ALTERNATIVES || (!def.shaped && ids.is_empty()) {
                return None;
            }
            let mut items = Vec::new();
            for id in ids {
                if !valid_id(&id) {
                    return None;
                }
                let item = Item::from_registry_key(&id)?;
                if item == &Item::AIR {
                    return None;
                }
                if !items.contains(&item) {
                    items.push(item);
                }
            }
            Some(items)
        })
        .collect::<Option<Vec<_>>>()?;
    let result = stacks::read_stack(Str::new(&def.result)).filter(|stack| !stack.is_empty())?;
    let container = match def.container {
        Some(bytes) => {
            Some(stacks::read_stack(Str::new(&bytes)).filter(|stack| !stack.is_empty())?)
        }
        None => None,
    };
    Some(Recipe {
        id: def.id,
        group: def.group,
        category: def.category,
        shaped: def.shaped,
        always: def.always,
        ingredients,
        result,
        container,
    })
}

#[derive(Default)]
struct CatalogBytes {
    data: Option<Vec<u8>>,
    invalid: bool,
}

unsafe extern "C" fn collect(ctx: *mut c_void, key: u64, value: Str) {
    // SAFETY: this is the live collector for the synchronous catalog callback.
    let output = unsafe { &mut *ctx.cast::<CatalogBytes>() };
    if key != 0
        || output.data.is_some()
        || value.len == 0
        || value.len > MAX_BYTES
        || value.ptr.is_null()
    {
        output.invalid = true;
        return;
    }
    // SAFETY: the provider borrows the bounded value through this sink.
    output.data = Some(unsafe { value.bytes() }.to_vec());
}

fn load(
    provider: abi::ManagedRecipeCatalogFn,
    context: &[u8],
    inputs: usize,
) -> Option<Vec<Recipe>> {
    let mut output = CatalogBytes::default();
    let sink = abi::Sink {
        ctx: (&raw mut output).cast(),
        put: collect,
    };
    // SAFETY: the provider borrows its own opening context and the synchronous sink.
    if !invoke_callback(|| unsafe { provider(Str::new(context), sink) }) || output.invalid {
        return None;
    }
    let raw: Vec<Definition> = serde_json::from_slice(&output.data?).ok()?;
    if raw.len() > MAX_RECIPES {
        return None;
    }
    let mut recipes = Vec::with_capacity(raw.len());
    let mut ids = HashSet::new();
    for entry in raw {
        let recipe = decode_recipe(entry, inputs)?;
        if !ids.insert(recipe.id.clone()) {
            return None;
        }
        recipes.push(recipe);
    }
    Some(recipes)
}

fn unlocked(player: &Player) -> HashSet<&'static str> {
    lock(&player.advancements)
        .progress
        .map
        .iter()
        .filter(|(_, progress)| progress.is_done())
        .flat_map(|(advancement, _)| match &advancement.reward {
            pumpkin_data::advancement_data::AdvancementReward::Recipe(recipe) => {
                std::slice::from_ref(recipe)
            }
            pumpkin_data::advancement_data::AdvancementReward::Full(full) => full.recipes,
            pumpkin_data::advancement_data::AdvancementReward::None
            | pumpkin_data::advancement_data::AdvancementReward::Experience(_) => &[],
        })
        .copied()
        .collect()
}

pub(super) fn wire(stack: &ItemStack) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    ItemStackSerializer(Cow::Borrowed(stack))
        .write_untrusted_with_version(&mut bytes, &CURRENT_MC_VERSION)
        .ok()?;
    (bytes.len() <= abi::MAX_STACK_BYTES).then_some(bytes)
}

impl Book {
    fn refresh(&mut self, server: &Server, context: &[u8]) -> bool {
        let generation = server.datapack_manager.generation();
        if self.generation == Some(generation) {
            return true;
        }
        let Some(recipes) = load(self.provider, context, self.layout.inputs.len()) else {
            self.generation = None;
            self.recipes.clear();
            return false;
        };
        if server.datapack_manager.generation() != generation {
            return false;
        }
        self.recipes = recipes;
        self.generation = Some(generation);
        true
    }

    fn send(&mut self, player: &Player, menu: &ManagedScreen) -> Option<()> {
        #[derive(Serialize)]
        struct WireRecipe<'a> {
            id: &'a str,
            group: &'a str,
            category: &'a str,
            ingredients: Vec<Vec<String>>,
            result: Vec<u8>,
            container: Option<Vec<u8>>,
            craftable: bool,
        }
        #[derive(Serialize)]
        struct WireCatalog<'a> {
            menu: u8,
            token: u64,
            generation: u64,
            inputs: &'a [usize],
            #[serde(rename = "resultSlot")]
            result_slot: usize,
            #[serde(rename = "containerSlot")]
            container_slot: Option<usize>,
            items: BTreeMap<String, Vec<u8>>,
            recipes: Vec<WireRecipe<'a>>,
        }
        let known = unlocked(player);
        let mut items = BTreeMap::new();
        let mut entries = Vec::with_capacity(self.recipes.len());
        for recipe in &self.recipes {
            if !recipe.always && !known.contains(recipe.id.as_str()) {
                continue;
            }
            let mut groups = Vec::with_capacity(recipe.ingredients.len());
            for group in &recipe.ingredients {
                let mut ids = Vec::with_capacity(group.len());
                for item in group {
                    let id = item.identifier().to_string();
                    if !items.contains_key(&id) {
                        items.insert(id.clone(), wire(&ItemStack::new(1, item))?);
                    }
                    ids.push(id);
                }
                groups.push(ids);
            }
            let container = match &recipe.container {
                Some(stack) => Some(wire(stack)?),
                None => None,
            };
            entries.push(WireRecipe {
                id: &recipe.id,
                group: &recipe.group,
                category: &recipe.category,
                ingredients: groups,
                result: wire(&recipe.result)?,
                container,
                craftable: menu.recipe_craftable(&self.layout, recipe, player),
            });
        }
        let mut bytes = Vec::with_capacity(256);
        bytes.extend_from_slice(&[VERSION, 1]);
        serde_json::to_writer(
            &mut bytes,
            &WireCatalog {
                menu: menu.sync_id(),
                token: self.token,
                generation: self.generation?,
                inputs: &self.layout.inputs,
                result_slot: self.layout.result,
                container_slot: self.layout.container,
                items,
                recipes: entries,
            },
        )
        .ok()?;
        if bytes.len() > MAX_BYTES {
            return None;
        }
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for &b in &bytes {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        let sig = (hash, bytes.len());
        if self.last_sent == Some(sig) {
            return Some(());
        }
        self.last_sent = Some(sig);
        player.try_send_client_packet(&CCustomPayload::new(CHANNEL, &bytes));
        Some(())
    }

    fn send_result(&self, player: &Player, menu: u8, sequence: u32, id: &str, placed: bool) {
        #[derive(Serialize)]
        struct WireResult<'a> {
            menu: u8,
            token: u64,
            sequence: u32,
            id: &'a str,
            placed: bool,
        }
        let mut bytes = Vec::with_capacity(96 + id.len());
        bytes.extend_from_slice(&[VERSION, 4]);
        if serde_json::to_writer(
            &mut bytes,
            &WireResult {
                menu,
                token: self.token,
                sequence,
                id,
                placed,
            },
        )
        .is_ok()
        {
            player.try_send_client_packet(&CCustomPayload::new(CHANNEL, &bytes));
        }
    }
}

unsafe extern "C" fn attach(
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    raw: *const abi::ManagedRecipeBookLayout,
    provider: abi::ManagedRecipeCatalogFn,
) -> bool {
    let Some(player) = open_player(player) else {
        return false;
    };
    // SAFETY: the caller borrows the layout and its bounded input array.
    let Some(raw) = (unsafe { raw.as_ref() }) else {
        return false;
    };
    if !(1..=9).contains(&raw.input_count)
        || raw.inputs.is_null()
        || !(-1..=53).contains(&raw.container)
    {
        return false;
    }
    // SAFETY: input_count was checked and the array is borrowed for this call.
    let inputs = unsafe { std::slice::from_raw_parts(raw.inputs, raw.input_count) }
        .iter()
        .map(|&i| usize::from(i))
        .collect::<Vec<_>>();
    let layout = Layout {
        inputs,
        result: usize::from(raw.result),
        container: usize::try_from(raw.container).ok(),
    };
    let current = lock(&player.current_screen_handler);
    let mut handler = lock(&current);
    if !managed::is_open_view(&*handler, (player.world().uuid, kind, inventory)) {
        return false;
    }
    let Some(menu) = handler.as_any_mut().downcast_mut::<ManagedScreen>() else {
        return false;
    };
    if menu.recipe_book.is_some() || !menu.can_use(player) || !menu.recipe_layout_valid(&layout) {
        return false;
    }
    let mut book = Book {
        layout,
        token: NEXT.fetch_add(1, Ordering::Relaxed),
        sequence: 0,
        generation: None,
        provider,
        recipes: Vec::new(),
        last_query: None,
        last_sent: None,
    };
    let Some(server) = player.world().server.upgrade() else {
        return false;
    };
    if !book.refresh(&server, &menu.context) {
        return false;
    }
    if lock(&CLIENTS).contains(&player.entity_id()) {
        let _ = book.send(player, menu);
    }
    menu.recipe_book = Some(book);
    true
}

#[derive(Deserialize)]
struct Selection {
    menu: u8,
    token: u64,
    generation: u64,
    sequence: u32,
    id: String,
    all: bool,
}

fn query(server: &Server, player: &Player, sync: u8) {
    let current = lock(&player.current_screen_handler);
    let mut handler = lock(&current);
    if handler.sync_id() != sync || !handler.can_use(player) {
        return;
    }
    let Some(menu) = handler.as_any_mut().downcast_mut::<ManagedScreen>() else {
        return;
    };
    let Some(mut book) = menu.recipe_book.take() else {
        return;
    };
    let now = Instant::now();
    if book
        .last_query
        .is_none_or(|last| now.duration_since(last) >= Duration::from_millis(200))
    {
        book.last_query = Some(now);
        if book.refresh(server, &menu.context) {
            let _ = book.send(player, menu);
        }
    }
    menu.recipe_book = Some(book);
}

fn select(server: &Server, player: &Player, input: &Selection) {
    // Persistence may synchronously trigger inventory sync. Do not retain the
    // player's outer screen lock while invoking that transaction.
    let current = lock(&player.current_screen_handler).clone();
    let mut handler = lock(&current);
    if !player
        .current_screen_handler
        .try_lock()
        .is_ok_and(|screen| Arc::ptr_eq(&screen, &current))
    {
        return;
    }
    if handler.sync_id() != input.menu || !handler.can_use(player) {
        return;
    }
    let Some(menu) = handler.as_any_mut().downcast_mut::<ManagedScreen>() else {
        return;
    };
    let Some(mut book) = menu.recipe_book.take() else {
        return;
    };
    if book.token == input.token && input.sequence > book.sequence && valid_id(&input.id) {
        book.sequence = input.sequence;
        let known = unlocked(player);
        let placed = book.refresh(server, &menu.context)
            && book.generation == Some(input.generation)
            && book
                .recipes
                .iter()
                .find(|r| r.id == input.id && (r.always || known.contains(r.id.as_str())))
                .is_some_and(|recipe| {
                    menu.place_managed_recipe(&book.layout, recipe, input.all, player)
                });
        book.send_result(player, input.menu, input.sequence, &input.id, placed);
        if book.generation.is_some() {
            let _ = book.send(player, menu);
        }
    }
    menu.recipe_book = Some(book);
}

pub fn attach_events(server: &Server) {
    server
        .plugin_manager
        .register_blocking::<PlayerCustomPayloadEvent, _>(
            Arc::new(Payload),
            EventPriority::Normal,
            None,
        );
    server
        .plugin_manager
        .register_blocking::<PlayerLeaveEvent, _>(Arc::new(Leave), EventPriority::Normal, None);
}

struct Payload;
impl EventRwHandler<PlayerCustomPayloadEvent> for Payload {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut PlayerCustomPayloadEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.channel != CHANNEL {
                return;
            }
            let player = &event.player;
            let bytes = event.data.as_ref();
            if bytes == [VERSION, 0] {
                lock(&CLIENTS).insert(player.entity_id());
                return;
            }
            if !player.living_entity.is_alive()
                || player.is_spectator()
                || !lock(&CLIENTS).contains(&player.entity_id())
            {
                return;
            }
            if let [VERSION, 2, sync] = bytes {
                query(server, player, *sync);
                return;
            }
            if bytes.len() > 1024 || !bytes.starts_with(&[VERSION, 3]) {
                return;
            }
            let Ok(input) = serde_json::from_slice::<Selection>(&bytes[2..]) else {
                return;
            };
            let handler = lock(&player.current_screen_handler).clone();
            if server
                .plugin_manager
                .fire(server, InventoryInteractEvent::new(player.clone()))
                .await
                .cancelled
                || !Arc::ptr_eq(&handler, &lock(&player.current_screen_handler))
                || !player.living_entity.is_alive()
            {
                return;
            }
            player.update_last_action_time();
            select(server, player, &input);
        })
    }
}

struct Leave;
impl EventRwHandler<PlayerLeaveEvent> for Leave {
    fn handle<'a>(
        &'a self,
        _: &'a Arc<Server>,
        event: &'a mut PlayerLeaveEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            lock(&CLIENTS).remove(&event.player.entity_id());
        })
    }
}
