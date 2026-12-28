//! Crow food retrieval, taming and hay-bale home behaviour.
use super::{
    MobNbt,
    pack2::CROW,
    pack2_items::{self as items, Held, sync_hand},
    random,
};
use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    Pos, RegistrationError, Registry, abi, containers,
    content::{self, World},
    entities::{self, Entity, EntityChange, EntityView},
    interaction::{UseMob, UseResult},
    mob_ai, mobs, stacks, tags,
};
use serde::{Deserialize, Serialize};

const FOLLOW: &str = "alexsmobs:crow_follow";
const IDLE_FLIGHT: &str = "alexsmobs:crow_idle_flight";
const CROP_RAID: &str = "alexsmobs:crow_crop_raid";
const CROP_SEARCH: &str = "alexsmobs:crow_crop_search";
const CROP_TAG: &str = "alexsmobs:crow_foodblocks";

#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
struct IdleFlight {
    start: i32,
    target: [f64; 3],
    landing: bool,
}

fn orbit_position(owner: [f64; 3], tick: u8, radius: f64, clockwise: bool) -> [f64; 3] {
    let offset = if clockwise { -8. } else { 8. } * f64::from(tick);
    let (sin, cos) = offset.to_radians().sin_cos();
    [owner[0] + radius * sin, owner[1], owner[2] + radius * cos]
}

#[derive(Deserialize, Serialize)]
struct CropRaid {
    position: [i32; 3],
    angle_ticks: u8,
    height: u8,
    radius: u8,
    clockwise: bool,
    approach: u16,
    pecks: u8,
}

fn previous_crop_age(desc: &str) -> Option<String> {
    let (block, properties) = desc.split_once('[')?;
    if !matches!(
        block,
        "minecraft:wheat"
            | "minecraft:carrots"
            | "minecraft:potatoes"
            | "minecraft:beetroots"
            | "minecraft:torchflower_crop"
    ) {
        return None;
    }
    let properties = properties.strip_suffix(']')?;
    let age = properties
        .split(',')
        .find_map(|property| property.strip_prefix("age="))?
        .parse::<u8>()
        .ok()?;
    let previous = age.checked_sub(1)?;
    Some(desc.replacen(&format!("age={age}"), &format!("age={previous}"), 1))
}

fn peck_crop(world: World<'_>, mob: Entity<'_>, pos: Pos, view: EntityView) {
    let (Ok(blocks), Ok(mobs), Ok(tags)) = (content::require(), mobs::require(), tags::require())
    else {
        return;
    };
    if mobs.boolean_gamerule(world, "minecraft:mob_griefing") != Some(true) {
        return;
    }
    let mut eye = view.position;
    eye[1] += mob.eye_height().unwrap_or(0.4);
    let center = [pos.x, pos.y, pos.z].map(|axis| f64::from(axis) + 0.5);
    if !world
        .clip_colliders(eye, center)
        .is_some_and(|ray| !ray.hit || ray.block == pos)
    {
        return;
    }
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[pos], &mut state) {
        return;
    }
    let Some(desc) = blocks.describe_state(state[0]) else {
        return;
    };
    let id = desc.split('[').next().unwrap_or(&desc);
    if !tags.contains("block", CROP_TAG, id) {
        return;
    }
    if let Some(previous) = previous_crop_age(&desc).and_then(|state| blocks.state(&state)) {
        world.compare_transition(
            abi::BlockUpdate {
                position: pos,
                state: previous,
                flags: abi::UPDATE_ALL,
            },
            state[0],
            None,
        );
    } else {
        world.break_block_as_entity(mob, pos, state[0], true);
    }
}

fn crop_raid(world: World<'_>, mob: Entity<'_>, view: EntityView, s: &mut Held) -> Option<bool> {
    let (Ok(mobs), Ok(ai), Some(now)) = (mobs::require(), mob_ai::require(), world.game_time())
    else {
        return None;
    };
    if s.owner.is_some()
        || !s.stack.is_empty()
        || mobs.age(mob).is_none_or(|age| age < 0)
        || ai.target(mob).is_some()
        || !super::config::crows_steal_crops()
    {
        return None;
    }
    let [x, y, z] = view.position.map(|axis| axis.floor() as i32);
    let mut raid = if let Some(raid) = mob
        .opaque_data(CROP_RAID)
        .and_then(|raw| serde_json::from_slice::<CropRaid>(&raw).ok())
    {
        raid
    } else {
        let next = mob
            .opaque_data(CROP_SEARCH)
            .and_then(|data| data.try_into().ok())
            .map(i64::from_le_bytes)
            .unwrap_or_default();
        if now < next {
            return None;
        }
        mob.set_opaque_data(CROP_SEARCH, &(now + 200 + random(200) as i64).to_le_bytes());
        let heights = [-1, 0, -2, 1, -3, 2, -4, 3, -5, 4, -6, 5, -7, 6, -8, 7, -9];
        let target = super::pack3_forage::find_tagged(world, Pos { x, y, z }, CROP_TAG, &heights)?;
        CropRaid {
            position: [target.x, target.y, target.z],
            angle_ticks: 0,
            height: 1 + random(3) as u8,
            radius: 1 + random(3) as u8,
            clockwise: random(2) == 0,
            approach: 0,
            pecks: 0,
        }
    };
    let [cx, cy, cz] = raid.position;
    let pos = Pos {
        x: cx,
        y: cy,
        z: cz,
    };
    let center = raid.position.map(|axis| f64::from(axis) + 0.5);
    let circling = raid.angle_ticks <= 200;
    if circling {
        let origin = [
            center[0],
            center[1] + f64::from(raid.height) + 1.,
            center[2],
        ];
        let target = orbit_position(
            origin,
            raid.angle_ticks,
            f64::from(raid.radius),
            raid.clockwise,
        );
        let [x, y, z] = target.map(|axis| axis.floor() as i32);
        if super::pack5::block_at(world, Pos { x, y, z }).is_some_and(|name| {
            matches!(
                name.as_str(),
                "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
            )
        }) {
            ai.stop(mob);
            mobs.set_no_gravity(mob, true);
            fly_toward(mob, view, target.map(|axis| axis.floor() + 0.5), 0.7);
        }
        raid.angle_ticks += 1;
    } else {
        if raid.approach >= 1200 || raid.pecks == 5 {
            if raid.pecks == 5 {
                peck_crop(world, mob, pos, view);
            }
            mob.set_opaque_data(CROP_RAID, &[]);
            return None;
        }
        raid.approach += 1;
        if x == cx && z == cz && (y - cy).abs() <= 2 {
            ai.look_at(mob, center);
            s.anim_tick = 5;
            raid.pecks += 1;
        } else if raid.approach % 12 == 1 {
            ai.walk_to(mob, center, 1.);
        }
    }
    if let Ok(bytes) = serde_json::to_vec(&raid) {
        mob.set_opaque_data(CROP_RAID, &bytes);
    }
    Some(circling)
}

fn fly_toward(mob: Entity<'_>, view: EntityView, target: [f64; 3], speed: f64) {
    let distance = items::distance(view.position, target);
    let mean_size = mob.body().map_or(0.5, |body| {
        (0..3).map(|i| body.max[i] - body.min[i]).sum::<f64>() / 3.
    });
    if distance < mean_size || distance == 0. {
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: view.motion.map(|component| component * 0.5),
            ..Default::default()
        });
    } else {
        let motion = std::array::from_fn(|i| {
            view.motion[i] + (target[i] - view.position[i]) * speed * 0.7 * 0.05 / distance
        });
        let yaw = -motion[0].atan2(motion[2]).to_degrees() as f32;
        mob.change(&EntityChange {
            mask: entities::SET_MOTION | entities::SET_YAW | entities::SET_BODY_YAW,
            motion,
            yaw,
            body_yaw: yaw,
            ..Default::default()
        });
    }
}

fn ground_below(world: World<'_>, mut pos: Pos, include_fluid: bool) -> Option<(Pos, bool)> {
    let floor = world.min_y()?;
    while pos.y > floor {
        let fluid = include_fluid && world.fluid_id(pos)? != "minecraft:empty";
        if fluid || world.block_solid(pos)? {
            return Some((pos, fluid));
        }
        pos.y -= 1;
    }
    None
}

fn clear_flight(world: World<'_>, mob: Entity<'_>, from: [f64; 3], to: [f64; 3]) -> bool {
    let mut eye = from;
    eye[1] += mob.eye_height().unwrap_or(0.4);
    world.clip_colliders(eye, to).is_some_and(|ray| !ray.hit)
}

fn idle_flight_target(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    current: Pos,
    time_flying: i32,
    over_water: bool,
) -> Option<([f64; 3], bool)> {
    let radius = -9.45 - random(24) as f64;
    let offset = f64::from(world.random_float().unwrap_or(0.));
    let angle = f64::from(view.body_yaw).to_radians()
        + 3.15
        + if random(2) == 0 { offset } else { -offset };
    let (sin, cos) = angle.sin_cos();
    let radial = Pos {
        x: (view.position[0] - radius * sin) as i32,
        y: current.y,
        z: (view.position[2] + radius * cos) as i32,
    };
    let (ground, _) = ground_below(world, radial, true)?;
    if time_flying >= 50 && !over_water {
        let (ground, _) = ground_below(world, current, false)?;
        let mut target = perch_position(ground);
        target[1] += 0.5;
        if !clear_flight(world, mob, view.position, target) {
            return None;
        }
        target[1] -= 1.;
        return Some((target, true));
    }
    let height = if current.y - ground.y > 8 {
        4 + random(10)
    } else {
        1 + random(6)
    };
    let mut target = perch_position(ground);
    target[1] += height as f64 - 0.5;
    (items::distance(view.position, target) > 1. && clear_flight(world, mob, view.position, target))
        .then_some((target, false))
}

fn idle_movement(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    state: &Held,
    flight: &mut Option<IdleFlight>,
) -> bool {
    let (Ok(mobs), Ok(ai), Some(age)) = (mobs::require(), mob_ai::require(), mob.age()) else {
        *flight = None;
        return false;
    };
    if state.rest == 1
        || !mobs.passengers(mob).is_empty()
        || mob.vehicle().is_some()
        || mobs.is_in_love(mob) == Some(true)
        || ai.target(mob).is_some()
    {
        *flight = None;
        return false;
    }
    let time_flying = flight.map_or(0, |route| age.saturating_sub(route.start).max(0));
    if view.on_ground && time_flying > 10 {
        *flight = None;
        return false;
    }
    if let Some(route) = *flight
        && (route.landing || items::distance(view.position, route.target).powi(2) > 2.)
    {
        mobs.set_no_gravity(mob, true);
        fly_toward(mob, view, route.target, 1.);
        return true;
    }
    if flight.is_none() && (ai.navigating(mob) || random(30) != 0) {
        return false;
    }
    let current = Pos {
        x: view.position[0].floor() as i32,
        y: view.position[1].floor() as i32,
        z: view.position[2].floor() as i32,
    };
    let over_water = ground_below(world, current, true).is_some_and(|(_, wet)| wet);
    let fly = state.rest == 3
        || over_water
        || if view.on_ground {
            random(2) == 0
        } else {
            random(5) > 0 && time_flying < 200
        };
    if fly {
        let gathering = state.perch.filter(|_| state.rest == 3).and_then(|perch| {
            let origin = [
                f64::from(perch.x),
                f64::from(perch.y) + 2.,
                f64::from(perch.z),
            ];
            let target = orbit_position(
                origin,
                age.rem_euclid(45) as u8,
                4. + random(2) as f64,
                false,
            );
            clear_flight(world, mob, view.position, target).then_some((target, false))
        });
        if let Some((target, landing)) = gathering
            .or_else(|| idle_flight_target(world, mob, view, current, time_flying, over_water))
        {
            ai.stop(mob);
            *flight = Some(IdleFlight {
                start: flight.map_or(age, |route| route.start),
                target,
                landing,
            });
            mobs.set_no_gravity(mob, true);
            fly_toward(mob, view, target, 1.);
            return true;
        }
    } else if let Some(target) = ai.sample_land_pos(mob, 10, 7, None) {
        ai.walk_to(mob, target, 1.);
    }
    *flight = None;
    false
}

fn follow_owner(world: World<'_>, mob: Entity<'_>, view: EntityView, state: &Held) -> bool {
    let (Ok(m), Ok(es), Ok(ai), Some(owner)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        state.owner,
    ) else {
        return false;
    };
    if mob.vehicle().is_some() || ai.target(mob).is_some() || m.is_in_love(mob) == Some(true) {
        return false;
    }
    let Some(owner_id) = m.by_uuid(world, &owner) else {
        return false;
    };
    es.with_entity(world, owner_id, |owner| {
        let Some(view_owner) = owner.view() else {
            return false;
        };
        if m.game_mode(owner) == Some(3) || owner.flags() & entities::ENTITY_ALIVE == 0 {
            return false;
        }
        let saved = mob.data(FOLLOW);
        let distance = items::distance(view.position, view_owner.position);
        if saved.as_ref().is_none_or(Vec::is_empty) && distance < 4. {
            return false;
        }
        let [mut phase, radius, clockwise, mut circling, limit] = saved
            .as_deref()
            .and_then(follow_progress)
            .unwrap_or_else(|| {
                [
                    0,
                    random(200) as u8,
                    random(2) as u8,
                    0,
                    20 + random(100) as u8,
                ]
            });
        let eye = owner.eye_height().unwrap_or(1.62) + 0.2;
        let mut target = view_owner.position;
        let speed = if distance >= 12. {
            if phase.is_multiple_of(10) {
                try_follow_teleport(mob, view_owner.position, ai);
                circling = 0;
            }
            1.
        } else if circling > limit
            && m.passengers(owner)
                .into_iter()
                .filter(|&id| {
                    es.with_entity(world, id, |other| m.kind(other) == Some(CROW))
                        .unwrap_or(false)
                })
                .take(2)
                .count()
                < 2
        {
            if distance < 2.
                && owner.flags() & entities::ENTITY_SNEAKING == 0
                && owner.player_fall_flying() != Some(true)
                && mob.start_riding(owner_id, true)
            {
                ai.stop(mob);
                mob.set_data(FOLLOW, &[]);
                return true;
            }
            0.7
        } else {
            let point =
                orbit_position(target, phase, 1. + f64::from(radius) * 0.01, clockwise != 0);
            let block = Pos {
                x: point[0].floor() as i32,
                y: point[1].floor() as i32,
                z: point[2].floor() as i32,
            };
            if super::pack5::block_at(world, block).is_some_and(|id| {
                matches!(
                    id.as_str(),
                    "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                )
            }) {
                target = point;
            }
            0.7
        };
        target[1] += eye;
        let mut owner_eye = view_owner.position;
        owner_eye[1] += eye;
        ai.stop(mob);
        ai.look_at(mob, owner_eye);
        m.set_no_gravity(mob, true);
        fly_toward(mob, mob.view().unwrap_or(view), target, speed);
        phase = phase.wrapping_add(1) % 90;
        let progress = [phase, radius, clockwise, circling.saturating_add(1), limit];
        let progress = ByteArray::new(progress.into_iter().map(|byte| byte as i8).collect());
        let image = MobNbt::from([("progress".into(), Value::ByteArray(progress))]);
        if let Ok(bytes) = fastnbt::to_bytes(&image) {
            mob.set_data(FOLLOW, &bytes);
        }
        true
    })
    .unwrap_or(false)
}

fn follow_progress(bytes: &[u8]) -> Option<[u8; 5]> {
    let image: MobNbt = fastnbt::from_bytes(bytes).ok()?;
    let Value::ByteArray(progress) = image.get("progress")? else {
        return None;
    };
    let values: &[i8; 5] = (&**progress).try_into().ok()?;
    Some(values.map(|byte| byte as u8))
}

fn ride_owner(world: World<'_>, mob: Entity<'_>, state: &Held) -> bool {
    let (Some(vehicle), Ok(mobs), Ok(entities), Ok(ai)) = (
        mob.vehicle(),
        mobs::require(),
        entities::require(),
        mob_ai::require(),
    ) else {
        return false;
    };
    let valid = entities
        .with_entity(world, vehicle, |owner| {
            let Some(view) = owner.view() else {
                return false;
            };
            if state.owner != mobs.uuid(owner)
                || owner.flags() & entities::ENTITY_ALIVE == 0
                || owner.flags() & entities::ENTITY_SNEAKING != 0
                || owner.player_fall_flying() == Some(true)
                || ai.target(mob).is_some()
            {
                return false;
            }
            let first = mobs.passengers(owner).first() == Some(&mob.id());
            let angle = (f64::from(view.body_yaw) + if first { -90. } else { 90. }).to_radians();
            let (sin, cos) = (std::f64::consts::PI + angle).sin_cos();
            mob.set_position([
                view.position[0] + 0.43 * sin,
                view.position[1] + 1.45,
                view.position[2] + 0.43 * cos,
            ]);
            mob.change(&EntityChange {
                mask: entities::SET_MOTION | entities::SET_HEAD_YAW,
                motion: [0.; 3],
                head_yaw: view.head_yaw,
                ..Default::default()
            });
            true
        })
        .unwrap_or(false);
    if !valid {
        mob.stop_riding();
    }
    valid
}

fn try_follow_teleport(mob: Entity<'_>, owner: [f64; 3], ai: mob_ai::MobAi) {
    let [x, y, z] = owner.map(|coordinate| coordinate.floor() as i32);
    for _ in 0..10 {
        let pos = Pos {
            x: x + random(7) as i32 - 3,
            y: y + random(3) as i32 - 1,
            z: z + random(7) as i32 - 3,
        };
        if (f64::from(pos.x) - owner[0]).abs() < 2. && (f64::from(pos.z) - owner[2]).abs() < 2. {
            continue;
        }
        if ai.land_teleport_clear(mob, pos) {
            mob.set_position([
                f64::from(pos.x) + 0.5,
                f64::from(pos.y),
                f64::from(pos.z) + 0.5,
            ]);
            ai.stop(mob);
            return;
        }
    }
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
        |id| items::tagged("alexsmobs:crow_foodstuffs", id),
    )
}
fn may_pick_up(owned: bool, stack: &[u8]) -> bool {
    owned || food(stack)
}
fn eat_due(ticks: i32, owned: bool, wounded: bool) -> bool {
    ticks > 60 && (!owned || wounded)
}
fn home(world: World<'_>, pos: Pos) -> bool {
    let (Ok(c), Ok(t)) = (content::require(), tags::require()) else {
        return false;
    };
    let mut state = [0];
    world.read(&[pos], &mut state)
        && c.describe_state(state[0]).is_some_and(|s| {
            t.contains(
                "block",
                "alexsmobs:crow_home_blocks",
                s.split('[').next().unwrap_or(&s),
            )
        })
}
fn perch_position(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64 + 1., p.z as f64 + 0.5]
}
fn deposit(world: World<'_>, mob: Entity<'_>, view: EntityView, state: &mut Held) -> bool {
    if state.anim_tick > 0 || state.stack.is_empty() {
        return false;
    }
    let (Ok(entities), Ok(mobs), Ok(ai), Ok(containers), Ok(insertion), Ok(planned), Some(item)) = (
        entities::require(),
        mobs::require(),
        mob_ai::require(),
        containers::require(),
        containers::require_mob_insert(),
        containers::require_mob_planned_insert(),
        state.item(),
    ) else {
        return false;
    };
    let scan = state.animation == 1
        || world.game_time().is_some_and(|now| now % 10 == 0)
        || (ai.idle_ticks(mob).is_some_and(|ticks| ticks < 100) && random(8) == 0);
    if !scan {
        return false;
    }
    let mut nearest = None;
    for id in entities.entities_in(
        world,
        view.position.map(|axis| axis - 16.),
        view.position.map(|axis| axis + 16.),
        mob.id(),
    ) {
        let Some((support, face, position, distance)) = entities
            .with_entity(world, id, |frame| {
                let (support, face, display) = frame.item_frame()?;
                let position = frame.view()?.position;
                (items::item(&display).as_deref() == Some(item.as_str())
                    && (containers.at(world, support, face ^ 1).is_some()
                        || planned.receiver(mob, support, face ^ 1)))
                .then(|| {
                    (
                        support,
                        face,
                        position,
                        items::distance(view.position, position),
                    )
                })
            })
            .flatten()
        else {
            continue;
        };
        if nearest
            .as_ref()
            .is_none_or(|(_, _, _, before)| distance < *before)
        {
            nearest = Some((support, face, position, distance));
        }
    }
    let Some((support, face, position, distance)) = nearest else {
        state.animation = 0;
        return false;
    };
    if distance >= 2. {
        state.animation = 1;
        ai.stop(mob);
        mobs.set_no_gravity(mob, true);
        let mut destination = position;
        if mob.horizontal_collision() == Some(true) {
            destination[1] = view.position[1] + 1.;
        }
        fly_toward(mob, view, destination, 1.);
        return true;
    }
    state.animation = 0;
    let mut after = state.clone();
    after.clear();
    after.anim_tick = 15;
    let (Some(bytes), Some(before)) = (after.encode(), mobs.state(mob)) else {
        return false;
    };
    if planned.receiver(mob, support, face)
        && planned.insert(mob, support, face, &state.stack, &before, &bytes)
    {
        *state = after;
        sync_hand(mob, &[]);
        ai.stop(mob);
        return false;
    }
    let Some(container) = containers.at(world, support, face) else {
        state.anim_tick = 20;
        return false;
    };
    let Some(slots) = container.slots() else {
        return false;
    };
    for slot in 0..slots {
        let expected = container.stack(slot);
        if container
            .insert(slot, &state.stack, true)
            .is_some_and(|remainder| remainder.is_empty())
            && insertion.insert(
                mob,
                support,
                face,
                slot,
                expected.as_deref(),
                &state.stack,
                &before,
                &bytes,
            )
        {
            *state = after;
            sync_hand(mob, &[]);
            ai.stop(mob);
            return false;
        }
    }
    state.anim_tick = 20;
    false
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(mobs), Ok(ai), Some(view)) = (mobs::require(), mob_ai::require(), mob.view()) else {
        return;
    };
    let mut s = Held::load(mob);
    let previous_stack = s.stack.clone();
    s.anim_tick = s.anim_tick.saturating_sub(1).max(0);
    if !s.stack.is_empty() {
        s.ticks = s.ticks.saturating_add(1);
        if eat_due(
            s.ticks,
            s.owner.is_some(),
            mobs.health(mob).is_some_and(|(h, m)| h < m),
        ) && food(&s.stack)
        {
            mobs.heal(mob, 4.);
            super::desert::mob_sound(world, mob, "minecraft:entity.parrot.eat", 1.);
            if s.owner.is_none()
                && s.item()
                    .is_some_and(|id| items::tagged("alexsmobs:crow_tameables", &id))
            {
                items::tame(world, mob, &mut s, random(10) < 3);
                if s.owner.is_some() {
                    s.rest = 1;
                }
            }
            items::finish_food(world, mob, &mut s);
        }
    }
    if s.owner.is_some() {
        s.timer = (s.timer + 1) % 50;
        if s.timer == 0 {
            let p = Pos {
                x: view.position[0].floor() as i32,
                y: view.position[1].floor() as i32 - 1,
                z: view.position[2].floor() as i32,
            };
            if home(world, p) {
                s.perch = Some(p);
                mobs.heal(mob, 1.);
            } else if s.perch.is_some_and(|p| !home(world, p)) {
                s.perch = None;
            }
        }
    }
    let owned = s.owner.is_some();
    let previous_flight = mob
        .opaque_data(IDLE_FLIGHT)
        .and_then(|bytes| serde_json::from_slice::<IdleFlight>(&bytes).ok());
    let mut flight = None;
    let mut flying = false;
    if ride_owner(world, mob, &s) || s.rest == 2 {
        ai.stop(mob);
    } else if s.stack.is_empty()
        && items::pickup_stack(world, mob, &mut s, 16., 1., |b| may_pick_up(owned, b))
    {
    } else if (s.rest == 1 && follow_owner(world, mob, view, &s))
        || (s.rest == 3 && deposit(world, mob, view, &mut s))
    {
        flying = true;
    } else if let Some(crop_flying) = crop_raid(world, mob, view, &mut s) {
        flying = crop_flying;
    } else if previous_flight.is_none()
        && s.rest == 0
        && let Some(p) = s.perch
        && random(120) == 0
    {
        ai.walk_to(mob, perch_position(p), 1.);
    } else {
        flight = previous_flight;
        flying = idle_movement(world, mob, view, &s, &mut flight);
    }
    if flight != previous_flight {
        let bytes = flight
            .and_then(|flight| serde_json::to_vec(&flight).ok())
            .unwrap_or_default();
        mob.set_opaque_data(IDLE_FLIGHT, &bytes);
    }
    if (s.rest != 1 || !flying) && mob.data(FOLLOW).is_some() {
        mob.set_data(FOLLOW, &[]);
    }
    if !flying {
        mobs.set_no_gravity(mob, false);
    }
    if let Ok(p) = mobs::require_presentation() {
        let pose = if s.rest == 2 {
            "sitting"
        } else if flying {
            "flying"
        } else if s.anim_tick > 0 && s.stack.is_empty() {
            "pecking"
        } else {
            ""
        };
        p.set(world, mob, pose, "");
    }
    if s.save(mob) {
        if let Some(owner) = s.owner {
            mobs.update_native_pet(mob, owner, s.rest == 2);
        }
        if s.stack != previous_stack || mob.age() == Some(1) {
            sync_hand(mob, &s.stack);
        }
    }
}

pub(super) fn hurt(world: World<'_>, mob: Entity<'_>) {
    if mob.vehicle().is_some() {
        mob.stop_riding();
    }
    let mut state = Held::load(mob);
    drop_held(world, mob, &mut state);
}

fn drop_held(world: World<'_>, mob: Entity<'_>, state: &mut Held) -> bool {
    let (Ok(stacks), Some(view)) = (stacks::require(), mob.view()) else {
        return false;
    };
    if state.stack.is_empty() {
        return false;
    }
    let mut cleared = state.clone();
    cleared.clear();
    if !cleared.save(mob) {
        return false;
    }
    if stacks
        .spawn(world, view.position, [0.; 3], &state.stack)
        .is_none()
    {
        state.save(mob);
        return false;
    }
    *state = cleared;
    sync_hand(mob, &[]);
    true
}
pub(super) fn travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    (Held::load(mob).rest == 2).then_some([0.; 3])
}
#[derive(Debug, Eq, PartialEq)]
enum CrowUse {
    Fed,
    Release,
    Command,
    Pass,
    Refuse,
}

fn crow_use(
    state: &Held,
    player: Option<[u8; 16]>,
    id: Option<&str>,
    tagged: impl Fn(&str, &str) -> bool,
    feed: impl FnOnce() -> bool,
) -> CrowUse {
    // EntityCrow.mobInteract calls Animal first. Only commands require ownership.
    let breed =
        state.owner.is_some() && id.is_some_and(|item| tagged("alexsmobs:crow_breedables", item));
    if breed && feed() {
        return CrowUse::Fed;
    }
    if !state.stack.is_empty() {
        return CrowUse::Release;
    }
    if breed {
        return CrowUse::Refuse;
    }
    if state.owner.is_some() && state.owner == player && id != Some("minecraft:name_tag") {
        return CrowUse::Command;
    }
    // A pass reaches the parrot carrier. Never let it tame or poison a crow.
    if id.is_some_and(|item| {
        tagged("minecraft:parrot_food", item) || tagged("minecraft:parrot_poisonous_food", item)
    }) {
        return CrowUse::Refuse;
    }
    CrowUse::Pass
}

pub(super) fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(mobs)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let mut s = Held::load(mob);
    let raw_stack = click.stack.read();
    let stack = raw_stack
        .as_deref()
        .and_then(|b| fastnbt::from_bytes::<MobNbt>(b).ok());
    let id = stack.as_ref().and_then(|b| match b.get("id") {
        Some(Value::String(s)) => Some(s.as_str()),
        _ => None,
    });
    let action = crow_use(&s, mobs.uuid(player), id, items::tagged, || {
        mobs.feed_breeding(mob, player, &mut click.stack)
    });
    match action {
        CrowUse::Fed => return UseResult::Success,
        CrowUse::Release => {
            return if drop_held(click.world, mob, &mut s) {
                UseResult::Success
            } else {
                UseResult::Fail
            };
        }
        CrowUse::Pass => return UseResult::Pass,
        CrowUse::Refuse => return UseResult::Fail,
        CrowUse::Command => {}
    }
    s.rest = (s.rest + 1) % 4;
    if raw_stack.as_deref().is_some_and(food)
        && let Some(mut stack) = stack
    {
        stack.insert("count".into(), Value::Int(1));
        let Ok(single) = fastnbt::to_bytes(&stack) else {
            return UseResult::Fail;
        };
        s.stack = single;
        s.ticks = 0;
        if !s.save(mob) {
            return UseResult::Fail;
        }
        sync_hand(mob, &s.stack);
        click.stack.shrink(1);
    } else if !s.save(mob) {
        return UseResult::Fail;
    }
    UseResult::Success
}
pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    containers::require_mob_insert().map_err(|_| RegistrationError::InvalidDefinition)?;
    containers::require_mob_planned_insert().map_err(|_| RegistrationError::InvalidDefinition)?;
    items::register_lifecycle(reg, CROW)
}

#[cfg(test)]
mod crow_food_tests {
    use super::{CrowUse, Held, crow_use};

    const OWNER: Option<[u8; 16]> = Some([1; 16]);
    const GUEST: Option<[u8; 16]> = Some([2; 16]);
    const SEED: Option<&str> = Some("minecraft:pumpkin_seeds");

    fn tagged(tag: &str, item: &str) -> bool {
        match tag {
            "alexsmobs:crow_breedables" => item == "minecraft:pumpkin_seeds",
            "minecraft:parrot_food" => {
                matches!(item, "minecraft:pumpkin_seeds" | "minecraft:wheat_seeds")
            }
            "minecraft:parrot_poisonous_food" => item == "minecraft:cookie",
            _ => false,
        }
    }

    fn unexpected_feed() -> bool {
        panic!("unexpected native breeding attempt")
    }

    #[test]
    fn guest_can_feed_a_tamed_crow_before_any_carried_item_is_released() {
        let state = Held {
            owner: OWNER,
            stack: vec![4, 7, 9],
            rest: 2,
            ..Held::default()
        };
        let mut attempts = 0;
        let action = crow_use(&state, GUEST, SEED, tagged, || {
            attempts += 1;
            true
        });
        assert_eq!(action, CrowUse::Fed);
        assert_eq!(attempts, 1);
        assert_eq!(state.stack, [4, 7, 9]);
        assert_eq!(state.rest, 2);
        assert_eq!(state.owner, OWNER);
        assert_eq!(crow_use(&state, OWNER, SEED, tagged, || true), CrowUse::Fed);
    }

    #[test]
    fn failed_breeding_preserves_the_original_release_priority() {
        let mut state = Held {
            owner: OWNER,
            stack: vec![1],
            ..Held::default()
        };
        assert_eq!(
            crow_use(&state, GUEST, SEED, tagged, || false),
            CrowUse::Release
        );
        state.clear();
        for player in [OWNER, GUEST] {
            assert_eq!(
                crow_use(&state, player, SEED, tagged, || false),
                CrowUse::Refuse
            );
        }
        assert_eq!(crow_use(&state, GUEST, SEED, tagged, || true), CrowUse::Fed);
    }

    #[test]
    fn wild_crows_never_use_parrot_taming_or_cookie_poisoning() {
        let state = Held::default();
        for item in [
            "minecraft:pumpkin_seeds",
            "minecraft:wheat_seeds",
            "minecraft:cookie",
        ] {
            assert_eq!(
                crow_use(&state, GUEST, Some(item), tagged, unexpected_feed),
                CrowUse::Refuse
            );
        }
        assert_eq!(
            crow_use(&state, None, None, tagged, unexpected_feed),
            CrowUse::Pass
        );
    }

    #[test]
    fn commands_and_direct_food_handoffs_remain_owner_only() {
        let state = Held {
            owner: OWNER,
            ..Held::default()
        };
        for item in [None, Some("minecraft:bread"), Some("minecraft:stick")] {
            assert_eq!(
                crow_use(&state, OWNER, item, tagged, unexpected_feed),
                CrowUse::Command
            );
            assert_eq!(
                crow_use(&state, GUEST, item, tagged, unexpected_feed),
                CrowUse::Pass
            );
        }
        let cookie = Some("minecraft:cookie");
        assert_eq!(
            crow_use(&state, GUEST, cookie, tagged, unexpected_feed),
            CrowUse::Refuse
        );
        assert_eq!(
            crow_use(&state, OWNER, cookie, tagged, unexpected_feed),
            CrowUse::Command
        );
        let name = Some("minecraft:name_tag");
        assert_eq!(
            crow_use(&state, OWNER, name, tagged, unexpected_feed),
            CrowUse::Pass
        );
    }

    #[test]
    fn replacement_breeding_tag_controls_the_native_attempt() {
        let state = Held {
            owner: OWNER,
            ..Held::default()
        };
        let replaced = |tag: &str, item: &str| {
            if tag == "alexsmobs:crow_breedables" {
                item == "minecraft:carrot"
            } else {
                tagged(tag, item)
            }
        };
        assert_eq!(
            crow_use(&state, GUEST, SEED, replaced, unexpected_feed),
            CrowUse::Refuse
        );
        let carrot = Some("minecraft:carrot");
        assert_eq!(
            crow_use(&state, GUEST, carrot, replaced, || true),
            CrowUse::Fed
        );
    }
}
