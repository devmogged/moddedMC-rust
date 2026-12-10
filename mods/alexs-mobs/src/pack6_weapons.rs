//! Pocket Sand and Hemolymph Blaster from Alex's Mobs 1.22.9.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    effects,
    entities::{self, EntitiesExtension, Entity},
    equipment,
    interaction::{
        self, InteractionExtension, ItemUse, ItemUseControl, ItemUseResult, ItemUseStagePhase,
    },
    items::{self, Item},
    mobs,
    player_transactions::{self, SlotEdit},
    projectile_world, stacks, tags,
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

const SAND: &str = "alexsmobs:pocket_sand";
const SAND_DAMAGE: i32 = 220;
const BLOOD_SPRAYER: &str = "alexsmobs:blood_sprayer";
const BLOOD_SPRAYER_DAMAGE: i32 = 100;
const BLOOD_SAC: &str = "alexsmobs:blood_sac";
const BLASTER: &str = "alexsmobs:hemolymph_blaster";
const BLASTER_DAMAGE: i32 = 150;
const SAC: &str = "alexsmobs:hemolymph_sac";
const RAY: &str = "alexsmobs:stink_ray";
const RAY_DAMAGE: i32 = 5;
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
    interaction::require()?.require_extension(InteractionExtension::ItemUseControl)?;
    equipment::require()?.require_living_use_details()?;
    player_transactions::require()?.require_item_use()?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Projectiles)?;
    entities.require_extension(EntitiesExtension::PlayerInventory)?;
    entities.require_extension(EntitiesExtension::PlayerFlight)?;
    player_transactions::require()?.require_equipment()?;
    stacks::require()?.require_damage()?;
    projectile_world::require_journaled_vanilla_launch()?;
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
            model: "minecraft:block/sand",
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
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: RAY,
            display_name: "Stink Ray",
            carrier: "minecraft:paper",
            model: "minecraft:item/crossbow",
        },
        &defaults(RAY_DAMAGE)?,
    )?;
    for id in [
        "alexsmobs:stink_ray_hand",
        "alexsmobs:stink_ray_inventory",
        "alexsmobs:stink_ray_empty_hand",
        "alexsmobs:stink_ray_empty_inventory",
    ] {
        items::require().map_err(missing)?.add_item(
            reg,
            &Item {
                id,
                display_name: "Stink Ray",
                carrier: "minecraft:paper",
                model: "minecraft:item/crossbow",
            },
        )?;
    }
    interaction::require()
        .map_err(missing)?
        .item_use_animation(reg, RAY, u16::MAX)?;
    for id in [BLASTER, BLOOD_SPRAYER] {
        interaction::require()
            .map_err(missing)?
            .item_use_animation(reg, id, u16::MAX)?;
    }
    interaction::require()
        .map_err(missing)?
        .on_item_use_control(reg, use_control)
}

fn use_control(ctx: &mut ItemUse<'_, ItemUseStagePhase>, elapsed: u32) -> ItemUseControl {
    if matches!(
        ctx.item,
        super::pack6f_extras::CARVER | super::pack6f_extras::SHATTERED
    ) {
        return super::carver::use_control(ctx, elapsed);
    }
    if !matches!(ctx.item, BLASTER | BLOOD_SPRAYER) {
        return use_item(ctx, elapsed.min(u32::from(u16::MAX)) as u16).into();
    }
    let (Some(player), Some(before)) = (ctx.player, ctx.stack.read()) else {
        return ItemUseControl::Handled;
    };
    let usable = damage(&before).is_some_and(|d| gun_usable(ctx.item, d));
    match ctx.phase {
        ItemUseStagePhase::Start if usable => {
            ItemUseControl::Start(std::num::NonZeroU32::new(i32::MAX as u32).unwrap())
        }
        ItemUseStagePhase::Start => {
            reload_gun(ctx, player, &before);
            ItemUseControl::Handled
        }
        ItemUseStagePhase::Tick if !usable => {
            if reload_gun(ctx, player, &before) {
                player.player_item_ready(ctx.item, 20);
            }
            ItemUseControl::Stop
        }
        ItemUseStagePhase::Tick => {
            if burst_tick(elapsed) {
                fire_held(ctx, player, &before);
            }
            ItemUseControl::Handled
        }
        _ => ItemUseControl::Handled,
    }
}

fn reload_gun(ctx: &ItemUse<'_, ItemUseStagePhase>, player: Entity<'_>, before: &[u8]) -> bool {
    let (Some(slot), Some(after), Ok(tx)) = (
        hand_slot(player, ctx.main_hand),
        reload(before),
        player_transactions::require(),
    ) else {
        return false;
    };
    let gun = SlotEdit {
        slot,
        expected: before,
        replacement: &after,
    };
    if ctx.creative {
        return tx.compare_item_use(ctx.world, player, &[gun]);
    }
    let Some((slot, expected, replacement)) = find_ammo(player, ctx.item) else {
        return false;
    };
    tx.compare_item_use(
        ctx.world,
        player,
        &[
            gun,
            SlotEdit {
                slot,
                expected: &expected,
                replacement: &replacement,
            },
        ],
    )
}

fn use_item(ctx: &mut ItemUse<'_, ItemUseStagePhase>, elapsed: u16) -> ItemUseResult {
    super::pack6a::finish_fish_oil(ctx);
    super::comb_jelly::finish_jelly(ctx);
    if matches!(
        ctx.item,
        "alexsmobs:emu_egg" | "alexsmobs:cockroach_ootheca"
    ) {
        return throw_animal_egg(ctx);
    }
    if ctx.item == RAY
        && (ctx.phase != ItemUseStagePhase::Start
            || ctx
                .stack
                .read()
                .and_then(|b| damage(&b))
                .is_some_and(ray_usable))
    {
        return ray_use(ctx, elapsed);
    }
    if ctx.item == super::pack6h_lasso::ITEM {
        return super::pack6h_lasso::item_use(ctx, elapsed);
    }
    if ctx.item == super::squid_grapple::ITEM {
        return super::squid_grapple::item_use(ctx, elapsed);
    }
    if ctx.item == super::straddleboard::ITEM {
        return super::straddleboard::item_use(ctx);
    }
    let item = match ctx.item {
        SAND => SAND,
        RAY => RAY,
        _ => return ItemUseResult::Pass,
    };
    if ctx.phase != ItemUseStagePhase::Start {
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

fn ray_usable(damage: i32) -> bool {
    (0..RAY_DAMAGE - 1).contains(&damage)
}
fn ray_speed(ticks: u64) -> Option<f64> {
    if ticks < 10 {
        return None;
    }
    let f = ticks.min(20) as f32 / 20.;
    Some(f64::from(0.2_f32 + (f * f + f * 2.) / 3. * 0.4_f32))
}
fn ray_use(ctx: &mut ItemUse<'_, ItemUseStagePhase>, elapsed: u16) -> ItemUseResult {
    if ctx.phase == ItemUseStagePhase::Start {
        return ItemUseResult::Start(u16::MAX);
    }
    if ctx.phase != ItemUseStagePhase::Release {
        return ItemUseResult::Handled;
    }
    let Some(speed) = ray_speed(u64::from(elapsed)) else {
        return ItemUseResult::Handled;
    };
    let (Some(player), Some(before), Ok(m), Ok(s)) = (
        ctx.player,
        ctx.stack.read(),
        mobs::require(),
        stacks::require(),
    ) else {
        return ItemUseResult::Handled;
    };
    if !damage(&before).is_some_and(ray_usable) {
        return ItemUseResult::Handled;
    }
    let (Some(owner), Some((from, velocity))) =
        (m.uuid(player), launch(player, ctx.main_hand, speed, 10.))
    else {
        return ItemUseResult::Handled;
    };
    if !ctx.creative {
        let Some(worn) = s.damage(&before, 1) else {
            return ItemUseResult::Handled;
        };
        if !ctx.stack.write(&worn) {
            return ItemUseResult::Handled;
        }
    }
    if !super::fart::spawn(ctx.world, owner, from, velocity) {
        if !ctx.creative {
            ctx.stack.write(&before);
        }
        return ItemUseResult::Handled;
    }
    if let (Ok(fx), Some(v)) = (effects::require(), player.view()) {
        fx.emit_game_event(
            ctx.world,
            "minecraft:item_interact_start",
            v.position,
            Some(player.id()),
        );
        fx.play_sound(
            ctx.world,
            v.position,
            "alexsmobs:stink_ray",
            effects::SOUND_PLAYERS,
            1.,
            0.9 + (super::random(10000) as f32 - super::random(10000) as f32) * 0.00002,
        );
    }
    ItemUseResult::Handled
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

// ItemAnimalEgg.java:27–48: native thrown egg, speed 1.5, spread 1,
// creative exemption and the release egg sound.
fn throw_animal_egg(ctx: &mut ItemUse<'_, ItemUseStagePhase>) -> ItemUseResult {
    if ctx.phase != ItemUseStagePhase::Start {
        return ItemUseResult::Handled;
    }
    let (Some(player), Ok(effects)) = (ctx.player, effects::require()) else {
        return ItemUseResult::Handled;
    };
    let (Some(view), Some(eye)) = (player.view(), player.eye_height()) else {
        return ItemUseResult::Handled;
    };
    let mut from = view.position;
    from[1] += eye - 0.1;
    let mut velocity =
        aim(view.yaw, view.pitch).map(|v| (v + gaussian() * f64::from(0.0172275_f32)) * 1.5);
    velocity[0] += view.motion[0];
    velocity[2] += view.motion[2];
    if !view.on_ground {
        velocity[1] += view.motion[1];
    }
    let ootheca = ctx.item == super::dispenser::OOTHECA;
    if ootheca {
        let owner = mobs::require().ok().and_then(|mobs| mobs.uuid(player));
        if !super::dispenser::throw_ootheca(ctx.world, from, velocity, owner) {
            return ItemUseResult::Handled;
        }
    } else {
        let Ok(marker) = fastnbt::to_bytes(&Nbt::from([(
            "Item".into(),
            Value::String(ctx.item.into()),
        )])) else {
            return ItemUseResult::Handled;
        };
        let Ok(launch) = projectile_world::require_journaled_vanilla_launch() else {
            return ItemUseResult::Handled;
        };
        if !launch.consume_hand(
            ctx.world,
            player,
            &mut ctx.stack,
            1,
            &projectile_world::VanillaSpawn {
                kind: "minecraft:egg",
                position: from,
                velocity,
                data: Some((super::pack3_emu::ANIMAL_EGG, &marker)),
            },
        ) {
            return ItemUseResult::Handled;
        }
    }
    effects.emit_game_event(
        ctx.world,
        "minecraft:item_interact_start",
        view.position,
        Some(player.id()),
    );
    effects.play_sound(
        ctx.world,
        view.position,
        "minecraft:entity.egg.throw",
        effects::SOUND_PLAYERS,
        0.5,
        0.4 / (0.8 + super::random(10000) as f32 * 0.00004),
    );
    if ootheca && !ctx.creative {
        ctx.stack.shrink(1);
    }
    ItemUseResult::Handled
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
    let dominant = equipment::require()
        .ok()?
        .living_use_details(player)?
        .left_dominant;
    let rot =
        f64::from(view.head_yaw + if main_hand != dominant { 60. } else { -60. }).to_radians();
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
        } else if item == RAY {
            id == super::skunk_spray::BOTTLE
        } else if item == BLOOD_SPRAYER {
            id == BLOOD_SAC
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

// ItemBloodSprayer.java:38–55: reload before the final durability point.
fn blood_usable(damage: i32) -> bool {
    (0..BLOOD_SPRAYER_DAMAGE - 1).contains(&damage)
}

fn gun_usable(item: &str, damage: i32) -> bool {
    if item == BLOOD_SPRAYER {
        blood_usable(damage)
    } else {
        blaster_usable(damage)
    }
}

// Java starts from Integer.MAX_VALUE and fires on even remaining ticks.
fn burst_tick(elapsed: u32) -> bool {
    elapsed != 0 && elapsed.is_multiple_of(2)
}

fn fire_held(ctx: &mut ItemUse<'_, ItemUseStagePhase>, player: Entity<'_>, before: &[u8]) {
    let (Ok(m), Ok(stacks)) = (mobs::require(), stacks::require()) else {
        return;
    };
    let blood = ctx.item == BLOOD_SPRAYER;
    let (Some(owner), Some((from, velocity))) = (
        m.uuid(player),
        launch(player, ctx.main_hand, 1., if blood { 10. } else { 3. }),
    ) else {
        return;
    };
    if !ctx.creative {
        let Some(after) = stacks.damage(before, 1) else {
            return;
        };
        if !ctx.stack.write(&after) {
            return;
        }
    }
    let spawned = if blood {
        super::hemolymph::spawn_blood(ctx.world, owner, from, velocity)
    } else {
        super::hemolymph::spawn(ctx.world, owner, from, velocity)
    };
    if !spawned {
        if !ctx.creative {
            ctx.stack.write(before);
        }
        return;
    }
    if let (Ok(fx), Some(v)) = (effects::require(), player.view()) {
        fx.emit_game_event(
            ctx.world,
            "minecraft:item_interact_start",
            v.position,
            Some(player.id()),
        );
        fx.play_sound(
            ctx.world,
            v.position,
            "minecraft:block.lava.pop",
            effects::SOUND_PLAYERS,
            1.,
            (if blood { 1.2 } else { 0.5 })
                + (super::random(10000) as f32 - super::random(10000) as f32) * 0.00002,
        );
    }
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
    if req.item == RAY {
        reload_ray(world, player, req);
        return;
    }
    let (Ok(m), Ok(tx), Ok(stacks), Some((from, velocity))) = (
        mobs::require(),
        player_transactions::require(),
        stacks::require(),
        launch(player, req.main_hand, f64::from(1.2_f32), 11.),
    ) else {
        return;
    };
    let _ = m.award_stat(player, "minecraft:used", SAND, 1);
    let creative = m.game_mode(player) == Some(1);
    let mut edits = Vec::new();
    let ammo = if creative {
        None
    } else {
        let Some(ammo) = find_ammo(player, SAND) else {
            return;
        };
        Some(ammo)
    };
    let worn = if creative {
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
    let spawned = super::guster::spawn_shot(world, player, req.owner, from, velocity, 0);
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
            "minecraft:block.sand.break",
            effects::SOUND_PLAYERS,
            0.5,
            1.2 + super::random(10000) as f32 * 0.00004,
        );
    }
}

fn reload_ray(world: World<'_>, player: Entity<'_>, req: &Request) {
    if damage(&req.stack).is_none_or(ray_usable) {
        return;
    }
    let (Ok(m), Ok(tx), Some(restored)) = (
        mobs::require(),
        player_transactions::require(),
        reload(&req.stack),
    ) else {
        return;
    };
    let creative = m.game_mode(player) == Some(1);
    let ammo = if creative {
        None
    } else {
        let Some(ammo) = find_ammo(player, RAY) else {
            return;
        };
        Some(ammo)
    };
    let mut edits = vec![SlotEdit {
        slot: req.slot,
        expected: &req.stack,
        replacement: &restored,
    }];
    if let Some((slot, before, after)) = &ammo {
        edits.push(SlotEdit {
            slot: *slot,
            expected: before,
            replacement: after,
        });
    }
    if !tx.compare_equipped(world, player, &edits, None) {
        return;
    }
    if let Some(bottle) = super::skunk_spray::stack("minecraft:glass_bottle") {
        let given = player_transactions::require_atomic_give()
            .is_ok_and(|g| g.give(world, player, &bottle));
        if !given && let (Ok(s), Some(v)) = (stacks::require(), player.view()) {
            s.spawn(world, v.position, [0., 0.04, 0.], &bottle);
        }
    }
}

pub(super) fn tick(world: World<'_>) {
    let Some(requests) = PENDING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&world.id())
    else {
        return;
    };
    if requests.is_empty() {
        return;
    }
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
    fn both_firearms_shoot_every_other_held_tick_until_empty() {
        assert!(!burst_tick(0));
        assert!(!burst_tick(1));
        assert!(burst_tick(2));
        assert!(!burst_tick(3));
        assert!(burst_tick(65_536));
        assert!(gun_usable(BLOOD_SPRAYER, 98));
        assert!(!gun_usable(BLOOD_SPRAYER, 99));
        assert!(gun_usable(BLASTER, 148));
        assert!(!gun_usable(BLASTER, 149));
    }
    #[test]
    fn stink_ray_charge_and_capacity() {
        assert!(ray_usable(0));
        assert!(ray_usable(3));
        assert!(!ray_usable(4));
        assert_eq!(ray_speed(9), None);
        assert!((ray_speed(10).unwrap() - 0.36666667).abs() < 1e-7);
        assert!((ray_speed(20).unwrap() - 0.6).abs() < 1e-7);
        assert_eq!(ray_speed(200), ray_speed(20));
        let recipe: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/recipe/stink_ray.json"
        ))
        .unwrap();
        assert_eq!(recipe["result"]["id"], RAY);
        assert_eq!(
            recipe["key"]["S"]["item"],
            super::super::skunk_spray::BOTTLE
        );
    }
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
        // ItemBloodSprayer.java:38–55,61–71: the last point is reserved for reload.
        assert!(blood_usable(0));
        assert!(blood_usable(98));
        assert!(!blood_usable(99));
        assert!(!blood_usable(100));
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
