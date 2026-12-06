//! A native merchant screen whose result click settles through a mod callback.
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex, OnceLock, Weak, atomic::Ordering},
};

use moddedmc_api::abi::{self, Str};
use pumpkin_core::{
    entity::{EntityBase, player::Player},
    world::World,
};
use pumpkin_inventory::{
    inventory::SimpleInventory,
    merchant::merchant_screen_handler::MerchantScreenHandler,
    screen_handler::{InventoryPlayer, ScreenHandler, SharedScreenHandler},
};
use pumpkin_nbt::{Nbt, compound::NbtCompound};
use pumpkin_protocol::{
    codec::item_stack_seralizer::ItemStackSerializer,
    java::client::play::{CMerchantOffers, MerchantOffer},
};
use pumpkin_util::{math::position::BlockPos, text::TextComponent};

pub static MERCHANT_SCREEN: abi::MerchantScreenV1 = abi::MerchantScreenV1 {
    size: size_of::<abi::MerchantScreenV1>(),
    open,
};

struct Quotes {
    offers: Vec<MerchantOffer>,
    level: i32,
    xp: i32,
    revision: Vec<u8>,
}

fn read_item(fields: &NbtCompound, key: &str) -> Option<ItemStackSerializer<'static>> {
    let bytes = Nbt::from(fields.get_compound(key)?.clone()).write_canonical();
    crate::stacks::read_stack(Str::new(&bytes))
        .filter(|stack| !stack.is_empty() && stack.item_count <= stack.get_max_stack_size())
        .map(ItemStackSerializer::from)
}

impl Quotes {
    fn read(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > abi::MAX_BLOCK_ENTITY_BYTES {
            return None;
        }
        let nbt = crate::content::read_nbt(bytes)?;
        let rows = nbt.get_list("Offers")?;
        if !(1..=128).contains(&rows.len()) {
            return None;
        }
        let offers = rows
            .iter()
            .map(|row| {
                let fields = row.extract_compound()?;
                let uses = fields.get_int("uses")?;
                let max_uses = fields.get_int("maxUses")?;
                if uses < 0 || max_uses < uses || max_uses == 0 {
                    return None;
                }
                Some(MerchantOffer {
                    base_cost_a: read_item(fields, "buy")?,
                    cost_b: if fields.get("buyB").is_some() {
                        Some(read_item(fields, "buyB")?)
                    } else {
                        None
                    },
                    output: read_item(fields, "sell")?,
                    uses,
                    max_uses,
                    xp: fields.get_int("xp")?.max(0),
                    // The caller supplies the exact effective price for this viewer.
                    reward_exp: false,
                    special_price: 0,
                    price_multiplier: 0.0,
                    demand: 0,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let revision = nbt.get_byte_array("Revision")?;
        if revision.is_empty() || revision.len() > abi::MAX_STACK_BYTES {
            return None;
        }
        Some(Self {
            offers,
            level: nbt.get_int("Level")?.clamp(1, 5),
            xp: nbt.get_int("Xp")?.max(0),
            revision: revision.iter().map(|byte| *byte as u8).collect(),
        })
    }

    fn send(&self, player: &Player, window: u8) {
        player.try_send_client_packet(&CMerchantOffers::new(
            i32::from(window).into(),
            self.offers.clone(),
            self.level.into(),
            self.xp.into(),
            true,
            true,
        ));
    }
}

fn valid(world: &World, player: &Player, pos: BlockPos, incarnation: u64) -> bool {
    !player.is_spectator()
        && player.living_entity.is_alive()
        && std::ptr::eq(world, player.world().as_ref())
        && player
            .get_entity()
            .pos
            .load()
            .squared_distance_to_vec(&pos.to_centered_f64())
            <= 64.0
        && world
            .content_entity_snapshot(&pos)
            .is_some_and(|(_, id, _)| id == incarnation)
}

type StationId = (uuid::Uuid, u64);
static OPEN: LazyLock<Mutex<HashMap<StationId, Weak<View>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

struct View {
    world: Weak<World>,
    pos: BlockPos,
    incarnation: u64,
    action: abi::MerchantActionFn,
    screen: OnceLock<Weak<Mutex<dyn ScreenHandler>>>,
    revision: Mutex<Vec<u8>>,
}

impl View {
    fn change(&self, raw: &dyn InventoryPlayer, choice: Option<usize>) {
        let (Some(player), Some(world), Some(screen)) = (
            raw.as_any().downcast_ref::<Player>(),
            self.world.upgrade(),
            self.screen.get().and_then(Weak::upgrade),
        ) else {
            return;
        };
        if !Arc::ptr_eq(&crate::lock(&player.current_screen_handler), &screen)
            || !valid(&world, player, self.pos, self.incarnation)
        {
            return;
        }
        let Ok(mut revision) = self.revision.try_lock() else {
            return;
        };
        let actor: &dyn EntityBase = player;
        let mut returned = crate::native::Returned::default();
        // SAFETY: arguments are borrowed until the action returns, outside the screen lock.
        let updated = unsafe {
            (self.action)(
                Arc::as_ptr(&world).cast(),
                (&raw const actor).cast(),
                crate::native::pos(self.pos),
                self.incarnation,
                choice.map_or(-1, |index| index as i32),
                Str::new(&revision),
                crate::native::sink(&mut returned),
            )
        };
        let [(0, bytes)] = returned.as_slice() else {
            return;
        };
        let Some(quotes) = Quotes::read(bytes).filter(|_| updated) else {
            return;
        };
        revision.clone_from(&quotes.revision);
        let mut handler = crate::lock(&screen);
        let window = handler.sync_id();
        if let Some(merchant) = handler.as_any_mut().downcast_mut::<MerchantScreenHandler>() {
            merchant.replace_managed_offers(quotes.offers.clone());
            quotes.send(player, window);
        }
    }
}

unsafe extern "C" fn open(raw: *const abi::MerchantScreenOpen) -> bool {
    // SAFETY: the descriptor and borrowed handles are valid during this call.
    let Some(raw) = (unsafe { raw.as_ref() }) else {
        return false;
    };
    // SAFETY: the descriptor lends the world, player and title through this call.
    let (Some(world), Some(player), title) = (unsafe {
        (
            crate::content::world(raw.world).and_then(crate::content::shared),
            crate::content::entity(raw.player).and_then(EntityBase::get_player),
            raw.title.str(),
        )
    }) else {
        return false;
    };
    let pos = crate::content::block_pos(raw.position);
    if player.client.bedrock().is_some()
        || title.is_empty()
        || title.len() > 256
        || !valid(&world, player, pos, raw.incarnation)
    {
        return false;
    }
    // SAFETY: the caller borrows the quote NBT through open.
    let Some(quotes) = Quotes::read(unsafe { raw.quotes.bytes() }) else {
        return false;
    };
    let view = Arc::new(View {
        world: Arc::downgrade(&world),
        pos,
        incarnation: raw.incarnation,
        action: raw.action,
        screen: OnceLock::new(),
        revision: Mutex::new(quotes.revision.clone()),
    });
    {
        let mut open = crate::lock(&OPEN);
        open.retain(|_, view| view.strong_count() != 0);
        let key = (world.uuid, raw.incarnation);
        if open.get(&key).is_some_and(|view| view.strong_count() > 0) {
            return false;
        }
        open.insert(key, Arc::downgrade(&view))
    };
    player.increment_screen_handler_sync_id();
    let window = player.screen_handler_sync_id.load(Ordering::Relaxed);
    let mut handler = MerchantScreenHandler::new(
        window,
        player.inventory(),
        Arc::new(SimpleInventory::new(3)),
        quotes.offers.clone(),
    );
    let authority = Arc::clone(&view);
    handler.validity_check = Some(Box::new(move |raw| {
        let (Some(player), Some(world)) = (
            raw.as_any().downcast_ref::<Player>(),
            authority.world.upgrade(),
        ) else {
            return false;
        };
        valid(&world, player, authority.pos, authority.incarnation)
    }));
    let action = Arc::clone(&view);
    handler.manage_offers(Arc::new(move |player, choice| {
        action.change(player, choice);
    }));
    let screen: SharedScreenHandler = Arc::new(Mutex::new(handler));
    if view.screen.set(Arc::downgrade(&screen)).is_err() {
        return false;
    }
    player.open_handled_screen_direct(screen, &TextComponent::text(title));
    quotes.send(player, window);
    true
}
