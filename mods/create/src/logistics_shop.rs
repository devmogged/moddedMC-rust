//! Create 6.0.10 shop request data and component-aware shopping baskets.
use fastnbt::{IntArray, Value};
use moddedmc_api::{
    Menu, MenuButton, Player, Pos,
    content::World,
    entities::ENTITY_SNEAKING,
    interaction::{
        BlockUseResult, ItemUse, ItemUsePhase, ItemUseResult, UseBlock, UseOnBlock, UseResult,
    },
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use crate::{
    belt_inventory::{count, with_count},
    filtering::{Compound, compound, same_item, settings, settings_mut},
    logistics_network::{self as network, Frequency},
    logistics_stock::{self as stock, Entry, Order},
    processing_recipes::item_id,
};

pub(crate) const LIST: &str = "create:shopping_list";
const LIST_DATA: &str = "create:shopping_list";
const MAX_PURCHASES: usize = 64;
const MAX_DISTANCE: i64 = 128;
const PRICE_PREFIX: &str = "create:shop_price/";
static PRICE_NONCE: AtomicU64 = AtomicU64::new(1);
static PRICE_SESSIONS: LazyLock<Mutex<HashMap<String, PriceSession>>> =
    LazyLock::new(Mutex::default);

struct PriceSession {
    nonce: u64,
    expires: u64,
    position: Pos,
    dimension: String,
    incarnation: u64,
    price: Value,
    amount: i32,
}

fn price_amount(fields: &Compound) -> i32 {
    match fields.get("FilterAmount") {
        Some(Value::Int(n)) => (*n).clamp(1, 100),
        _ => 1,
    }
}

fn price_delta(amount: i32, delta: i32) -> i32 {
    amount.saturating_add(delta).clamp(1, 100)
}

fn show_price(player: &Player<'_>, mut session: PriceSession) {
    let now = moddedmc_api::tick_count();
    session.nonce = PRICE_NONCE.fetch_add(1, Ordering::Relaxed);
    session.expires = now.saturating_add(1200);
    let button = |label: String, op: &str| MenuButton {
        label,
        tooltip: String::new(),
        action: format!("{PRICE_PREFIX}{}/{op}", session.nonce),
    };
    let mut buttons = [-10, -1, 1, 10]
        .into_iter()
        .map(|delta| button(format!("{delta:+}"), &delta.to_string()))
        .collect::<Vec<_>>();
    buttons.push(button("Clear currency".into(), "clear"));
    buttons.push(button("Done".into(), "done"));
    let body = format!(
        "Price per order: {} x {}",
        session.amount,
        item_id(&session.price).unwrap_or("?")
    );
    let mut sessions = PRICE_SESSIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    sessions.retain(|_, s| s.expires > now);
    sessions.insert(player.name().into(), session);
    drop(sessions);
    player.show_menu(&Menu {
        title: "Shop price".into(),
        body,
        buttons,
    });
}

pub(crate) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, op)) = action
        .strip_prefix(PRICE_PREFIX)
        .and_then(|s| s.split_once('/'))
    else {
        return;
    };
    let Ok(nonce) = nonce.parse::<u64>() else {
        return;
    };
    let mut session = {
        let mut sessions = PRICE_SESSIONS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !sessions
            .get(player.name())
            .is_some_and(|s| s.nonce == nonce && s.expires > moddedmc_api::tick_count())
        {
            return;
        }
        let Some(session) = sessions.remove(player.name()) else {
            return;
        };
        session
    };
    let delta = match op {
        "-10" => -10,
        "-1" => -1,
        "1" => 1,
        "10" => 10,
        "clear" => 0,
        "done" => return,
        _ => return,
    };
    let success = player
        .with_entity_context(|world, entity| {
            let position = player.position();
            let distance = [
                position.x - f64::from(session.position.x) - 0.5,
                position.y - f64::from(session.position.y) - 0.5,
                position.z - f64::from(session.position.z) - 0.5,
            ]
            .iter()
            .map(|n| n * n)
            .sum::<f64>();
            if !entity.may_build()
                || distance > 64.
                || world.dimension_id() != Some(session.dimension.as_str())
            {
                return false;
            }
            let Some((before, mut fields)) =
                crate::logistics_table::shop_snapshot(world, session.position)
            else {
                return false;
            };
            if before.incarnation != session.incarnation
                || RequestData::from_fields(&fields).is_none()
                || !owner(&fields).is_some_and(|id| Some(id) == network::player_uuid(entity))
                || fields.get("Filter") != Some(&session.price)
                || price_amount(&fields) != session.amount
            {
                return false;
            }
            if op == "clear" {
                fields.remove("Filter");
            } else {
                session.amount = price_delta(session.amount, delta);
                fields.insert("FilterAmount".into(), Value::Int(session.amount));
            }
            let saved = fastnbt::to_bytes(&fields)
                .is_ok_and(|bytes| world.compare_entity(session.position, &before, &bytes));
            if saved {
                crate::logistics_table::dirty(world, session.position);
            }
            saved
        })
        .unwrap_or(false);
    if success && op != "clear" {
        show_price(player, session);
    } else if !success {
        player.action_bar("Shop price changed or is unavailable");
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct RequestData {
    pub(crate) encoded_request: Order,
    pub(crate) encoded_target_address: String,
    pub(crate) target_offset: IntArray,
    pub(crate) target_dim: String,
    pub(crate) is_valid: bool,
}

fn pos(value: &IntArray) -> Option<Pos> {
    let [x, y, z] = <[i32; 3]>::try_from(&value[..]).ok()?;
    Some(Pos { x, y, z })
}
fn array(pos: Pos) -> IntArray {
    IntArray::new(vec![pos.x, pos.y, pos.z])
}
fn offset(a: Pos, b: Pos, subtract: bool) -> Option<Pos> {
    let combine = |x: i32, y: i32| {
        if subtract {
            x.checked_sub(y)
        } else {
            x.checked_add(y)
        }
    };
    Some(Pos {
        x: combine(a.x, b.x)?,
        y: combine(a.y, b.y)?,
        z: combine(a.z, b.z)?,
    })
}
fn near(delta: Pos) -> bool {
    let parts = [delta.x, delta.y, delta.z].map(i64::from);
    parts.iter().all(|n| n.abs() < MAX_DISTANCE)
        && parts.iter().map(|n| n * n).sum::<i64>() < MAX_DISTANCE * MAX_DISTANCE
}
fn encode<T: Serialize>(data: &T) -> Option<Value> {
    fastnbt::from_bytes(&fastnbt::to_bytes(data).ok()?).ok()
}
fn decode<T: serde::de::DeserializeOwned>(data: &Value) -> Option<T> {
    fastnbt::from_bytes(&fastnbt::to_bytes(data).ok()?).ok()
}
impl RequestData {
    pub(crate) fn new(order: Order, address: String, ticker: Pos, dimension: String) -> Self {
        Self {
            encoded_request: order,
            encoded_target_address: address,
            target_offset: array(ticker),
            target_dim: dimension,
            is_valid: true,
        }
    }
    pub(crate) fn from_fields(fields: &Compound) -> Option<Self> {
        let value: Self = decode(fields.get("RequestData")?)?;
        (!value.encoded_request.ordered_stacks.entries.is_empty()).then_some(value)
    }
    pub(crate) fn place(&mut self, cloth: Pos, dimension: &str) -> bool {
        let Some(delta) = pos(&self.target_offset).and_then(|target| offset(target, cloth, true))
        else {
            self.is_valid = false;
            return false;
        };
        self.target_offset = array(delta);
        self.is_valid = self.target_dim == dimension && near(delta);
        self.is_valid
    }
    pub(crate) fn unplace(&mut self, cloth: Pos) -> bool {
        let Some(target) = pos(&self.target_offset).and_then(|delta| offset(cloth, delta, false))
        else {
            return false;
        };
        self.target_offset = array(target);
        true
    }
    pub(crate) fn ticker(&self, cloth: Pos, dimension: &str) -> Option<Pos> {
        let delta = pos(&self.target_offset)?;
        (self.is_valid && self.target_dim == dimension && near(delta))
            .then(|| offset(cloth, delta, false))
            .flatten()
    }
    pub(crate) fn write_fields(&self, fields: &mut Compound) -> bool {
        let Some(value) = encode(self) else {
            return false;
        };
        fields.insert("RequestData".into(), value);
        true
    }
    pub(crate) fn write_item(&self, item: &mut Value) -> bool {
        let Value::Compound(stack) = item else {
            return false;
        };
        let Value::Compound(components) = stack
            .entry("components".into())
            .or_insert_with(|| Value::Compound(Compound::new()))
        else {
            return false;
        };
        let mut fields = Compound::new();
        fields.insert("id".into(), Value::String("create:table_cloth".into()));
        if !self.write_fields(&mut fields) {
            return false;
        }
        components.insert(
            "minecraft:block_entity_data".into(),
            Value::Compound(fields),
        );
        true
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Purchase {
    position: IntArray,
    count: i32,
}
#[derive(Clone, Serialize, Deserialize)]
struct ShoppingList {
    purchases: Vec<Purchase>,
    shop_owner: IntArray,
    shop_network: IntArray,
    dimension: String,
    address: String,
}
fn uuid(id: Frequency) -> IntArray {
    IntArray::new(id.to_vec())
}
fn owner(fields: &Compound) -> Option<Frequency> {
    stock::uuid_field(fields, "OwnerUUID")
}
fn get_list(stack: &Value) -> Option<ShoppingList> {
    let list: ShoppingList = decode(&Value::Compound(settings(stack, LIST_DATA)?.clone()))?;
    if list.purchases.len() > MAX_PURCHASES
        || list
            .purchases
            .iter()
            .any(|p| p.count <= 0 || pos(&p.position).is_none())
    {
        return None;
    }
    Some(list)
}
fn make_list(list: &ShoppingList) -> Option<Vec<u8>> {
    let mut stack = fastnbt::nbt!({"id":LIST,"count":1i32});
    *settings_mut(&mut stack, LIST_DATA)? = compound(&encode(list)?)?.clone();
    fastnbt::to_bytes(&stack).ok()
}

fn add(entries: &mut Vec<Entry>, item: &Value, amount: i32) -> Option<()> {
    if amount <= 0 || item_id(item).is_none_or(|id| id == "minecraft:air") {
        return None;
    }
    if let Some(entry) = entries
        .iter_mut()
        .find(|e| same_item(&e.item_stack, item, true))
    {
        entry.count = entry.count.checked_add(amount)?;
    } else {
        if entries.len() >= MAX_PURCHASES {
            return None;
        }
        entries.push(Entry {
            item_stack: with_count(item, 1),
            count: amount,
        });
    }
    Some(())
}
fn add_order(entries: &mut Vec<Entry>, order: &Order, multiplier: i32) -> Option<()> {
    for entry in &order.ordered_stacks.entries {
        add(
            entries,
            &entry.item_stack,
            entry.count.checked_mul(multiplier)?,
        )?;
    }
    Some(())
}
fn count_of(entries: &[Entry], item: &Value) -> i32 {
    entries
        .iter()
        .find(|e| same_item(&e.item_stack, item, true))
        .map_or(0, |e| e.count)
}
fn available_orders(stock: &[(Value, i32)], order: &[Entry], reserved: &[Entry]) -> i32 {
    order
        .iter()
        .map(|entry| {
            let n = stock
                .iter()
                .find(|(item, _)| same_item(item, &entry.item_stack, true))
                .map_or(0, |(_, n)| *n);
            n.saturating_sub(count_of(reserved, &entry.item_stack))
                .max(0)
                / entry.count.max(1)
        })
        .min()
        .unwrap_or(0)
}

struct Shop {
    owner: Frequency,
    network: Frequency,
    request: RequestData,
    price: Value,
    amount: i32,
}
fn shop(world: World<'_>, position: Pos, fields: &Compound) -> Option<Shop> {
    let request = RequestData::from_fields(fields)?;
    let ticker = request.ticker(position, world.dimension_id()?)?;
    let network = stock::shop_ticker(world, ticker)?;
    let price = fields.get("Filter")?.clone();
    if item_id(&price).is_none_or(|id| {
        matches!(
            id,
            "minecraft:air"
                | LIST
                | crate::list_filter::ID
                | crate::attribute_filter::ID
                | crate::logistics_package::FILTER
        )
    }) {
        return None;
    }
    let amount = price_amount(fields);
    Some(Shop {
        owner: owner(fields)?,
        network,
        request,
        price,
        amount,
    })
}
fn basket(
    world: World<'_>,
    list: &ShoppingList,
    ignore: Option<Pos>,
) -> Option<(Vec<Entry>, Vec<Entry>)> {
    if world.dimension_id()? != list.dimension {
        return None;
    }
    let mut order = Vec::new();
    let mut cost = Vec::new();
    for purchase in &list.purchases {
        let position = pos(&purchase.position)?;
        if ignore == Some(position) {
            continue;
        }
        let fields = crate::logistics_table::shop_fields(world, position)?;
        let shop = shop(world, position, &fields)?;
        if uuid(shop.owner) != list.shop_owner || uuid(shop.network) != list.shop_network {
            return None;
        }
        add_order(&mut order, &shop.request.encoded_request, purchase.count)?;
        add(
            &mut cost,
            &shop.price,
            shop.amount.checked_mul(purchase.count)?,
        )?;
    }
    Some((order, cost))
}

pub(crate) fn checkout_entries(
    world: World<'_>,
    frequency: Frequency,
    item: &Value,
) -> Option<(Order, Vec<Entry>, String)> {
    if item_id(item) != Some(LIST) || count(item) != 1 {
        return None;
    }
    let list = get_list(item)?;
    if list.purchases.is_empty() || list.shop_network != uuid(frequency) {
        return None;
    }
    let (entries, costs) = basket(world, &list, None)?;
    if entries.is_empty() || costs.is_empty() {
        return None;
    }
    Some((
        Order {
            ordered_stacks: stock::Entries { entries },
            ordered_crafts: Vec::new(),
        },
        costs,
        list.address,
    ))
}

pub(crate) fn use_shop(
    ctx: &mut UseBlock<'_>,
    before: &moddedmc_api::content::EntitySnapshot,
    mut fields: Compound,
) -> BlockUseResult {
    let Some(player) = ctx.player else {
        return BlockUseResult::Fail;
    };
    let held = ctx
        .stack
        .read()
        .and_then(|b| fastnbt::from_bytes::<Value>(&b).ok())
        .filter(|item| count(item) > 0);
    if ctx.sneaking && held.as_ref().and_then(item_id) == Some(LIST) {
        return BlockUseResult::Pass;
    }
    // Keep the managed value editor's sneak gesture, but restrict both
    // price interactions to the released value-box hit region.
    if owner(&fields).is_some_and(|owner| Some(owner) == network::player_uuid(player))
        && crate::logistics_table::targets_price_tag(ctx.world, ctx.position, &fields, ctx.hit)
        && (ctx.sneaking
            || held
                .as_ref()
                .is_some_and(|item| item_id(item) != Some(LIST)))
    {
        if let Some(item) = held {
            if item_id(&item).is_none_or(|id| {
                matches!(
                    id,
                    LIST | crate::list_filter::ID
                        | crate::attribute_filter::ID
                        | crate::logistics_package::FILTER
                        | crate::WRENCH
                )
            }) {
                return BlockUseResult::Pass;
            }
            let amount = price_amount(&fields);
            fields.insert("Filter".into(), with_count(&item, 1));
            fields.insert("FilterAmount".into(), Value::Int(amount));
        } else {
            if let (Some(price), Some(dimension), Some(player)) = (
                fields.get("Filter"),
                ctx.world.dimension_id(),
                player.as_player(),
            ) {
                show_price(
                    &player,
                    PriceSession {
                        nonce: 0,
                        expires: 0,
                        position: ctx.position,
                        dimension: dimension.into(),
                        incarnation: before.incarnation,
                        price: price.clone(),
                        amount: price_amount(&fields),
                    },
                );
            } else {
                ctx.action_bar("Use a currency item to set the shop price");
            }
            return BlockUseResult::Success;
        }
        if fastnbt::to_bytes(&fields)
            .is_ok_and(|b| ctx.world.compare_entity(ctx.position, before, &b))
        {
            crate::logistics_table::dirty(ctx.world, ctx.position);
            ctx.action_bar("Shop price updated");
            return BlockUseResult::Success;
        }
        return BlockUseResult::Fail;
    }
    if held
        .as_ref()
        .is_some_and(|item| item_id(item) != Some(LIST))
    {
        ctx.action_bar("Use an empty hand or Shopping List");
        return BlockUseResult::Success;
    }
    let Some(shop) = shop(ctx.world, ctx.position, &fields) else {
        ctx.action_bar("Stock keeper missing or shop price not set");
        return BlockUseResult::Success;
    };
    let Some(dimension) = ctx.world.dimension_id() else {
        return BlockUseResult::Fail;
    };
    let mut list = held
        .as_ref()
        .and_then(get_list)
        .filter(|list| {
            list.shop_owner == uuid(shop.owner)
                && list.shop_network == uuid(shop.network)
                && list.dimension == dimension
        })
        .unwrap_or_else(|| ShoppingList {
            purchases: Vec::new(),
            shop_owner: uuid(shop.owner),
            shop_network: uuid(shop.network),
            dimension: dimension.into(),
            address: String::new(),
        });
    let Some((reserved, _)) = basket(ctx.world, &list, Some(ctx.position)) else {
        ctx.action_bar("Shopping list contains an unavailable shop");
        return BlockUseResult::Success;
    };
    let mut order = Vec::new();
    if add_order(&mut order, &shop.request.encoded_request, 1).is_none() {
        return BlockUseResult::Fail;
    }
    let max = available_orders(&stock::summary(ctx.world, shop.network), &order, &reserved);
    if max <= 0 {
        ctx.action_bar("Shop out of stock");
        return BlockUseResult::Success;
    }
    if let Some(purchase) = list
        .purchases
        .iter_mut()
        .find(|p| pos(&p.position) == Some(ctx.position))
    {
        purchase.count = purchase.count.saturating_add(1).min(max);
    } else if list.purchases.len() < MAX_PURCHASES {
        list.purchases.push(Purchase {
            position: array(ctx.position),
            count: 1,
        });
    } else {
        return BlockUseResult::Fail;
    }
    list.address = shop.request.encoded_target_address;
    let Some(bytes) = make_list(&list) else {
        return BlockUseResult::Fail;
    };
    let saved = if held.is_some() {
        ctx.stack.write(&bytes)
    } else {
        ctx.give(&bytes)
    };
    if saved {
        ctx.action_bar("Added to shopping list");
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

pub(crate) fn discard(ctx: &mut ItemUse<'_>) -> ItemUseResult {
    if ctx.phase == ItemUsePhase::Start
        && ctx.main_hand
        && ctx.player.is_some_and(|p| p.flags() & ENTITY_SNEAKING != 0)
    {
        ctx.stack.shrink(1);
        ctx.action_bar("Shopping list discarded");
        ItemUseResult::Handled
    } else {
        ItemUseResult::Pass
    }
}
pub(crate) fn discard_on(ctx: &mut UseOnBlock<'_>) -> Option<UseResult> {
    if ctx.item == LIST && ctx.sneaking {
        ctx.stack.shrink(1);
        ctx.action_bar("Shopping list discarded");
        Some(UseResult::Success)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn price_quantity_is_independent_and_bounded() {
        let mut fields = Compound::new();
        assert_eq!(price_amount(&fields), 1);
        fields.insert("FilterAmount".into(), Value::Int(73));
        fields.insert(
            "Filter".into(),
            fastnbt::nbt!({"id":"minecraft:emerald","count":1i32}),
        );
        fields.insert(
            "Filter".into(),
            fastnbt::nbt!({"id":"minecraft:gold_ingot","count":1i32}),
        );
        assert_eq!(price_amount(&fields), 73);
        assert_eq!(price_delta(1, -10), 1);
        assert_eq!(price_delta(98, 10), 100);
        assert_eq!(price_delta(73, -10), 63);
    }
    #[test]
    fn stock_quotient_accounts_for_shared_goods_and_components() {
        let diamond = fastnbt::nbt!({"id":"minecraft:diamond","count":1i32});
        let named = fastnbt::nbt!({"id":"minecraft:diamond","count":1i32,"components":{"minecraft:custom_data":{"special":1i32}}});
        let mut order = Vec::new();
        add(&mut order, &diamond, 2).unwrap();
        add(&mut order, &diamond, 1).unwrap();
        add(&mut order, &named, 1).unwrap();
        let mut reserved = Vec::new();
        add(&mut reserved, &diamond, 4).unwrap();
        assert_eq!(
            available_orders(&[(diamond, 12), (named, 8)], &order, &reserved),
            2
        );
    }
    #[test]
    fn request_relative_target_stays_within_release_distance() {
        let target = Pos {
            x: 120,
            y: 64,
            z: 0,
        };
        let mut request = RequestData::new(
            Order::default(),
            "Depot".into(),
            target,
            "minecraft:overworld".into(),
        );
        assert!(request.place(Pos { x: 0, y: 64, z: 0 }, "minecraft:overworld"));
        assert_eq!(
            request.ticker(Pos { x: 0, y: 64, z: 0 }, "minecraft:overworld"),
            Some(target)
        );
        assert!(
            request
                .ticker(Pos { x: 0, y: 64, z: 0 }, "minecraft:the_nether")
                .is_none()
        );
    }
}
