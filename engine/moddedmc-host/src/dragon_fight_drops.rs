use std::sync::{Arc, Mutex};

use moddedmc_api::abi::{self, Reg, Str, code};
use pumpkin_core::{
    entity::{Entity, item::ItemEntity},
    plugin::api::events::entity::item_spawn::ItemSpawnEvent,
};
use pumpkin_data::{entity::EntityType, item::Item, item_stack::ItemStack};

/// Vanilla `EnderDragon.tickDeath` length in ticks.
const DEATH_TIMER_MAX: i32 = 200;

pub static TABLE: abi::DragonFightDropsV1 = abi::DragonFightDropsV1 {
    size: size_of::<abi::DragonFightDropsV1>(),
    add,
};

pub struct DropRule {
    tick: u8,
    previously_killed: bool,
    item: String,
}

static DROPS: Mutex<Vec<DropRule>> = Mutex::new(Vec::new());

unsafe extern "C" fn add(reg: Reg, tick: u8, previously_killed: bool, item: Str) -> i32 {
    if tick == 0 || i32::from(tick) > DEATH_TIMER_MAX || item.len == 0 || item.len > 256 {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registration and id are borrowed for this call.
    let (staging, bytes) = unsafe { (crate::native::staging(reg), item.bytes()) };
    let Ok(item) = std::str::from_utf8(bytes) else {
        return code::INVALID_DEFINITION;
    };
    if !crate::valid_resource_id(item) || !crate::content::known_item(staging, item) {
        return code::INVALID_DEFINITION;
    }
    staging.dragon_drops.push(DropRule {
        tick,
        previously_killed,
        item: item.to_owned(),
    });
    code::OK
}

pub fn commit(rules: Vec<DropRule>) {
    crate::lock(&DROPS).extend(rules);
}

pub fn death_tick(dragon: &Entity, tick: u8) {
    let world = dragon.world.load_full();
    let Some(fight) = &world.dragon_fight else {
        return;
    };
    let items = {
        let rules = crate::lock(&DROPS);
        if !rules.iter().any(|rule| rule.tick == tick) {
            return;
        }
        let fight = crate::lock(fight);
        if fight.dragon_uuid != Some(dragon.entity_uuid) {
            return;
        }
        rules
            .iter()
            .filter(|rule| {
                rule.tick == tick && rule.previously_killed == fight.has_previously_killed_dragon()
            })
            .filter_map(|rule| Item::from_registry_key(&rule.item))
            .collect::<Vec<_>>()
    };
    let pos = dragon.pos.load();
    for item in items {
        let entity = Entity::new(world.clone(), pos, &EntityType::ITEM);
        if let Some(server) = world.server.upgrade() {
            let event = ItemSpawnEvent::new(entity.entity_id, pos, item.registry_key.to_string());
            if server
                .plugin_manager
                .fire_blocking(&server, event)
                .cancelled
            {
                continue;
            }
        }
        let drop = ItemEntity::new(entity, ItemStack::new(1, item));
        drop.set_pickup_delay(0);
        let _ = world.spawn_entity(Arc::new(drop));
    }
}
