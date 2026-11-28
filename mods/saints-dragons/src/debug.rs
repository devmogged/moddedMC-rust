//! Opt-in diagnostics for the native dragon AI. No simulation state is modified.
use std::{collections::HashMap, sync::{LazyLock, Mutex, PoisonError}};
use moddedmc_api::{Command, Registry, RegistrationError, commands::{Argument, Node}, content::World, entities::{Entity, ENTITY_ALIVE}};
use serde_json::{Value, json};
use crate::{COMMANDS, EFFECTS, ENTITIES, MOBS, MOB_AI, flight, flight_route, hunger, hunt, senses, taming};

const SELECT: u64 = 9000;
const OFF: u64 = 9001;
const LAYER: u64 = 9010;
#[derive(Clone, Copy)]
struct Selection { dragon: [u8;16], dimension: &'static str, layers: u8 }
static SELECTED: LazyLock<Mutex<HashMap<[u8;16], Selection>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let mut nodes = vec![
        Node { parent: None, name: "select", argument: Argument::Literal, tag: None },
        Node { parent: Some(0), name: "dragon", argument: Argument::Entity, tag: Some(SELECT) },
        Node { parent: None, name: "off", argument: Argument::Literal, tag: Some(OFF) },
    ];
    for (i, name) in ["shape","rays","awareness","projectiles","all"].into_iter().enumerate() {
        let parent = nodes.len() as u32;
        nodes.push(Node { parent: None, name, argument: Argument::Literal, tag: None });
        nodes.push(Node { parent: Some(parent), name: "true", argument: Argument::Literal, tag: Some(LAYER + i as u64 * 2) });
        nodes.push(Node { parent: Some(parent), name: "false", argument: Argument::Literal, tag: Some(LAYER + i as u64 * 2 + 1) });
    }
    COMMANDS.get().ok_or(RegistrationError::InvalidDefinition)?.add(reg,"dragonvision","Inspect dragon AI and pathing",2,&nodes)
}

fn send(world: World<'_>, player: i32, data: Value) {
    if let (Some(effects), Ok(bytes)) = (EFFECTS.get(), serde_json::to_vec(&data)) {
        effects.debug_overlay(world, player, &bytes);
    }
}

// range, near distance, near/far horizontal and near/far vertical half angles.
fn vision_profile(kind: &str) -> [f64; 6] {
    match kind.strip_prefix("saintsdragons:").unwrap_or(kind) {
        "cindervane" => [56., 10., 110., 50., 85., 55.],
        "ignivorus" => [128., 18., 110., 50., 85., 55.],
        "raevyx" => [84., 12., 110., 50., 85., 55.],
        "volitans" => [64., 12., 110., 50., 85., 55.],
        "nulljaw" => [16., 4., 110., 45., 80., 45.],
        "stegonaut" => [24., 6., 110., 45., 80., 45.],
        _ => [48., 8., 110., 45., 80., 45.],
    }
}

fn toggle(world: World<'_>, player: Entity<'_>, uuid: [u8;16], dragon: [u8;16], dimension: &'static str) {
    let mut selected = SELECTED.lock().unwrap_or_else(PoisonError::into_inner);
    if selected.get(&uuid).is_some_and(|s| s.dragon == dragon) {
        selected.remove(&uuid);
        drop(selected);
        send(world, player.id(), json!({"type":"clear"}));
    } else {
        selected.insert(uuid, Selection { dragon, dimension, layers: 15 });
    }
}

pub fn stick(click: &moddedmc_api::interaction::UseMob<'_>, item: &str) -> bool {
    if item != "minecraft:debug_stick" || !click.creative { return false; }
    let (Some(player), Some(mob), Some(mobs), Some(effects)) =
        (click.player, click.mob, MOBS.get(), EFFECTS.get()) else { return false };
    if !effects.debug_allowed(player)
        || !mobs.kind(mob).and_then(|kind| kind.strip_prefix("saintsdragons:")).is_some_and(|kind| hunger::DRAGONS.contains(&kind)) {
        return false;
    }
    let (Some(uuid), Some(dragon), Some(dimension)) =
        (mobs.uuid(player), mobs.uuid(mob), click.world.dimension_id()) else { return false };
    toggle(click.world, player, uuid, dragon, dimension);
    true
}

pub fn command(tag: u64, command: &Command<'_>) -> Option<i32> {
    if tag != SELECT && tag != OFF && !(LAYER..LAYER+10).contains(&tag) { return None; }
    let result = command.player.as_ref().and_then(|player| player.with_entity_context(|world, entity| {
        let mobs = MOBS.get()?;
        let uuid = mobs.uuid(entity)?;
        if tag == OFF {
            SELECTED.lock().unwrap_or_else(PoisonError::into_inner).remove(&uuid);
            send(world, entity.id(), json!({"type":"clear"}));
            return Some(1);
        }
        if !EFFECTS.get()?.debug_allowed(entity) { return None; }
        if tag == SELECT {
            let dimension = world.dimension_id()?;
            let mut dragon = None;
            COMMANDS.get()?.select(command,"dragon",Argument::Entity,|w,mob,_| {
                if w.dimension_id() == Some(dimension) && mobs.kind(mob).and_then(|kind| kind.strip_prefix("saintsdragons:")).is_some_and(|kind| hunger::DRAGONS.contains(&kind)) {
                    dragon = mobs.uuid(mob);
                }
            });
            let dragon = dragon?;
            toggle(world, entity, uuid, dragon, dimension);
        } else {
            let layer = (tag - LAYER)/2;
            let mask = if layer == 4 { 15 } else { 1 << layer };
            let mut selected = SELECTED.lock().unwrap_or_else(PoisonError::into_inner);
            let selection = selected.get_mut(&uuid)?;
            if tag % 2 == 0 { selection.layers |= mask; } else { selection.layers &= !mask; }
        }
        Some(1)
    })).flatten().unwrap_or(0);
    if result == 0 { command.reply("Select a dragon in creative mode first"); }
    Some(result)
}

pub fn tick(world: World<'_>, time: u64) {
    if time % 4 != 0 { return; }
    let (Some(entities),Some(mobs),Some(ai)) = (ENTITIES.get(),MOBS.get(),MOB_AI.get()) else { return };
    if SELECTED.lock().unwrap_or_else(PoisonError::into_inner).is_empty() { return; }
    let mut present = std::collections::HashSet::new();
    for id in entities.players(world) {
        entities.with_entity(world,id,|player| {
            let Some(uuid) = mobs.uuid(player) else { return };
            present.insert(uuid);
            let selection = SELECTED.lock().unwrap_or_else(PoisonError::into_inner).get(&uuid).copied();
            let Some(selection) = selection else { return };
            let mut valid = false;
            if world.dimension_id() == Some(selection.dimension) && EFFECTS.get().is_some_and(|effects| effects.debug_allowed(player))
                && let Some(dragon) = mobs.by_uuid(world,&selection.dragon) {
                entities.with_entity(world,dragon,|mob| {
                    if mob.flags() & ENTITY_ALIVE == 0 { return; }
                    let Some(v) = mob.view() else { return };
                    valid = true;
                    let target = ai.target(mob);
                    let target_pos = target.and_then(|t| entities.with_entity(world,t,|e| {
                        let mut at = e.view()?.position;
                        at[1] += e.eye_height().unwrap_or(0.0);
                        Some(at)
                    }).flatten());
                    let visible = if selection.layers & 2 != 0 {
                        target.and_then(|t| entities.with_entity(world,t,|e| senses::visible(world,mob,e)))
                    } else { None };
                    let mut eye = v.position;
                    eye[1] += mob.eye_height().unwrap_or(0.0);
                    let yaw = f64::from(v.head_yaw).to_radians();
                    let pitch = f64::from(v.pitch).to_radians();
                    let forward = [-yaw.sin()*pitch.cos(), -pitch.sin(), yaw.cos()*pitch.cos()];
                    let mut route = flight_route::debug_snapshot(dragon);
                    if route.is_null() || (!flight::active(dragon) && ai.navigating(mob) && route.get("mode").and_then(Value::as_str) != Some("swim")) {
                        if let Some(ground) = EFFECTS.get().and_then(|effects| effects.debug_ground_path(mob)).and_then(|bytes| serde_json::from_slice(&bytes).ok()) {
                            route = ground;
                        }
                    }
                    let memory = senses::debug_snapshot(dragon);
                    let kind = mobs.kind(mob).unwrap_or("");
                    let profile = vision_profile(kind);
                    let activity = if roost_sleep(dragon).is_some() { "sleep" }
                        else if target.is_some() { "fight" }
                        else if hunt::active(dragon) { "hunt" }
                        else if mob.vehicle().is_some() { "passenger" }
                        else if flight::active(dragon) { "flight" }
                        else { taming::order_name(mob) };
                    send(world,id,json!({"type":"brain","entity":dragon,"name":mobs.kind(mob),"time":time,
                        "hunger":hunger::level(mob),"maxHunger":hunger::MAX,"hunting":hunt::active(dragon),
                        "tamed":taming::is_tamed(mob),"target":target,"navigating":ai.navigating(mob),
                        "flying":flight::active(dragon),"grounded":v.on_ground,
                        "activity":activity,"sleep":roost_sleep(dragon),"order":taming::order_name(mob),
                        "path":route.get("mode"),"searching":route.get("searching"),"visited":route.get("visited")}));
                    send(world,id,json!({"type":"path","entity":dragon,"position":v.position,"route":route}));
                    send(world,id,json!({"type":"vision","entity":dragon,"layers":selection.layers,
                        "eye":eye,"forward":forward,"profile":profile,"target":target_pos,"visible":visible,"memory":memory}));
                });
            }
            if !valid {
                SELECTED.lock().unwrap_or_else(PoisonError::into_inner).remove(&uuid);
                send(world,id,json!({"type":"clear"}));
            }
        });
    }
    if let Some(dimension) = world.dimension_id() {
        SELECTED.lock().unwrap_or_else(PoisonError::into_inner)
            .retain(|uuid, selection| selection.dimension != dimension || present.contains(uuid));
    }
}

fn roost_sleep(id: i32) -> Option<&'static str> {
    crate::roost::sleep_clip(id)
}

pub fn ability_box(world: World<'_>, mob: Entity<'_>, min: [f64;3], max: [f64;3], color: u32) {
    let (Some(entities),Some(v)) = (ENTITIES.get(),mob.view()) else { return };
    let data = json!({"type":"ability","min":min,"max":max,"color":color,"ttl":20});
    for id in entities.players(world) {
        entities.with_entity(world,id,|player| {
            if player.view().is_some_and(|p| p.position.iter().zip(v.position).map(|(a,b)|(a-b).powi(2)).sum::<f64>() <= 96.0*96.0) {
                send(world,id,data.clone());
            }
        });
    }
}
