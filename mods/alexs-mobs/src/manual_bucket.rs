//! Journalled capture and release for animals whose carrier is not a native bucketable fish.
//! Keep only the species' portable state, not a stale route, shot, vehicle or target.
use crate::MobNbt;
use fastnbt::{ByteArray, IntArray, Value};
use moddedmc_api::{
    InterfaceUnavailable,
    interaction::{self, UseMob, UseOnBlock},
    mobs::{self, Mob},
};
use serde::{Serialize, de::DeserializeOwned};

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    interaction::require_mob_containers()?;
    mobs::require_storage()?;
    mobs::require_clone()?;
    Ok(())
}

/// Survival consumes exactly the clicked container, even when the inventory
/// is full. Creative bucket pickup keeps the original container. The native
/// capture transaction always consumes one, so do not invoke it for Creative.
pub(super) fn capture(click: &mut UseMob<'_>, encode: fn(&[u8]) -> Option<Vec<u8>>) -> bool {
    if !click.creative {
        return interaction::require_mob_containers().is_ok_and(|api| api.capture(click, encode));
    }
    let Some(mob) = click.mob else { return false };
    mobs::require_storage()
        .ok()
        .and_then(|api| api.save(mob))
        .and_then(|root| encode(&root))
        .is_some_and(|bucket| click.give(&bucket) && mob.discard())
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
    let mut components = MobNbt::from([
        (
            "minecraft:bucket_entity_data".into(),
            Value::Compound(portable(&root)),
        ),
        (
            "minecraft:custom_data".into(),
            Value::Compound(MobNbt::from([(
                key.into(),
                Value::String(serde_json::to_string(&state).ok()?),
            )])),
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

fn restored<T: Serialize + DeserializeOwned + Default>(
    stack: &[u8],
    mob: &Mob<'_>,
    key: &str,
    prepare: impl FnOnce(&mut T, &mut MobNbt) -> Option<()>,
) -> Option<Vec<u8>> {
    let stack: MobNbt = fastnbt::from_bytes(stack).ok()?;
    let empty = MobNbt::new();
    let components = compound(stack.get("components")).unwrap_or(&empty);
    let custom = compound(components.get("minecraft:custom_data"));
    let mut state = match custom.and_then(|fields| fields.get(key)) {
        None => T::default(),
        Some(Value::String(saved)) => serde_json::from_str(saved).ok()?,
        _ => return None,
    };
    let mut root =
        portable(compound(components.get("minecraft:bucket_entity_data")).unwrap_or(&empty));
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

pub(super) fn release<T: Serialize + DeserializeOwned + Default>(
    click: &mut UseOnBlock<'_>,
    mob: &Mob<'_>,
    key: &str,
    at: [f64; 3],
    prepare: impl FnOnce(&mut T, &mut MobNbt) -> Option<()>,
) -> bool {
    let (Some(stack), Ok(api), Ok(empty)) = (
        click.stack.read(),
        interaction::require_mob_containers(),
        fastnbt::to_bytes(&fastnbt::nbt!({"id":"minecraft:bucket","count":1})),
    ) else {
        return false;
    };
    restored(&stack, mob, key, prepare)
        .is_some_and(|saved| api.release(click, mob.id, &saved, at, &empty).is_some())
}
