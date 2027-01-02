//! Raccoon food washing, container raids and begging.
use super::{
    pack2::RACCOON,
    pack2_items::{self as items, Held},
    random,
};
use moddedmc_api::{
    Pos, containers,
    content::{self, World},
    entities::{self, Entity},
    interaction::{UseMob, UseResult},
    mob_ai, mobs, stacks,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

static RAIDABLE_STATE_CACHE: LazyLock<Mutex<HashMap<u32, bool>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

thread_local! {
    static CHEST_SCAN_BUFS: RefCell<(Vec<Pos>, Vec<u32>)> = const { RefCell::new((Vec::new(), Vec::new())) };
}

fn is_raidable_state(api: content::Content, state: u32) -> bool {
    if state == content::UNLOADED_STATE {
        return false;
    }
    if let Some(&cached) = RAIDABLE_STATE_CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&state)
    {
        return cached;
    }
    let matched = api.describe_state(state).is_some_and(|s| {
        matches!(
            s.split('[').next().unwrap_or(&s),
            "minecraft:chest" | "minecraft:trapped_chest" | "minecraft:barrel"
        )
    });
    let mut cache = RAIDABLE_STATE_CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if cache.len() >= 4096 {
        cache.clear();
    }
    cache.insert(state, matched);
    matched
}

const MERCHANT_RAID: &str = "alexsmobs:raccoon_merchant_raid";
const COMMAND: &str = "alexsmobs:raccoon_command";
const PICKUP_COOLDOWN: &str = "alexsmobs:raccoon_pickup_until";
const CARPET: &str = "alexsmobs:raccoon_carpet";

fn command(mob: Entity<'_>) -> u8 {
    mob.opaque_data(COMMAND)
        .and_then(|bytes| bytes.first().copied())
        .filter(|command| *command < 3)
        .unwrap_or(0)
}

fn sitting(mob: Entity<'_>) -> bool {
    mob.opaque_data(COMMAND)
        .and_then(|bytes| bytes.get(1).copied())
        .map_or_else(|| command(mob) == 2, |sitting| sitting != 0)
}

pub(super) fn wake(mob: Entity<'_>) {
    if sitting(mob) {
        mob.set_opaque_data(COMMAND, &[command(mob), 0]);
        if let (Some(owner), Ok(mobs)) = (Held::load(mob).owner, mobs::require()) {
            mobs.update_native_pet(mob, owner, false);
        }
    }
}

fn drop_carpet(world: World<'_>, mob: Entity<'_>) {
    super::pack3_pouch::change_animal_carpet(world, mob, CARPET, "");
}

fn pickup_ready(world: World<'_>, mob: Entity<'_>) -> bool {
    let until = mob
        .opaque_data(PICKUP_COOLDOWN)
        .and_then(|bytes| bytes.try_into().ok())
        .map(i64::from_le_bytes)
        .unwrap_or(0);
    world.game_time().unwrap_or(0) >= until
}

fn direct_meal_cost(health: Option<(f32, f32)>, creative: bool) -> Option<u32> {
    let (current, max) = health?;
    // EntityRaccoon.mobInteract shrinks once explicitly and again via usePlayerItem.
    // Both skip Creative. The hand's saturating shrink also accepts a single item.
    (current < max).then_some(if creative { 0 } else { 2 })
}

pub(super) fn interact(click: &mut UseMob<'_>) -> UseResult {
    let bond = super::blue_jay::interact_raccoon(click);
    if bond != UseResult::Pass {
        return bond;
    }
    let (Some(mob), Some(player), Ok(mobs)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let stack = click.stack.read();
    let id = stack.as_deref().and_then(items::item).unwrap_or_default();
    // Animal.mobInteract runs before the tamed raccoon's hand and owner actions.
    let breeding_food = items::tagged(crate::release_diets::food::RACCOON, &id);
    let fed = breeding_food && mobs.feed_breeding(mob, player, &mut click.stack);
    let mut state = Held::load(mob);
    let Some(owner) = state.owner else {
        return if fed {
            UseResult::Success
        } else {
            UseResult::Pass
        };
    };
    if !state.stack.is_empty() {
        let (Some(view), Ok(stacks), Some(now)) =
            (mob.view(), stacks::require(), click.world.game_time())
        else {
            return UseResult::Fail;
        };
        let original = state.clone();
        state.clear();
        state.perch = None;
        state.animation = 0;
        state.timer = 0;
        if !state.save(mob) {
            return UseResult::Fail;
        }
        if stacks
            .spawn(click.world, view.position, [0., 0.1, 0.], &original.stack)
            .is_none()
        {
            original.save(mob);
            return UseResult::Fail;
        }
        mob.set_opaque_data(PICKUP_COOLDOWN, &now.saturating_add(60).to_le_bytes());
        items::sync_hand(mob, &[]);
        return UseResult::Success;
    }
    let is_owner = mobs.uuid(player) == Some(owner);
    if is_owner {
        let carpet = id.starts_with("minecraft:") && items::tagged("minecraft:wool_carpets", &id);
        let remove = (id == "minecraft:shears" || items::tagged("c:tools/shear", &id))
            && mob
                .opaque_data(CARPET)
                .is_some_and(|bytes| !bytes.is_empty());
        if carpet || remove {
            if !super::pack3_pouch::change_animal_carpet(
                click.world,
                mob,
                CARPET,
                if carpet { &id } else { "" },
            ) {
                return UseResult::Pass;
            }
            if let Some(view) = mob.view() {
                click.world.emit_game_event(
                    "minecraft:entity_interact",
                    view.position,
                    Some(mob.id()),
                );
            }
            let sound = if carpet {
                click.stack.shrink(1);
                "minecraft:entity.llama.swag"
            } else {
                "minecraft:entity.sheep.shear"
            };
            super::desert::mob_sound(click.world, mob, sound, 1.);
            return UseResult::Success;
        }
    }
    if breeding_food {
        return if fed {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }
    if stack.as_deref().is_some_and(food) {
        if let Some(cost) = direct_meal_cost(mobs.health(mob), click.creative) {
            state.stack = stack.unwrap_or_default();
            on_eat(click.world, mob, mobs);
            items::finish_food(click.world, mob, &mut state);
            if cost != 0 {
                click.stack.shrink(cost);
            }
            return UseResult::Success;
        }
        return UseResult::Pass;
    }
    if !is_owner || click.sneaking || id == "minecraft:name_tag" {
        return UseResult::Pass;
    }
    let next = (command(mob) + 1) % 3;
    if !mob.set_opaque_data(COMMAND, &[next, u8::from(next == 2)]) {
        return UseResult::Fail;
    }
    mobs.update_native_pet(mob, owner, next == 2);
    if let Some(player) = player.as_player() {
        player.action_bar(["Wandering", "Following", "Sitting"][usize::from(next)]);
    }
    UseResult::Success
}

#[derive(Default, serde::Deserialize, serde::Serialize)]
struct MerchantRaid {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    target: Option<[u8; 16]>,
    next_search: i64,
    next_theft: i64,
    flee_until: i64,
}

fn merchant_raid(world: World<'_>, mob: Entity<'_>, state: &mut Held, before: &Held) -> bool {
    let (Ok(mobs), Ok(ai), Ok(entities), Ok(offers), Some(now), Some(view)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        mobs::require_merchant_offers(),
        world.game_time(),
        mob.view(),
    ) else {
        return false;
    };
    let mut raid = mob
        .data(MERCHANT_RAID)
        .and_then(|bytes| fastnbt::from_bytes::<MerchantRaid>(&bytes).ok())
        .unwrap_or_default();
    if now < raid.flee_until {
        if !ai.navigating(mob)
            && let Some(destination) = ai.sample_land_pos(mob, 16, 7, None)
        {
            ai.walk_to(mob, destination, 1.3);
        }
        return true;
    }
    if !state.stack.is_empty() || now < raid.next_theft {
        return false;
    }
    let golem_nearby = || {
        items::nearest_mob(world, mob, 25., |golem| {
            golem.registry_id() == "minecraft:iron_golem" && golem.is_attackable() == Some(true)
        })
        .is_some()
    };
    if raid.target.is_none() {
        if now < raid.next_search {
            return false;
        }
        raid.next_search = now.saturating_add(150);
        if !golem_nearby() {
            raid.target = items::nearest_mob(world, mob, 20., |merchant| {
                matches!(
                    merchant.registry_id(),
                    "minecraft:villager" | "minecraft:wandering_trader"
                ) && merchant.is_attackable() == Some(true)
                    && mobs.health(merchant).is_some_and(|(health, _)| health > 2.)
                    && offers.count(merchant) > 0
            })
            .and_then(|(id, _)| {
                entities
                    .with_entity(world, id, |merchant| mobs.uuid(merchant))
                    .flatten()
            });
        }
    }
    let active = if let Some(id) = raid
        .target
        .as_ref()
        .and_then(|uuid| mobs.by_uuid(world, uuid))
    {
        let checking_golems = now % 30 == 0 && random(2) == 0;
        !(checking_golems && golem_nearby())
            && entities
                .with_entity(world, id, |merchant| {
                    let Some(destination) = merchant.view().map(|view| view.position) else {
                        return false;
                    };
                    if merchant.is_attackable() != Some(true)
                        || mobs.health(merchant).is_none_or(|(health, _)| health <= 2.)
                    {
                        return false;
                    }
                    ai.look_at(mob, destination);
                    if items::distance(view.position, destination) >= 1.7 {
                        ai.walk_to(mob, destination, 1.);
                        return true;
                    }
                    let count = offers.count(merchant);
                    if count == 0 {
                        return false;
                    }
                    let index = if count == 1 {
                        0
                    } else {
                        random((count - 1) as u64) as usize
                    };
                    if offers.accept_use(merchant, index, |cost, result| {
                        let selected =
                            if items::item(result).as_deref() == Some("minecraft:emerald") {
                                cost
                            } else {
                                result
                            };
                        let Some(mut stack) = fastnbt::from_bytes::<super::MobNbt>(selected).ok()
                        else {
                            return false;
                        };
                        stack.insert("count".into(), fastnbt::Value::Int(1));
                        let Ok(stack) = fastnbt::to_bytes(&stack) else {
                            return false;
                        };
                        if Held::load_uncached(mob) != *before {
                            return false;
                        }
                        let mut held = state.clone();
                        held.stack = stack;
                        held.thrower = None;
                        held.ticks = 0;
                        held.timer = 120 + random(60) as i32;
                        held.perch = None;
                        if !held.save(mob) {
                            return false;
                        }
                        *state = held;
                        true
                    }) {
                        items::sync_hand(mob, &state.stack);
                        raid.flee_until = now.saturating_add(60 + random(60) as i64);
                        raid.next_theft = now.saturating_add(24000 + random(48000) as i64);
                        ai.stop(mob);
                    }
                    false
                })
                .unwrap_or(false)
    } else {
        false
    };
    if !active && raid.target.take().is_some() {
        raid.next_search = now.saturating_add(200 + random(200) as i64);
    }
    if let Ok(bytes) = fastnbt::to_bytes(&raid) {
        mob.set_data(MERCHANT_RAID, &bytes);
    }
    active || now < raid.flee_until
}
fn food_with(
    stack: &[u8],
    edible: impl FnOnce(&[u8]) -> bool,
    tagged: impl FnOnce(&str) -> bool,
) -> bool {
    edible(stack) || items::item(stack).is_some_and(|id| tagged(&id))
}
fn food(stack: &[u8]) -> bool {
    food_with(
        stack,
        |b| stacks::require_inspection().is_ok_and(|i| i.food(b).is_some()),
        |id| items::tagged("alexsmobs:raccoon_foodstuffs", id),
    )
}
fn dry_meal_due(s: &mut Held, is_food: bool, ready: impl FnOnce() -> bool) -> bool {
    if s.timer > 0 {
        s.timer -= 1;
        return false;
    }
    s.animation != 1 && !s.stack.is_empty() && is_food && ready()
}

fn on_eat(world: World<'_>, mob: Entity<'_>, mobs: mobs::Mobs) {
    mobs.heal(mob, 10.);
    if let Some(view) = mob.view() {
        world.emit_game_event("minecraft:eat", view.position, Some(mob.id()));
    }
    super::desert::mob_sound(world, mob, "minecraft:entity.generic.eat", 1.);
}

fn wash_done(ticks: i32, dissolves: bool) -> bool {
    ticks > if dissolves { 20 } else { 100 }
}
fn wash_in_range(distance: f64) -> bool {
    distance <= 1.
}
fn pos(v: [f64; 3]) -> Pos {
    Pos::from_coords(v)
}
fn center(p: Pos) -> [f64; 3] {
    p.center()
}
fn water(world: World<'_>, p: Pos) -> bool {
    world.is_water(p)
}
fn shore(world: World<'_>, p: Pos) -> Option<Pos> {
    if !water(world, p) {
        return None;
    }
    [(0, -1), (0, 1), (-1, 0), (1, 0)]
        .into_iter()
        .map(|(x, z)| Pos {
            x: p.x + x,
            z: p.z + z,
            ..p
        })
        .find(|&q| {
            world.fluid_id(q).as_deref() == Some("minecraft:empty")
                && world.fluid_id(Pos { y: q.y + 1, ..q }).as_deref() == Some("minecraft:empty")
                && world.block_solid(q) == Some(false)
                && world.block_solid(Pos { y: q.y - 1, ..q }) == Some(true)
        })
}
fn find_water(world: World<'_>, at: Pos) -> Option<Pos> {
    let content = content::require().ok()?;
    let min_y = world.min_y()?;
    let air =
        ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"].map(|id| content.state(id));
    let mut result = None;
    for _ in 0..15 {
        let mut p = Pos {
            x: at.x + random(32) as i32 - 16,
            y: at.y + 3,
            z: at.z + random(32) as i32 - 16,
        };
        let mut state = [content::UNLOADED_STATE];
        while p.y > min_y && world.read(&[p], &mut state) && air.contains(&Some(state[0])) {
            p.y -= 1;
        }
        if shore(world, p).is_some() {
            result = Some(p);
        }
    }
    result
}
fn raidable(world: World<'_>, p: Pos) -> bool {
    let Ok(api) = content::require() else {
        return false;
    };
    let mut state = [0];
    world.read(&[p], &mut state) && is_raidable_state(api, state[0])
}
fn chest_food(world: World<'_>, p: Pos) -> Option<(containers::Container<'_>, u32)> {
    if !raidable(world, p) {
        return None;
    }
    let c = containers::require()
        .ok()?
        .at(world, p, containers::NO_FACE)?;
    let slots = (0..c.slots()?)
        .filter(|&i| c.stack(i).is_some_and(|s| food(&s)))
        .collect::<Vec<_>>();
    let i = *slots.get(if slots.len() > 1 {
        random((slots.len() - 1) as u64) as usize
    } else {
        0
    })?;
    Some((c, i))
}
fn find_chest(world: World<'_>, at: Pos) -> Option<Pos> {
    let Ok(api) = content::require() else {
        return None;
    };
    let candidates: Vec<Pos> = CHEST_SCAN_BUFS.with(|bufs| {
        let mut bufs = bufs.borrow_mut();
        let (points, states) = &mut *bufs;
        points.clear();
        for dx in -16..=16 {
            for dz in -16..=16 {
                for dy in [-1, 0, 1] {
                    points.push(Pos {
                        x: at.x + dx,
                        y: at.y + dy,
                        z: at.z + dz,
                    });
                }
            }
        }
        states.resize(points.len(), content::UNLOADED_STATE);
        if !world.read(points, states) {
            return Vec::new();
        }
        points
            .iter()
            .copied()
            .zip(states.iter().copied())
            .filter_map(|(p, state)| is_raidable_state(api, state).then_some(p))
            .collect()
    });
    candidates
        .into_iter()
        .filter(|&p| chest_food(world, p).is_some())
        .min_by(|a, b| {
            items::distance(center(at), center(*a))
                .total_cmp(&items::distance(center(at), center(*b)))
        })
}

fn nearest_food_player(
    world: World<'_>,
    mob_id: i32,
    origin: [f64; 3],
    mobs: mobs::Mobs,
) -> Option<[f64; 3]> {
    let es = entities::require().ok()?;
    let mut best: Option<(f64, [f64; 3])> = None;
    for id in es.players(world) {
        if id == mob_id {
            continue;
        }
        if let Some((dist_sq, pos)) = es
            .with_entity(world, id, |e| {
                let p = e.view()?.position;
                let dx = p[0] - origin[0];
                let dy = p[1] - origin[1];
                let dz = p[2] - origin[2];
                if dx.abs() > 32. || dy.abs() > 32. || dz.abs() > 32. {
                    return None;
                }
                if matches!(mobs.game_mode(e), Some(3)) {
                    return None;
                }
                let holds_food = [e.player_selected_slot().unwrap_or(0), 40]
                    .into_iter()
                    .any(|i| e.player_inventory_stack(i).is_some_and(|b| food(&b)));
                holds_food.then_some((dx * dx + dy * dy + dz * dz, p))
            })
            .flatten()
            && best.is_none_or(|(best_d, _)| dist_sq < best_d)
        {
            best = Some((dist_sq, pos));
        }
    }
    best.map(|(_, pos)| pos)
}

fn visual_variant(mob: Entity<'_>) -> &'static str {
    if mobs::require_lifecycle()
        .ok()
        .and_then(|lifecycle| lifecycle.name(mob))
        .is_some_and(|name| name.to_ascii_lowercase().contains("rigby"))
    {
        "rigby"
    } else {
        "base"
    }
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(mobs), Ok(ai), Some(view)) = (mobs::require(), mob_ai::require(), mob.view()) else {
        return;
    };
    let mut s = Held::load(mob);
    let before = s.clone();
    let previous_stack = s.stack.clone();
    let command = command(mob);
    let sitting = sitting(mob);
    if let Some(owner) = s.owner {
        mobs.update_native_pet(mob, owner, sitting);
        if sitting {
            ai.stop(mob);
            if let Ok(presentation) = mobs::require_presentation() {
                super::mammal_rigs::publish(
                    presentation,
                    world,
                    mob,
                    "sitting",
                    visual_variant(mob),
                    false,
                );
            }
            return;
        }
    }
    if !s.stack.is_empty() && merchant_raid(world, mob, &mut s, &before) {
        if let Ok(p) = mobs::require_presentation() {
            super::mammal_rigs::publish(p, world, mob, "", visual_variant(mob), false);
        }
        return;
    }
    let at = pos(view.position);
    s.rest = (s.rest - 1).max(0);
    if !s.stack.is_empty() {
        let id = s.item().unwrap_or_default();
        let swimming = mob.water_contact().is_some_and(|(water, _, _)| water);
        let is_food = food(&s.stack);
        let washing_food = !swimming && is_food;
        if !washing_food && s.perch.take().is_some() {
            s.animation = 0;
            s.ticks = 0;
            s.timer = 100;
        }
        if washing_food
            && s.animation != 1
            && s.timer > 0
            && s.perch.is_none()
            && (s.timer == 10 || s.timer.unsigned_abs().is_multiple_of(20))
        {
            s.perch = find_water(world, at);
            if s.perch.is_some() {
                s.timer = 1800
            }
        }
        if let Some(p) = s.perch {
            if let Some(land) = shore(world, p) {
                let target = center(p);
                let distance = items::distance(view.position, target);
                if wash_in_range(distance) {
                    s.animation = 1;
                    ai.stop(mob);
                    let yaw = ((target[2] - view.position[2])
                        .atan2(target[0] - view.position[0])
                        .to_degrees()
                        - 90.) as f32;
                    mob.change(&entities::EntityChange {
                        mask: entities::SET_YAW | entities::SET_BODY_YAW | entities::SET_HEAD_YAW,
                        yaw,
                        body_yaw: yaw,
                        head_yaw: yaw,
                        ..Default::default()
                    });
                    s.timer = 0;
                    if s.ticks.unsigned_abs().is_multiple_of(10) {
                        world.emit_game_event(
                            "minecraft:block_activate",
                            view.position,
                            Some(mob.id()),
                        );
                        if let Ok(effects) = moddedmc_api::effects::require() {
                            effects.play_entity_sound(
                                world,
                                mob.id(),
                                "minecraft:entity.generic.swim",
                                moddedmc_api::effects::SOUND_NEUTRAL,
                                0.7,
                                0.5 + random(1000) as f32 / 1000.,
                            );
                        }
                    }
                    s.ticks += 1;
                    let dissolves = items::tagged("alexsmobs:raccoon_dissolves", &id);
                    if wash_done(s.ticks, dissolves) {
                        if !dissolves {
                            on_eat(world, mob, mobs);
                        }
                        if items::tagged("alexsmobs:raccoon_tameables", &id) {
                            items::tame(world, mob, &mut s, random(10) < 3);
                        }
                        items::finish_food(world, mob, &mut s);
                        s.perch = None;
                        s.animation = 0;
                        s.timer = 0;
                    }
                } else {
                    if distance.powi(2) > 2. {
                        s.animation = 0;
                    }
                    if s.timer == 0 && s.animation != 1 {
                        s.timer = 1800;
                    }
                    let approach = center(land);
                    ai.walk_to(
                        mob,
                        [
                            target[0] + (approach[0] - target[0]) * 0.55,
                            f64::from(land.y),
                            target[2] + (approach[2] - target[2]) * 0.55,
                        ],
                        1.2,
                    );
                }
            } else {
                s.perch = None;
                s.animation = 0;
                s.ticks = 0;
                s.timer = 100;
            }
        }
        if dry_meal_due(&mut s, is_food, || pickup_ready(world, mob)) {
            on_eat(world, mob, mobs);
            items::finish_food(world, mob, &mut s);
            s.perch = None;
        }
    } else {
        s.animation = 0;
        if s.perch.is_some()
            && s.owner.is_none()
            && mobs.boolean_gamerule(world, "minecraft:mob_griefing") == Some(true)
        {
            let p = s.perch.unwrap();
            if let Some((container, slot)) = chest_food(world, p) {
                let d = items::distance(view.position, center(p));
                let visible = world
                    .raycast(view.position, center(p), Some(mob.id()))
                    .is_some_and(|(b, _)| b.is_none() || b == Some(p));
                if d * d <= 3. && visible {
                    if let (Some(expected), Some(stack), Ok(extract)) = (
                        container.stack(slot),
                        container.extract(slot, 1, true),
                        containers::require_mob_extract(),
                    ) {
                        let mut after = s.clone();
                        after.stack = stack;
                        after.thrower = None;
                        after.timer = 10;
                        after.ticks = 0;
                        after.perch = None;
                        let before_bytes = mobs.state(mob).unwrap_or_default();
                        if after.encode().is_some_and(|state| {
                            extract.extract(
                                mob,
                                p,
                                containers::NO_FACE,
                                slot,
                                &expected,
                                1,
                                &before_bytes,
                                &state,
                            )
                        }) {
                            crate::update_mob_state_cache(mob, &after);
                            items::sync_hand(mob, &after.stack);
                            ai.stop(mob);
                            if let Ok(p) = mobs::require_presentation() {
                                super::mammal_rigs::publish(
                                    p,
                                    world,
                                    mob,
                                    "",
                                    visual_variant(mob),
                                    false,
                                );
                            }
                            return;
                        }
                    }
                    ai.stop(mob);
                } else {
                    if d * d < 5.
                        && visible
                        && let Ok(containers) = containers::require()
                    {
                        containers.open_chest_for(world, p, 10);
                    }
                    ai.walk_to(mob, center(p), 1.);
                }
            } else {
                s.perch = None;
            }
        } else if command == 1 && items::follow(world, mob, s.owner, 10.) {
        } else if pickup_ready(world, mob)
            && items::pickup_stack(world, mob, &mut s, 16., 1.5, food)
        {
            if !s.stack.is_empty() {
                if s.item()
                    .is_some_and(|id| items::tagged("alexsmobs:raccoon_teaming_foods", &id))
                    && s.thrower
                        .is_some_and(|uuid| super::blue_jay::bond(world, mob, uuid))
                {
                    s.clear();
                }
                s.timer = 100;
                s.perch = None;
            }
        } else if s.owner.is_none()
            && s.rest == 0
            && super::config::raccoon_steal_from_chests()
            && mobs.boolean_gamerule(world, "minecraft:mob_griefing") == Some(true)
        {
            s.rest = 200 + random(200) as i32;
            s.perch = find_chest(world, at);
        } else if let Some(p) = nearest_food_player(world, mob.id(), view.position, mobs) {
            ai.look_at(mob, p);
            if items::distance(view.position, p).powi(2) < 12. {
                ai.stop(mob);
                s.animation = 2;
            } else {
                ai.walk_to(mob, p, 0.65);
            }
        } else if merchant_raid(world, mob, &mut s, &before) {
        } else if random(120) == 0 {
            ai.walk_to(
                mob,
                [
                    view.position[0] + random(15) as f64 - 7.,
                    view.position[1],
                    view.position[2] + random(15) as f64 - 7.,
                ],
                1.,
            );
        }
    }
    if let Ok(p) = mobs::require_presentation() {
        super::mammal_rigs::publish(
            p,
            world,
            mob,
            match s.animation {
                1 => "washing",
                2 => "begging",
                _ => "",
            },
            visual_variant(mob),
            false,
        );
    }
    if s.save(mob) {
        if let Some(owner) = s.owner {
            mobs.update_native_pet(mob, owner, sitting);
        }
        if s.stack != previous_stack || mob.age() == Some(1) {
            items::sync_hand(mob, &s.stack);
        }
    }
}
pub(super) fn travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    let held = Held::load(mob);
    (held.animation == 1 || (held.owner.is_some() && sitting(mob))).then_some([0.; 3])
}
pub(super) fn register(
    reg: &mut moddedmc_api::Registry<'_>,
) -> Result<(), moddedmc_api::RegistrationError> {
    containers::require_mob_extract()
        .map_err(|_| moddedmc_api::RegistrationError::InvalidDefinition)?;
    items::register_lifecycle(reg, RACCOON)?;
    let mobs = mobs::require().map_err(|_| moddedmc_api::RegistrationError::InvalidDefinition)?;
    mobs.on_death(reg, RACCOON, drop_carpet)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastnbt::Value;

    fn held(id: &str, timer: i32) -> Held {
        let stack = crate::MobNbt::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(1)),
        ]);
        Held {
            stack: fastnbt::to_bytes(&stack).unwrap(),
            timer,
            ..Held::default()
        }
    }

    #[test]
    fn injured_raccoon_charges_both_survival_shrinks_but_still_eats_in_creative() {
        assert_eq!(direct_meal_cost(Some((8., 9.)), false), Some(2));
        assert_eq!(direct_meal_cost(Some((8., 9.)), true), Some(0));
    }

    #[test]
    fn full_health_or_missing_health_refuses_a_direct_meal() {
        for creative in [false, true] {
            assert_eq!(direct_meal_cost(Some((9., 9.)), creative), None);
            assert_eq!(direct_meal_cost(None, creative), None);
        }
    }

    #[test]
    fn merchant_non_food_survives_timeout_and_reload() {
        let mut s = held("minecraft:iron_pickaxe", 1);
        let original = s.stack.clone();
        let is_food = food_with(&s.stack, |_| false, |_| false);
        assert!(!is_food);
        assert!(!dry_meal_due(&mut s, is_food, || true));
        assert_eq!(s.timer, 0);
        let mut restored = Held::decode(&s.encode().unwrap());
        for _ in 0..120 {
            assert!(!dry_meal_due(&mut restored, is_food, || true));
        }
        assert_eq!(restored.stack, original);
        assert_eq!(restored.item().as_deref(), Some("minecraft:iron_pickaxe"));
    }

    #[test]
    fn dry_food_waits_until_after_the_last_countdown_tick() {
        let mut s = held("minecraft:apple", 100);
        for remaining in (0..100).rev() {
            assert!(!dry_meal_due(&mut s, true, || true));
            assert_eq!(s.timer, remaining);
        }
        assert!(dry_meal_due(&mut s, true, || true));
        s.clear();
        assert!(!dry_meal_due(&mut s, true, || true));
    }

    #[test]
    fn dry_food_respects_pickup_cooldown_and_active_washing() {
        let mut s = held("minecraft:egg", 0);
        let is_food = food_with(&s.stack, |_| false, |id| id == "minecraft:egg");
        assert!(is_food);
        assert!(!dry_meal_due(&mut s, is_food, || false));
        s.animation = 1;
        assert!(!dry_meal_due(&mut s, is_food, || true));
        s.animation = 0;
        assert!(dry_meal_due(&mut s, is_food, || true));
    }
}
