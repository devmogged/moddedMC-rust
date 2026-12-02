//! Pocket Sand and Hemolymph Blaster from Alex's Mobs 1.22.9.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    effects,
    entities::{self, EntitiesExtension, Entity},
    interaction::{self, InteractionExtension, ItemUse, ItemUsePhase, ItemUseResult},
    items::{self, Item},
    mobs,
    player_transactions::{self, SlotEdit},
    stacks, tags,
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

const SAND: &str = "alexsmobs:pocket_sand";
const SAND_DAMAGE: i32 = 220;
const BLOOD_SPRAYER: &str = "alexsmobs:blood_sprayer";
const BLOOD_SPRAYER_DAMAGE: i32 = 100;
const BLASTER: &str = "alexsmobs:hemolymph_blaster";
const BLASTER_DAMAGE: i32 = 150;
const SAC: &str = "alexsmobs:hemolymph_sac";
type Nbt = HashMap<String, Value>;

struct Request {
    owner: [u8; 16],
    slot: u32,
    main_hand: bool,
    item: &'static str,
    stack: Vec<u8>,
}
static PENDING: LazyLock<Mutex<HashMap<usize, Vec<Request>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn require() -> Result<(), InterfaceUnavailable> {
    interaction::require()?.require_extension(InteractionExtension::ItemUse)?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::PlayerInventory)?;
    entities.require_extension(EntitiesExtension::PlayerFlight)?;
    player_transactions::require()?.require_equipment()?;
    stacks::require()?.require_damage()?;
    tags::require()?;
    Ok(())
}

fn defaults(max_damage: i32) -> Result<Vec<u8>, RegistrationError> {
    fastnbt::to_bytes(&Nbt::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        (
            "components".into(),
            Value::Compound(Nbt::from([
                ("minecraft:max_stack_size".into(), Value::Int(1)),
                ("minecraft:max_damage".into(), Value::Int(max_damage)),
                ("minecraft:damage".into(), Value::Int(0)),
            ])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: SAND,
            display_name: "Pocket Sand",
            carrier: "minecraft:paper",
            model: "minecraft:item/sand",
        },
        &defaults(SAND_DAMAGE)?,
    )?;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: BLASTER,
            display_name: "Hemolymph Blaster",
            carrier: "minecraft:paper",
            model: "minecraft:item/crossbow",
        },
        &defaults(BLASTER_DAMAGE)?,
    )?;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: BLOOD_SPRAYER,
            display_name: "Blood Sprayer",
            carrier: "minecraft:paper",
            model: "minecraft:item/crossbow",
        },
        &defaults(BLOOD_SPRAYER_DAMAGE)?,
    )?;
    interaction::require()
        .map_err(missing)?
        .on_item_use(reg, use_item)
}

fn use_item(ctx: &mut ItemUse<'_>) -> ItemUseResult {
    if ctx.item == super::pack6h_lasso::ITEM {
        return super::pack6h_lasso::item_use(ctx);
    }
    if ctx.item == super::squid_grapple::ITEM {
        return super::squid_grapple::item_use(ctx);
    }
    if ctx.item == super::straddleboard::ITEM {
        return super::straddleboard::item_use(ctx);
    }
    let item = match ctx.item {
        SAND => SAND,
        BLASTER => BLASTER,
        _ => return ItemUseResult::Pass,
    };
    if ctx.phase != ItemUsePhase::Start {
        return ItemUseResult::Handled;
    }
    let (Some(player), Ok(m), Some(stack)) = (ctx.player, mobs::require(), ctx.stack.read()) else {
        return ItemUseResult::Handled;
    };
    let (Some(owner), Some(slot)) = (m.uuid(player), hand_slot(player, ctx.main_hand)) else {
        return ItemUseResult::Handled;
    };
    // Inventory CAS cannot edit either hand inside the timed-use callback.
    // Resolve and debit the complete inventory on the next serial world tick.
    let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    let requests = pending.entry(ctx.world.id()).or_default();
    if !requests.iter().any(|r| r.owner == owner) {
        requests.push(Request {
            owner,
            slot,
            main_hand: ctx.main_hand,
            item,
            stack,
        });
    }
    ItemUseResult::Handled
}

fn hand_slot(player: Entity<'_>, main: bool) -> Option<u32> {
    if main {
        player.player_selected_slot()
    } else {
        Some(40)
    }
}

fn shrink_one(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut nbt: Nbt = fastnbt::from_bytes(bytes).ok()?;
    let Value::Int(count) = nbt.get_mut("count")? else {
        return None;
    };
    match *count {
        1 => Some(Vec::new()),
        2.. => {
            *count -= 1;
            fastnbt::to_bytes(&nbt).ok()
        }
        _ => None,
    }
}

fn aim(yaw: f32, pitch: f32) -> [f64; 3] {
    let (yaw, pitch) = (f64::from(yaw).to_radians(), f64::from(pitch).to_radians());
    [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ]
}

fn gaussian() -> f64 {
    let unit = || (super::random(1 << 24) as f64 + 1.) / ((1 << 24) as f64 + 1.);
    (-2. * unit().ln()).sqrt() * (std::f64::consts::TAU * unit()).cos()
}

fn launch(
    player: Entity<'_>,
    main_hand: bool,
    speed: f64,
    spread: f64,
) -> Option<([f64; 3], [f64; 3])> {
    let view = player.view()?;
    let body = player.body()?;
    let width = body.max[0] - body.min[0];
    // shortcut: the SDK has no dominant-arm query; assume the vanilla default right arm.
    let rot = f64::from(view.head_yaw + if main_hand { 60. } else { -60. }).to_radians();
    let from = [
        view.position[0] - width * 0.5 * rot.sin(),
        view.position[1] + player.eye_height()? - f64::from(0.2_f32),
        view.position[2] + width * 0.5 * rot.cos(),
    ];
    let velocity = aim(view.yaw, view.pitch)
        .map(|x| (x + gaussian() * f64::from(0.0075_f32) * spread) * speed);
    Some((from, velocity))
}

fn find_ammo(player: Entity<'_>, item: &str) -> Option<(u32, Vec<u8>, Vec<u8>)> {
    let tags = tags::require().ok()?;
    (0..=40).find_map(|slot| {
        let id = player.player_inventory_item(slot)?;
        if !(if item == SAND {
            tags.contains("item", "minecraft:sand", &id)
        } else {
            id == SAC
        }) {
            return None;
        }
        let before = player.player_inventory_stack(slot)?;
        let after = shrink_one(&before)?;
        Some((slot, before, after))
    })
}

fn damage(bytes: &[u8]) -> Option<i32> {
    let nbt: Nbt = fastnbt::from_bytes(bytes).ok()?;
    match nbt.get("components") {
        Some(Value::Compound(components)) => match components.get("minecraft:damage") {
            Some(Value::Int(n)) => Some(*n),
            None => Some(0),
            _ => None,
        },
        None => Some(0),
        _ => None,
    }
}

fn blaster_usable(damage: i32) -> bool {
    (0..BLASTER_DAMAGE - 1).contains(&damage)
}

fn reload(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut nbt: Nbt = fastnbt::from_bytes(bytes).ok()?;
    let Value::Compound(components) = nbt.get_mut("components")? else {
        return None;
    };
    components.insert("minecraft:damage".into(), Value::Int(0));
    fastnbt::to_bytes(&nbt).ok()
}

fn execute(world: World<'_>, player: Entity<'_>, req: &Request) {
    if hand_slot(player, req.main_hand) != Some(req.slot)
        || player.player_inventory_stack(req.slot).as_deref() != Some(&req.stack)
        || !player.player_item_ready(req.item, 0)
        || player.flags() & entities::ENTITY_ALIVE == 0
    {
        return;
    }
    let sand = req.item == SAND;
    let (Ok(m), Ok(tx), Ok(stacks), Some((from, velocity))) = (
        mobs::require(),
        player_transactions::require(),
        stacks::require(),
        launch(
            player,
            req.main_hand,
            if sand { 1.2_f32 as f64 } else { 1. },
            if sand { 11. } else { 3. },
        ),
    ) else {
        return;
    };
    let creative = m.game_mode(player) == Some(1);
    let reload_needed = if sand {
        false
    } else {
        let Some(damage) = damage(&req.stack) else {
            return;
        };
        !blaster_usable(damage)
    };
    let mut edits = Vec::new();
    let ammo = if creative || (!sand && !reload_needed) {
        None
    } else {
        let Some(ammo) = find_ammo(player, req.item) else {
            return;
        };
        Some(ammo)
    };
    let worn = if reload_needed {
        let Some(restored) = reload(&req.stack) else {
            return;
        };
        restored
    } else if creative {
        req.stack.clone()
    } else {
        let Some(worn) = stacks.damage(&req.stack, 1) else {
            return;
        };
        worn
    };
    if let Some((slot, before, after)) = &ammo {
        edits.push(SlotEdit {
            slot: *slot,
            expected: before,
            replacement: after,
        });
    }
    edits.push(SlotEdit {
        slot: req.slot,
        expected: &req.stack,
        replacement: &worn,
    });
    if !tx.compare_equipped(world, player, &edits, None) {
        return;
    }
    if reload_needed {
        player.player_item_ready(BLASTER, 20);
        return;
    }
    let spawned = if sand {
        super::guster::spawn_shot(world, player, req.owner, from, velocity, 0)
    } else {
        super::hemolymph::spawn(world, req.owner, from, velocity)
    };
    if !spawned {
        let undo: Vec<_> = edits
            .iter()
            .map(|e| SlotEdit {
                slot: e.slot,
                expected: e.replacement,
                replacement: e.expected,
            })
            .collect();
        tx.compare_equipped(world, player, &undo, None);
        return;
    }
    // shortcut: timed-use ABI only sends start/finish/release and compares
    // the original held components on release. Until it exposes native use
    // ticks, fire one shot per use rather than risking shots after release.
    player.player_item_ready(req.item, 2);
    if let (Ok(fx), Some(v)) = (effects::require(), player.view()) {
        fx.emit_game_event(
            world,
            "minecraft:item_interact_start",
            v.position,
            Some(player.id()),
        );
        fx.play_sound(
            world,
            v.position,
            if sand {
                "minecraft:block.sand.break"
            } else {
                "minecraft:block.lava.pop"
            },
            effects::SOUND_PLAYERS,
            if sand { 0.5 } else { 1. },
            if sand {
                1.2 + super::random(10000) as f32 * 0.00004
            } else {
                0.5 + (super::random(10000) as f32 - super::random(10000) as f32) * 0.00002
            },
        );
    }
}

pub(super) fn tick(world: World<'_>) {
    let requests = PENDING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&world.id())
        .unwrap_or_default();
    let (Ok(m), Ok(es)) = (mobs::require(), entities::require()) else {
        return;
    };
    for req in requests {
        if let Some(id) = m.by_uuid(world, &req.owner) {
            es.with_entity(world, id, |player| execute(world, player, &req));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pocket_sand_debits_one_and_uses_release_durability() {
        let stack = fastnbt::to_bytes(&Nbt::from([
            ("id".into(), Value::String("minecraft:sand".into())),
            ("count".into(), Value::Int(2)),
        ]))
        .unwrap();
        let one = shrink_one(&stack).unwrap();
        assert_eq!(
            fastnbt::from_bytes::<Nbt>(&one).unwrap()["count"],
            Value::Int(1)
        );
        assert!(shrink_one(&one).unwrap().is_empty());
        let nbt = fastnbt::from_bytes::<Nbt>(&defaults(SAND_DAMAGE).unwrap()).unwrap();
        let Value::Compound(components) = &nbt["components"] else {
            panic!("missing components")
        };
        assert_eq!(components["minecraft:max_damage"], Value::Int(220));
        assert_eq!(aim(0., 0.), [0., 0., 1.]);
    }
    #[test]
    fn blood_sprayer_has_release_durability_and_resolves_blaster_ingredient() {
        let nbt = fastnbt::from_bytes::<Nbt>(&defaults(BLOOD_SPRAYER_DAMAGE).unwrap()).unwrap();
        let Value::Compound(components) = &nbt["components"] else {
            panic!("missing components");
        };
        assert_eq!(components["minecraft:max_damage"], Value::Int(100));
        assert_eq!(components["minecraft:max_stack_size"], Value::Int(1));
        let sprayer: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/recipe/blood_sprayer.json"
        ))
        .unwrap();
        let blaster: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/recipe/hemolymph_blaster.json"
        ))
        .unwrap();
        assert_eq!(sprayer["result"]["id"], BLOOD_SPRAYER);
        assert_eq!(blaster["key"]["B"]["item"], BLOOD_SPRAYER);
    }
    #[test]
    fn hemolymph_blaster_reloads_before_breaking() {
        assert!(blaster_usable(0));
        assert!(blaster_usable(148));
        assert!(!blaster_usable(149));
        assert!(!blaster_usable(150));
        let mut stack: Nbt = fastnbt::from_bytes(&defaults(BLASTER_DAMAGE).unwrap()).unwrap();
        let Value::Compound(components) = stack.get_mut("components").unwrap() else {
            panic!("missing components")
        };
        components.insert("minecraft:damage".into(), Value::Int(149));
        let restored = reload(&fastnbt::to_bytes(&stack).unwrap()).unwrap();
        assert_eq!(damage(&restored), Some(0));
        let nbt: Nbt = fastnbt::from_bytes(&restored).unwrap();
        let Value::Compound(components) = &nbt["components"] else {
            panic!("missing components")
        };
        assert_eq!(components["minecraft:max_damage"], Value::Int(150));
    }
}
