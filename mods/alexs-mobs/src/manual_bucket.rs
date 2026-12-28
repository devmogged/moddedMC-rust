//! Journalled hand-off for animal buckets with species-specific state or placement.
//! Keep only the species' portable state, not a stale route, shot, vehicle or target.
use crate::MobNbt;
use fastnbt::{ByteArray, IntArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, content, effects,
    entities::{self, EntitiesExtension},
    fluid_world,
    interaction::{self, InteractionExtension, UseMob, UseOnBlock, UseResult},
    mobs::{self, Mob},
};
use serde::{Serialize, de::DeserializeOwned};

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    interaction::require_mob_containers()?;
    interaction::require()?.require_extension(InteractionExtension::CaptureMob)?;
    entities::require()?.require_extension(EntitiesExtension::MayBuild)?;
    fluid_world::require()?;
    mobs::require_storage()?;
    mobs::require_clone()?;
    Ok(())
}

/// Keep the exact clicked hand for Survival (including offhand or stacked
/// empty buckets). MobContainers always consumes one, so Creative uses
/// inventory capture where supported, or gives the result for its offhand.
pub(super) fn capture(click: &mut UseMob<'_>, encode: fn(&[u8]) -> Option<Vec<u8>>) -> bool {
    let (Some(mob), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return false;
    };
    let Some(view) = mob.view() else { return false };
    if click.stack.count() == 0 || !m.health(mob).is_some_and(|(hp, _)| hp > 0.) {
        return false;
    }
    let accepted = if !click.creative {
        interaction::require_mob_containers().is_ok_and(|api| api.capture(click, encode))
    } else if click.main_hand {
        // Do not retry a refused transaction via a second, non-atomic path.
        click.capture_to_inventory(encode)
    } else {
        // CaptureMob v1 only accepts main hand. Keep the offhand water
        // bucket rather than charging a Creative player one container.
        mobs::require_storage()
            .ok()
            .and_then(|api| api.save(mob))
            .and_then(|root| encode(&root))
            .is_some_and(|bucket| click.give(&bucket) && mob.discard())
    };
    if accepted && let Ok(fx) = effects::require() {
        fx.play_sound(
            click.world,
            view.position,
            "minecraft:item.bucket.fill_fish",
            effects::SOUND_NEUTRAL,
            1.,
            1.,
        );
        fx.emit_game_event(
            click.world,
            "minecraft:entity_interact",
            view.position,
            Some(player.id()),
        );
    }
    accepted
}

fn compound(value: Option<&Value>) -> Option<&MobNbt> {
    if let Value::Compound(fields) = value? {
        Some(fields)
    } else {
        None
    }
}

fn portable(root: &MobNbt) -> MobNbt {
    ["UUID", "Health", "Age", "NoAI"]
        .into_iter()
        .filter_map(|key| root.get(key).map(|v| (key.to_owned(), v.clone())))
        .collect()
}

/// The only input to a Survival encoder is the host's checkpointed mob,
/// not a previously read entity or a cached inventory snapshot.
pub(super) fn filled<T: Serialize + DeserializeOwned + Default>(
    record: &[u8],
    mob: &Mob<'_>,
    key: &str,
    prepare: impl FnOnce(T) -> Option<(&'static str, T)>,
) -> Option<Vec<u8>> {
    let root: MobNbt = fastnbt::from_bytes(record).ok()?;
    let namespace = compound(compound(root.get("data"))?.get("moddedmc"))?;
    if root.get("id")? != &Value::String(mob.carrier.into())
        || namespace.get("mob")? != &Value::String(mob.id.into())
    {
        return None;
    }
    let state = match namespace.get("state") {
        None => T::default(),
        Some(Value::ByteArray(bytes)) if bytes.is_empty() => T::default(),
        Some(Value::ByteArray(bytes)) => {
            let state: Vec<_> = bytes.iter().map(|b| *b as u8).collect();
            serde_json::from_slice(&state).ok()?
        }
        _ => return None,
    };
    let (id, state) = prepare(state)?;
    let serialized = serde_json::to_string(&state).ok()?;
    // NBT strings use a 16-bit byte count. These species encode ASCII
    // field names and numeric state, including serialized catfish cargo.
    if serialized.len() > usize::from(u16::MAX) {
        return None;
    }
    let mut components = MobNbt::from([
        (
            "minecraft:bucket_entity_data".into(),
            Value::Compound(portable(&root)),
        ),
        (
            "minecraft:custom_data".into(),
            Value::Compound(MobNbt::from([(key.into(), Value::String(serialized))])),
        ),
    ]);
    if let Some(name) = root.get("CustomName") {
        components.insert("minecraft:custom_name".into(), name.clone());
    }
    fastnbt::to_bytes(&MobNbt::from([
        ("id".into(), Value::String(id.into())),
        ("count".into(), Value::Int(1)),
        ("components".into(), Value::Compound(components)),
    ]))
    .ok()
}

pub(super) fn restored<T: Serialize + DeserializeOwned + Default>(
    stack: &[u8],
    mob: &Mob<'_>,
    key: &str,
    prepare: impl FnOnce(&mut T, &mut MobNbt) -> Option<()>,
) -> Option<Vec<u8>> {
    let stack: MobNbt = fastnbt::from_bytes(stack).ok()?;
    let empty = MobNbt::new();
    // Missing data is a fresh bucket. Present but invalid data must not
    // materialize a fresh animal and consume the player's original stack.
    fn fields<'a>(value: Option<&'a Value>, empty: &'a MobNbt) -> Option<&'a MobNbt> {
        if value.is_some() {
            compound(value)
        } else {
            Some(empty)
        }
    }
    let components = fields(stack.get("components"), &empty)?;
    let custom = fields(components.get("minecraft:custom_data"), &empty)?;
    let mut state = match custom.get(key) {
        None => T::default(),
        Some(Value::String(saved)) => serde_json::from_str(saved).ok()?,
        _ => return None,
    };
    let mut root = portable(fields(
        components.get("minecraft:bucket_entity_data"),
        &empty,
    )?);
    prepare(&mut state, &mut root)?;
    let bytes: Vec<_> = serde_json::to_vec(&state)
        .ok()?
        .into_iter()
        .map(|b| b as i8)
        .collect();
    if bytes.len() > mobs::MAX_STATE {
        return None;
    }
    if let Some(name) = components.get("minecraft:custom_name") {
        root.insert("CustomName".into(), name.clone());
    }
    let max = mob
        .attributes
        .iter()
        .find(|(id, _)| *id == "minecraft:max_health")?
        .1 as f32;
    match root.entry("Health".into()).or_insert(Value::Float(max)) {
        Value::Float(h) if h.is_finite() && *h > 0. => *h = h.min(max),
        _ => return None,
    }
    root.insert("PersistenceRequired".into(), Value::Byte(1));
    root.insert("id".into(), Value::String(mob.carrier.into()));
    root.insert(
        "attributes".into(),
        Value::List(
            mob.attributes
                .iter()
                .map(|(id, base)| fastnbt::nbt!({"id": *id, "base": *base}))
                .collect(),
        ),
    );
    root.insert(
        "data".into(),
        fastnbt::nbt!({"moddedmc":{
            "mob": mob.id, "state": Value::ByteArray(ByteArray::new(bytes))
        }}),
    );

    if root.contains_key("UUID") {
        // Container release rejects a live, dormant or pending duplicate.
        return fastnbt::to_bytes(&root).ok();
    }
    // Legacy item data and fresh creative-tab buckets have no saved identity.
    // The nil UUID remains private to this template. Only publish a host-assigned UUID.
    root.insert("UUID".into(), Value::IntArray(IntArray::new(vec![0; 4])));
    let template = fastnbt::to_bytes(&root).ok()?;
    mobs::require_clone()
        .ok()?
        .snapshot(mob.id, &template, [0; 16])
        .map(|(_, nbt)| nbt)
}

/// Water buckets place a source; the Cosmic Cod uses an *empty* bucket.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Medium {
    Water,
    Air,
}

fn adjacent(p: Pos, face: u8) -> Option<Pos> {
    let [dx, dy, dz] = *[
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(usize::from(face))?;
    Some(Pos {
        x: p.x.checked_add(dx)?,
        y: p.y.checked_add(dy)?,
        z: p.z.checked_add(dz)?,
    })
}

fn liquid(cell: &fluid_world::FluidCell) -> bool {
    cell.liquid_block && cell.fluid.as_deref() == Some("minecraft:water")
}

pub(super) fn release<T: Serialize + DeserializeOwned + Default>(
    click: &mut UseOnBlock<'_>,
    mob: &Mob<'_>,
    key: &str,
    medium: Medium,
    prepare: impl FnOnce(&mut T, &mut MobNbt) -> Option<()>,
) -> UseResult {
    let (Some(player), Some(stack), Ok(api), Ok(fluids), Ok(content), Ok(empty)) = (
        click.player,
        click.stack.read(),
        interaction::require_mob_containers(),
        fluid_world::require(),
        content::require(),
        fastnbt::to_bytes(&fastnbt::nbt!({"id":"minecraft:bucket","count":1})),
    ) else {
        return UseResult::Fail;
    };
    if click.stack.count() != 1 || !player.may_build() {
        return UseResult::Fail;
    }
    let world = click.world;
    let Some(clicked) = fluids.inspect(world, click.position) else {
        return UseResult::Fail;
    };
    let (pos, cell) = if medium == Medium::Water
        && (liquid(&clicked) || (clicked.has_waterlogged_property && !clicked.waterlogged))
    {
        (click.position, clicked)
    } else {
        let Some(pos) = adjacent(click.position, click.face) else {
            return UseResult::Fail;
        };
        let Some(cell) = fluids.inspect(world, pos) else {
            return UseResult::Fail;
        };
        (pos, cell)
    };
    let Some(state) = content.describe_state(cell.state) else {
        return UseResult::Fail;
    };
    let air = matches!(
        state.as_str(),
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    );
    let change = if medium == Medium::Air {
        // ItemCosmicCodBucket ignores fluids when targeting and leaves the cell intact.
        (air || liquid(&cell)).then_some(cell.state)
    } else if cell.has_waterlogged_property && !cell.waterlogged {
        content.state(&state.replace("waterlogged=false", "waterlogged=true"))
    } else if air || liquid(&cell) {
        content.state("minecraft:water[level=0]")
    } else {
        None
    };
    let Some(placed) = change else {
        return UseResult::Fail;
    };
    let Some(saved) = restored(&stack, mob, key, prepare) else {
        return UseResult::Fail;
    };
    let evaporates = medium == Medium::Water && fluids.water_evaporates(world, pos);
    let changed = !evaporates && placed != cell.state;
    let at = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ];
    // The host journals the exact hand + animal. Water is a separate block
    // operation; undo only our own write on ordinary publication rejection.
    if changed && !super::replace_block(world, pos, cell.state, placed) {
        return UseResult::Fail;
    }
    if api.release(click, mob.id, &saved, at, &empty).is_none() {
        if changed {
            super::replace_block(world, pos, placed, cell.state);
        }
        return UseResult::Fail;
    }
    if let Ok(fx) = effects::require() {
        if medium == Medium::Water {
            let sound = if evaporates {
                "minecraft:block.fire.extinguish"
            } else {
                "minecraft:item.bucket.empty_fish"
            };
            fx.play_sound(world, at, sound, effects::SOUND_NEUTRAL, 1., 1.);
        }
        fx.emit_game_event(world, "minecraft:entity_place", at, Some(player.id()));
    }
    UseResult::Consume
}
