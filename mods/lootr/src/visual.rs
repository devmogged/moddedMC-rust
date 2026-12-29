//! Keep viewer identity and saved inventory data on the server.
use super::*;
use moddedmc_api::{
    Pos,
    abi::{CollisionBox, CollisionContext},
};

pub(super) fn viewer(actor: Entity<'_>, _mode: u8) -> Option<[u8; 16]> {
    inventory_owner(API.get()?.mobs, actor, POLICY.get()?.team_loot)
}

pub(super) fn publish(
    runtime: Runtime,
    world: World<'_>,
    pos: Pos,
    chest: &ChestData,
    archive: Option<&state::Archive>,
) {
    publish_inner(runtime, world, pos, chest, archive, None);
}

pub(super) fn wobble(
    runtime: Runtime,
    world: World<'_>,
    pos: Pos,
    chest: &ChestData,
    archive: &state::Archive,
) {
    publish_inner(runtime, world, pos, chest, Some(archive), clock(world));
}

pub(super) fn pot_break(runtime: Runtime, world: World<'_>, pos: Pos, actor: Entity<'_>) {
    let Some(presentation) = runtime.api.presentation else {
        return;
    };
    let actor = actor.id();
    for id in runtime.api.entities.players(world) {
        let snapshot = if id == actor {
            r#"{"pot_break":true}"#
        } else {
            r#"{"pot_break":false}"#
        };
        runtime.api.entities.with_entity(world, id, |viewer| {
            presentation.send(world, pos, viewer, snapshot);
        });
    }
}

fn publish_inner(
    runtime: Runtime,
    world: World<'_>,
    pos: Pos,
    chest: &ChestData,
    archive: Option<&state::Archive>,
    wobble: Option<i64>,
) {
    let Some(presentation) = runtime.api.presentation else {
        return;
    };
    let mut states = [0];
    if !world.read(&[pos], &mut states) {
        return;
    }
    let Some((kind, facing)) = variants::appearance(runtime.api.content, states[0]) else {
        return;
    };
    let native = if kind.pot() {
        let Some(snapshot) = world.entity_snapshot(pos) else {
            return;
        };
        let sherds = pot::sherd_visuals(&snapshot.nbt);
        format!(
            r#","facing":{facing},"pot_sherds":["{}","{}","{}","{}"],"pot_wobble":{}"#,
            sherds[0],
            sherds[1],
            sherds[2],
            sherds[3],
            wobble.unwrap_or(-1),
        )
    } else if kind.shulker() {
        let open = runtime.api.openers.count(world, pos) != 0;
        format!(r#","facing":{facing},"shulker_open":{open}"#)
    } else if kind.chest() {
        let open = runtime.api.openers.count(world, pos) != 0;
        format!(r#","facing":{facing},"chest_open":{open}"#)
    } else if kind.barrel() {
        let open = runtime.api.openers.count(world, pos) != 0;
        format!(r#","facing":{facing},"barrel_open":{open}"#)
    } else {
        String::new()
    };
    if !chest.protected() && native.is_empty() {
        return;
    }
    let site = world.dimension_id().map(|dimension| state::Site {
        dimension: dimension.into(),
        position: position(pos),
    });
    let archive = archive.filter(|archive| {
        site.as_ref()
            .is_some_and(|site| archive.site_available(&chest.id, site))
    });
    let audience = archive.map_or_else(Vec::new, |archive| {
        archive
            .visual_owners(&chest.id)
            .filter_map(admin::uuid)
            .collect()
    });
    if kind.pot() {
        pot::record_owners(world, pos, &audience);
    }
    let schedule = archive.and_then(|archive| archive.schedule(&chest.id));
    let decay = schedule.is_some_and(|schedule| schedule.decay_at.is_some());
    let refresh = schedule.is_some_and(|schedule| schedule.refresh_at.is_some());
    let marker = if chest.protected() {
        r#","claim_marker":"available""#
    } else {
        ""
    };
    let public = format!(r#"{{"decay":{decay}{marker}{native}}}"#);
    let selected =
        format!(r#"{{"claim_marker":"claimed","decay":{decay},"refresh":{refresh}{native}}}"#);
    presentation.publish(world, pos, 64, [&public, &selected], &audience, 0);
}

#[derive(Clone, Copy, Default)]
struct Lid {
    progress: u8,
    open: bool,
    shape_state: Option<u32>,
}

static HAS_LIDS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static LIDS: LazyLock<Mutex<HashMap<String, HashMap<Pos, Lid>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

type LidShapes = HashMap<Pos, (u32, CollisionBox)>;
static SHULKER_SHAPES: LazyLock<std::sync::RwLock<HashMap<usize, LidShapes>>> =
    LazyLock::new(|| std::sync::RwLock::new(HashMap::new()));

pub(super) fn register_shulker_shape(
    content: content::Content,
    registry: &mut Registry<'_>,
    selector: &str,
    properties: &str,
) -> Result<(), RegistrationError> {
    let face = match properties {
        "facing=down" => 0,
        "facing=up" => 1,
        "facing=north" => 2,
        "facing=south" => 3,
        "facing=west" => 4,
        "facing=east" => 5,
        _ => return Err(RegistrationError::InvalidDefinition),
    };
    let full = shulker_shape(face, 0);
    content.set_state_shapes(
        registry,
        selector,
        &[full],
        &[full],
        Some(shulker_collision),
    )?;
    content.set_collision_envelope(registry, selector, &shulker_shape(face, 10))
}

unsafe extern "C" fn shulker_collision(
    context: *const CollisionContext,
    out: *mut CollisionBox,
    capacity: usize,
) -> usize {
    // SAFETY: the host lends this context and writable output for the callback.
    let Some(context) = (unsafe { context.as_ref() }) else {
        return usize::MAX;
    };
    if capacity == 0 || out.is_null() {
        return usize::MAX;
    }
    let shape = SHULKER_SHAPES.read().ok().and_then(|worlds| {
        let (state, shape) = *worlds
            .get(&(context.world as usize))?
            .get(&context.position)?;
        (state == context.state).then_some(shape)
    });
    let Some(shape) = shape else {
        return usize::MAX;
    };
    // SAFETY: the host supplied a non-null buffer with at least one slot.
    unsafe { out.write(shape) };
    1
}

fn set_shulker_shape(world: World<'_>, pos: Pos, state: u32, face: u8, progress: u8) {
    if let Ok(mut worlds) = SHULKER_SHAPES.write() {
        let key = world.as_raw() as usize;
        if progress == 0 {
            if let Some(shapes) = worlds.get_mut(&key) {
                shapes.remove(&pos);
            }
        } else {
            worlds
                .entry(key)
                .or_default()
                .insert(pos, (state, shulker_shape(face, progress)));
        }
    }
}

fn lid_axis(face: u8) -> usize {
    match face {
        0 | 1 => 1,
        2 | 3 => 2,
        _ => 0,
    }
}

fn shulker_shape(face: u8, progress: u8) -> CollisionBox {
    let axis = lid_axis(face);
    let extent = f64::from(progress) / 20.0;
    let mut shape = CollisionBox {
        min: [0.; 3],
        max: [1.; 3],
    };
    if face & 1 == 0 {
        shape.min[axis] -= extent;
    } else {
        shape.max[axis] += extent;
    }
    shape
}

pub(super) fn watch_lid(world: World<'_>, pos: Pos) {
    if let (Some(dimension), Ok(mut lids)) = (world.dimension_id(), LIDS.lock()) {
        lids.entry(dimension.into())
            .or_default()
            .entry(pos)
            .or_default();
        HAS_LIDS.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

pub(super) fn tick_lids(runtime: Runtime, world: World<'_>, dimension: &str) {
    if !HAS_LIDS.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let Some(mut entries) = LIDS.lock().ok().and_then(|mut lids| {
        let removed = lids.remove(dimension);
        HAS_LIDS.store(!lids.is_empty(), std::sync::atomic::Ordering::Relaxed);
        removed
    }) else {
        return;
    };
    entries.retain(|pos, lid| {
        let mut states = [0];
        if !world.read(&[*pos], &mut states) {
            set_shulker_shape(world, *pos, 0, 0, 0);
            return false;
        }
        let Some((kind, face)) = variants::appearance(runtime.api.content, states[0]) else {
            set_shulker_shape(world, *pos, 0, 0, 0);
            return false;
        };
        if !kind.shulker() && !kind.chest() && !kind.barrel() {
            return false;
        }
        let open = runtime.api.openers.count(world, *pos) != 0;
        if lid.open != open {
            lid.open = open;
            let sound = match (kind.shulker(), kind.barrel(), open) {
                (true, _, true) => "minecraft:block.shulker_box.open",
                (true, _, false) => "minecraft:block.shulker_box.close",
                (_, true, true) => "minecraft:block.barrel.open",
                (_, true, false) => "minecraft:block.barrel.close",
                (_, _, true) => "minecraft:block.chest.open",
                (_, _, false) => "minecraft:block.chest.close",
            };
            let centre = [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 0.5,
                f64::from(pos.z) + 0.5,
            ];
            runtime.api.effects.play_sound(
                world,
                centre,
                sound,
                4,
                0.5,
                0.9 + rand::random::<f32>() * 0.1,
            );
            if let Some(snapshot) = world.entity_snapshot(*pos)
                && let Ok(chest) = fastnbt::from_bytes::<ChestData>(&snapshot.nbt)
            {
                let archive = shards::shard_for(&chest.id).and_then(|i| archive(runtime, world, i));
                publish(
                    runtime,
                    world,
                    *pos,
                    &chest,
                    archive.as_ref().map(|shard| &shard.archive),
                );
            }
        }
        if kind.barrel() {
            return open;
        }
        let previous = lid.progress;
        if lid.open && lid.progress < 10 {
            if kind.shulker() {
                push(runtime, world, *pos, face, lid.progress);
            }
            lid.progress += 1;
        } else if !lid.open {
            lid.progress = lid.progress.saturating_sub(1);
        }
        let shape_state = kind.shulker().then_some(states[0]);
        if shape_state != lid.shape_state || (shape_state.is_some() && previous != lid.progress) {
            lid.shape_state = shape_state;
            set_shulker_shape(
                world,
                *pos,
                states[0],
                face,
                shape_state.map_or(0, |_| lid.progress),
            );
        }
        lid.open || lid.progress != 0
    });
    if !entries.is_empty()
        && let Ok(mut lids) = LIDS.lock()
    {
        // Keep the sampled progress if another viewer opened while this tick ran.
        lids.entry(dimension.into()).or_default().extend(entries);
        HAS_LIDS.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

fn push(runtime: Runtime, world: World<'_>, pos: Pos, face: u8, progress: u8) {
    let axis = lid_axis(face);
    let positive = face & 1 != 0;
    let previous = f64::from(progress) / 20.0;
    let current = f64::from(progress + 1) / 20.0;
    let mut min = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
    let mut max = [min[0] + 1.0, min[1] + 1.0, min[2] + 1.0];
    if positive {
        min[axis] = max[axis] + previous;
        max[axis] += current;
    } else {
        max[axis] = min[axis] - previous;
        min[axis] -= current;
    }
    let entities = runtime.api.entities;
    for id in entities.entities_matching(
        world,
        min,
        max,
        -1,
        moddedmc_api::abi::ENTITY_PUSH_IGNORED | moddedmc_api::abi::ENTITY_NO_PHYSICS,
    ) {
        entities.with_entity(world, id, |entity| {
            if entity.flags()
                & (moddedmc_api::abi::ENTITY_PUSH_IGNORED | moddedmc_api::abi::ENTITY_NO_PHYSICS)
                != 0
            {
                return;
            }
            let Some(body) = entity.body() else { return };
            let mut delta = [0.; 3];
            delta[axis] = if positive {
                max[axis] - body.min[axis] + 0.01
            } else {
                min[axis] - body.max[axis] - 0.01
            };
            entity.move_by(delta);
        });
    }
}
