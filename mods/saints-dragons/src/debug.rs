//! Opt-in diagnostics for the native dragon AI. No simulation state is modified.
use crate::{
    COMMANDS, EFFECTS, ENTITIES, MOB_AI, MOBS, flight, flight_route, hunger, hunt, senses, taming,
};
use moddedmc_api::{
    Command, RegistrationError, Registry,
    commands::{Argument, Node},
    content::World,
    entities::{ENTITY_ALIVE, Entity},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

const SELECT: u64 = 9000;
const OFF: u64 = 9001;
const LAYER: u64 = 9010;
#[derive(Clone, Copy)]
struct Selection {
    dragon: [u8; 16],
    dimension: &'static str,
    layers: u8,
}
static SELECTED: LazyLock<Mutex<HashMap<[u8; 16], Selection>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_SELECTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[derive(Clone, Copy)]
struct Ray {
    from: [f64; 3],
    to: [f64; 3],
    clear: bool,
    tick: u64,
}
#[derive(Default)]
struct Rays {
    until: u64,
    rays: VecDeque<Ray>,
}
static RAYS: LazyLock<Mutex<HashMap<i32, Rays>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static TRACE_RAYS: AtomicBool = AtomicBool::new(false);

fn watch_rays(id: i32) {
    let now = moddedmc_api::tick_count();
    let mut all = RAYS.lock().unwrap_or_else(PoisonError::into_inner);
    all.retain(|_, trace| trace.until >= now);
    all.entry(id).or_default().until = now + 12;
    TRACE_RAYS.store(true, Ordering::Relaxed);
}

fn ray_snapshot(id: i32) -> Value {
    let now = moddedmc_api::tick_count();
    let mut all = RAYS.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(trace) = all.get_mut(&id) else {
        return Value::Null;
    };
    trace.rays.retain(|ray| now.saturating_sub(ray.tick) <= 8);
    json!(
        trace
            .rays
            .iter()
            .map(|r| json!({"from":r.from,"to":r.to,"clear":r.clear}))
            .collect::<Vec<_>>()
    )
}

pub fn record_ray(
    world: World<'_>,
    id: i32,
    from: [f64; 3],
    to: [f64; 3],
    block: Option<moddedmc_api::Pos>,
) {
    if !TRACE_RAYS.load(Ordering::Relaxed) {
        return;
    }
    let now = moddedmc_api::tick_count();
    let mut all = RAYS.lock().unwrap_or_else(PoisonError::into_inner);
    all.retain(|_, trace| trace.until >= now);
    if all.is_empty() {
        TRACE_RAYS.store(false, Ordering::Relaxed);
    }
    let Some(trace) = all.get_mut(&id) else {
        return;
    };
    // The raycast returns the first collider's block; clip the ray to its actual shapes.
    let end = block
        .and_then(|p| {
            let base = [f64::from(p.x), f64::from(p.y), f64::from(p.z)];
            let delta: [f64; 3] = std::array::from_fn(|i| to[i] - from[i]);
            let mut nearest = f64::INFINITY;
            for shape in world.collision_shape(p)? {
                let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
                for i in 0..3 {
                    let min = base[i] + shape.min[i];
                    let max = base[i] + shape.max[i];
                    if delta[i].abs() < 1e-12 {
                        if from[i] < min || from[i] > max {
                            lo = 2.0;
                            break;
                        }
                    } else {
                        let a = (min - from[i]) / delta[i];
                        let b = (max - from[i]) / delta[i];
                        lo = lo.max(a.min(b));
                        hi = hi.min(a.max(b));
                    }
                }
                if lo <= hi {
                    nearest = nearest.min(lo);
                }
            }
            nearest
                .is_finite()
                .then(|| std::array::from_fn(|i| from[i] + delta[i] * nearest))
        })
        .unwrap_or(to);
    trace.rays.retain(|ray| now.saturating_sub(ray.tick) <= 8);
    if trace.rays.len() == 64 {
        trace.rays.pop_front();
    }
    trace.rays.push_back(Ray {
        from,
        to: end,
        clear: block.is_none(),
        tick: now,
    });
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let mut nodes = vec![
        Node {
            parent: None,
            name: "select",
            argument: Argument::Literal,
            tag: None,
        },
        Node {
            parent: Some(0),
            name: "dragon",
            argument: Argument::Entity,
            tag: Some(SELECT),
        },
        Node {
            parent: None,
            name: "off",
            argument: Argument::Literal,
            tag: Some(OFF),
        },
    ];
    for (i, name) in ["shape", "rays", "awareness", "projectiles", "all"]
        .into_iter()
        .enumerate()
    {
        let parent = nodes.len() as u32;
        nodes.push(Node {
            parent: None,
            name,
            argument: Argument::Literal,
            tag: None,
        });
        nodes.push(Node {
            parent: Some(parent),
            name: "true",
            argument: Argument::Literal,
            tag: Some(LAYER + i as u64 * 2),
        });
        nodes.push(Node {
            parent: Some(parent),
            name: "false",
            argument: Argument::Literal,
            tag: Some(LAYER + i as u64 * 2 + 1),
        });
    }
    COMMANDS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .add(
            reg,
            "dragonvision",
            "Inspect dragon AI and pathing",
            2,
            &nodes,
        )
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

fn combat_snapshot(world: World<'_>, mob: Entity<'_>, kind: &str) -> Value {
    match kind.strip_prefix("saintsdragons:").unwrap_or(kind) {
        "cindervane" => crate::combat::debug_snapshot(mob),
        "atroxiia" => crate::combat_atroxiia::debug_snapshot(mob),
        "ignivorus" => crate::combat_ignivorus::debug_snapshot(mob),
        "nulljaw" => crate::combat_nulljaw::debug_snapshot(mob),
        "raevyx" => crate::combat_raevyx::debug_snapshot(mob),
        "stegonaut" => crate::combat_stegonaut::debug_snapshot(mob),
        "varasuchus" => crate::combat_varasuchus::debug_snapshot(mob),
        "volitans" => crate::combat_volitans::debug_snapshot(world, mob),
        _ => Value::Null,
    }
}

fn goal_snapshot(mob: Entity<'_>) -> Value {
    let Some(mut goals) = EFFECTS
        .get()
        .and_then(|effects| effects.debug_goals(mob))
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
        return Value::Null;
    };
    if let Some(goals) = goals.as_array_mut() {
        for goal in goals {
            let name = match goal.get("key").and_then(Value::as_u64).unwrap_or(0) {
                1 => "idle_look",
                2 => "ground_wander",
                3 | 100 | 110 | 120 | 130 | 140 | 150 | 160 => "targeting",
                4 | 101 | 111 | 121 | 131 | 141 | 151 | 161 => "combat",
                5 => "ride_or_sit",
                6 => "follow_owner",
                7 => "flight",
                8 | 9 => "ambient",
                11 => "roost",
                12 => "stun",
                13 => "breed",
                40 => "social",
                41 => "drink",
                142 => "aura",
                200 => "hunt",
                210 => "investigate",
                211 => "rescue",
                350 => "family",
                520 => "roost_depth",
                640 => "escape_water",
                641 => "swim_idle",
                642 => "nulljaw_pack",
                _ => "native_goal",
            };
            goal["name"] = json!(name);
        }
    }
    goals
}

fn toggle(
    world: World<'_>,
    player: Entity<'_>,
    uuid: [u8; 16],
    dragon: [u8; 16],
    dimension: &'static str,
    name: &str,
) {
    let mut selected = SELECTED.lock().unwrap_or_else(PoisonError::into_inner);
    if selected.get(&uuid).is_some_and(|s| s.dragon == dragon) {
        selected.remove(&uuid);
        drop(selected);
        send(world, player.id(), json!({"type":"clear"}));
        if let Some(mobs) = MOBS.get() {
            mobs.message(player, "Dragon debug: OFF", true);
        }
    } else {
        selected.insert(
            uuid,
            Selection {
                dragon,
                dimension,
                layers: 15,
            },
        );
        HAS_SELECTED.store(true, std::sync::atomic::Ordering::Relaxed);
        drop(selected);
        if let Some(mobs) = MOBS.get() {
            mobs.message(player, &format!("Dragon debug: {name}"), true);
        }
    }
}

pub fn stick(click: &moddedmc_api::interaction::UseMob<'_>, item: &str) -> bool {
    if item != "minecraft:debug_stick" || !click.creative {
        return false;
    }
    let (Some(player), Some(mob), Some(mobs), Some(effects)) =
        (click.player, click.mob, MOBS.get(), EFFECTS.get())
    else {
        return false;
    };
    if !effects.debug_allowed(player)
        || !mobs
            .kind(mob)
            .and_then(|kind| kind.strip_prefix("saintsdragons:"))
            .is_some_and(|kind| hunger::DRAGONS.contains(&kind))
    {
        return false;
    }
    let (Some(uuid), Some(dragon), Some(dimension)) = (
        mobs.uuid(player),
        mobs.uuid(mob),
        click.world.dimension_id(),
    ) else {
        return false;
    };
    let kind = mobs
        .kind(mob)
        .and_then(|kind| kind.strip_prefix("saintsdragons:"))
        .unwrap_or("");
    let name = crate::roster::names()
        .find(|(id, _)| *id == kind)
        .map_or(kind, |(_, name)| name);
    toggle(click.world, player, uuid, dragon, dimension, name);
    true
}

pub fn command(tag: u64, command: &Command<'_>) -> Option<i32> {
    if tag != SELECT && tag != OFF && !(LAYER..LAYER + 10).contains(&tag) {
        return None;
    }
    let result = command
        .player
        .as_ref()
        .and_then(|player| {
            player.with_entity_context(|world, entity| {
                let mobs = MOBS.get()?;
                let uuid = mobs.uuid(entity)?;
                if tag == OFF {
                    SELECTED
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(&uuid);
                    send(world, entity.id(), json!({"type":"clear"}));
                    return Some(1);
                }
                if !EFFECTS.get()?.debug_allowed(entity) {
                    return None;
                }
                if tag == SELECT {
                    let dimension = world.dimension_id()?;
                    let mut dragon = None;
                    COMMANDS
                        .get()?
                        .select(command, "dragon", Argument::Entity, |w, mob, _| {
                            if w.dimension_id() == Some(dimension)
                                && mobs
                                    .kind(mob)
                                    .and_then(|kind| kind.strip_prefix("saintsdragons:"))
                                    .is_some_and(|kind| hunger::DRAGONS.contains(&kind))
                            {
                                let kind = mobs
                                    .kind(mob)
                                    .and_then(|kind| kind.strip_prefix("saintsdragons:"))
                                    .unwrap_or("");
                                let name = crate::roster::names()
                                    .find(|(id, _)| *id == kind)
                                    .map_or(kind, |(_, name)| name);
                                dragon = mobs.uuid(mob).map(|id| (id, name));
                            }
                        });
                    let (dragon, name) = dragon?;
                    toggle(world, entity, uuid, dragon, dimension, name);
                } else {
                    let layer = (tag - LAYER) / 2;
                    let mask = if layer == 4 { 15 } else { 1 << layer };
                    let mut selected = SELECTED.lock().unwrap_or_else(PoisonError::into_inner);
                    let selection = selected.get_mut(&uuid)?;
                    if tag.is_multiple_of(2) {
                        selection.layers |= mask;
                    } else {
                        selection.layers &= !mask;
                    }
                    drop(selected);
                    let name = ["shape", "rays", "awareness", "projectiles", "all"][layer as usize];
                    command.reply(&format!("Dragon vision {name}: {}", tag.is_multiple_of(2)));
                }
                Some(1)
            })
        })
        .flatten()
        .unwrap_or(0);
    if result == 0 {
        command.reply("Select a dragon in creative mode first");
    }
    Some(result)
}

pub fn tick(world: World<'_>, time: u64) {
    if !time.is_multiple_of(4) || !HAS_SELECTED.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let (Some(entities), Some(mobs), Some(ai)) = (ENTITIES.get(), MOBS.get(), MOB_AI.get()) else {
        return;
    };
    if SELECTED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .is_empty()
    {
        HAS_SELECTED.store(false, std::sync::atomic::Ordering::Relaxed);
        return;
    }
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
                    if selection.layers & 2 != 0 { watch_rays(dragon); }
                    let target = ai.target(mob);
                    let target_pos = target.and_then(|t| entities.with_entity(world,t,|e| {
                        let mut at = e.view()?.position;
                        at[1] += e.eye_height().unwrap_or(0.0);
                        Some(at)
                    }).flatten());
                    let combat_target = target.and_then(|t| entities.with_entity(world,t,|e| {
                        let body = e.body()?;
                        Some(std::array::from_fn::<_,3,_>(|i| (body.min[i]+body.max[i])*0.5))
                    }).flatten());
                    let rays = if selection.layers & 2 != 0 { ray_snapshot(dragon) } else { Value::Null };
                    let mut eye = v.position;
                    eye[1] += mob.eye_height().unwrap_or(0.0);
                    let yaw = f64::from(v.head_yaw).to_radians();
                    let pitch = f64::from(v.pitch).to_radians();
                    let forward = [-yaw.sin()*pitch.cos(), -pitch.sin(), yaw.cos()*pitch.cos()];
                    let mut route = flight_route::debug_snapshot(dragon);
                    if (route.is_null() || (!flight::active(dragon) && ai.navigating(mob) && route.get("mode").and_then(Value::as_str) != Some("swim")))
                        && let Some(ground) = EFFECTS.get().and_then(|effects| effects.debug_ground_path(mob)).and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    {
                        route = ground;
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
                        "path":route.get("mode"),"searching":route.get("searching"),"visited":route.get("visited"),
                        "combat":combat_snapshot(world,mob,kind),"behaviours":goal_snapshot(mob)}));
                    send(world,id,json!({"type":"path","entity":dragon,"position":v.position,"route":route,
                        "landing":flight::landing(dragon)==Some(true),"combatTarget":combat_target}));
                    send(world,id,json!({"type":"vision","entity":dragon,"layers":selection.layers,
                        "eye":eye,"forward":forward,"profile":profile,"target":target_pos,"rays":rays,"memory":memory}));
                });
            }
            if !valid {
                SELECTED.lock().unwrap_or_else(PoisonError::into_inner).remove(&uuid);
                send(world,id,json!({"type":"clear"}));
            }
        });
    }
    if let Some(dimension) = world.dimension_id() {
        let mut selected = SELECTED.lock().unwrap_or_else(PoisonError::into_inner);
        selected
            .retain(|uuid, selection| selection.dimension != dimension || present.contains(uuid));
        if selected.is_empty() {
            HAS_SELECTED.store(false, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

fn roost_sleep(id: i32) -> Option<&'static str> {
    crate::roost::sleep_clip(id)
}

pub fn ability_box(world: World<'_>, mob: Entity<'_>, min: [f64; 3], max: [f64; 3], color: u32) {
    let (Some(entities), Some(v)) = (ENTITIES.get(), mob.view()) else {
        return;
    };
    let data = json!({"type":"ability","min":min,"max":max,"color":color,"ttl":20});
    for id in entities.players(world) {
        entities.with_entity(world, id, |player| {
            if player.view().is_some_and(|p| {
                p.position
                    .iter()
                    .zip(v.position)
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f64>()
                    <= 96.0 * 96.0
            }) {
                send(world, id, data.clone());
            }
        });
    }
}
