//! Dragon binders share the same ownership and storage rules.

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::{IntArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    entities::Entity,
    interaction::{self, MobContainers, UseItem, UseMob, UseOnBlock, UseResult},
    items::{Item, ItemDefaults},
    mobs::{self, MobStorage},
};

use crate::{ENTITIES, MOBS, flight, taming};

type Compound = HashMap<String, Value>;

struct Binder {
    item: &'static str,
    dragon: &'static str,
    name: &'static str,
    field: &'static str,
    flavor: &'static str,
    flying: bool,
}

const BINDERS: &[Binder] = &[
    Binder {
        item: "raevyx_binder",
        dragon: "saintsdragons:raevyx",
        name: "Raevyx",
        field: "RaevyxData",
        flavor: "Holds the storm at bay. For now.",
        flying: true,
    },
    Binder {
        item: "cindervane_binder",
        dragon: "saintsdragons:cindervane",
        name: "Cindervane",
        field: "CindervaneData",
        flavor: "The wind hums within, restless yet graceful.",
        flying: true,
    },
    Binder {
        item: "stegonaut_binder",
        dragon: "saintsdragons:stegonaut",
        name: "Stegonaut",
        field: "StegonautData",
        flavor: "A steadfast core. You feel protected.",
        flying: false,
    },
    Binder {
        item: "varasuchus_binder",
        dragon: "saintsdragons:varasuchus",
        name: "Varasuchus",
        field: "VarasuchusData",
        flavor: "Strength radiates quietly within.",
        flying: false,
    },
    Binder {
        item: "ignivorus_binder",
        dragon: "saintsdragons:ignivorus",
        name: "Ignivorus",
        field: "IgnivorusData",
        flavor: "Seals the fury of the living inferno until called.",
        flying: true,
    },
    Binder {
        item: "volitans_binder",
        dragon: "saintsdragons:volitans",
        name: "Volitans",
        field: "VolitansData",
        flavor: "You hear the sound of the ocean waves.",
        flying: true,
    },
    Binder {
        item: "nulljaw_binder",
        dragon: "saintsdragons:nulljaw",
        name: "Nulljaw",
        field: "NulljawData",
        flavor: "A quiet pull toward the void.",
        flying: false,
    },
    Binder {
        item: "atroxiia_binder",
        dragon: "saintsdragons:atroxiia",
        name: "Atroxiia",
        field: "AtroxiiaData",
        flavor: "Winter waits within, silent and unyielding.",
        flying: false,
    },
    Binder {
        item: "hakuguma_binder",
        dragon: "saintsdragons:hakuguma",
        name: "Hakuguma",
        field: "HakugumaData",
        flavor: "A winter den, quiet until called.",
        flying: false,
    },
    Binder {
        item: "sylvestria_binder",
        dragon: "saintsdragons:sylvestria",
        name: "Sylvestria",
        field: "SylvestriaData",
        flavor: "A quiet refuge for a spirit of the forest.",
        flying: true,
    },
];

const AIR_RELEASE: &str = "saintsdragons:binder_air_release";
static CONTAINERS: OnceLock<MobContainers> = OnceLock::new();
static SINGLE_USE_CONTAINERS: OnceLock<MobContainers> = OnceLock::new();
static STORAGE: OnceLock<MobStorage> = OnceLock::new();
// A pair of clicks from different players can otherwise target the same captured UUID.
static TRANSFER: Mutex<()> = Mutex::new(());
// shortcut: suppress the stock client's follow-up UseItem packet until it predicts binder use.
const CLICK_COOLDOWN: u32 = 2;

impl Binder {
    fn display(&self) -> String {
        format!("{} Binder", self.name)
    }

    // Nulljaw.canBeBound explicitly excludes babies, unlike the other dragon species.
    fn allows_age(&self, juvenile: bool) -> bool {
        self.dragon != "saintsdragons:nulljaw" || !juvenile
    }

    fn lore(&self, name: Option<&str>) -> Value {
        let hint = if self.flying {
            "Right-click on ground or into open air to release the bound dragon"
        } else {
            "Right-click on ground to release the bound creature"
        };
        Value::List(vec![
            Value::String(self.flavor.into()),
            Value::String(name.map_or_else(|| "Empty".into(), |name| format!("Contains: {name}"))),
            Value::String(
                name.map_or("Right-click on a tamed creature to bind it", |_| hint)
                    .into(),
            ),
        ])
    }
}

pub fn start() -> Result<(), InterfaceUnavailable> {
    let _ = CONTAINERS.set(interaction::require_mob_containers()?);
    // Keep ordinary Survival and Adventure usable on hosts that predate the optional tail.
    if let Ok(single_use) = interaction::require_single_use_mob_containers() {
        let _ = SINGLE_USE_CONTAINERS.set(single_use);
    }
    let _ = STORAGE.set(mobs::require_storage()?);
    moddedmc_api::entities::require()?
        .require_extension(moddedmc_api::entities::EntitiesExtension::ItemDestroyed)?;
    Ok(())
}

pub fn register(defaults: ItemDefaults, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    ENTITIES
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .on_item_destroyed(reg, destroyed)?;
    for binder in BINDERS {
        let carrier = "minecraft:paper";
        let stack = fastnbt::to_bytes(&Compound::from([
            ("id".into(), Value::String(carrier.into())),
            (
                "components".into(),
                Value::Compound(Compound::from([
                    ("minecraft:max_stack_size".into(), Value::Int(1)),
                    ("minecraft:lore".into(), binder.lore(None)),
                ])),
            ),
        ]))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        let model = format!("saintsdragons:item/{}", binder.item);
        defaults.add_item(
            reg,
            &Item {
                id: &format!("saintsdragons:{}", binder.item),
                display_name: &binder.display(),
                carrier,
                model: if cfg!(feature = "original-assets") {
                    &model
                } else {
                    "minecraft:item/echo_shard"
                },
            },
            &stack,
        )?;
    }
    Ok(())
}

pub fn names() -> impl Iterator<Item = (&'static str, String)> {
    BINDERS.iter().map(|binder| (binder.item, binder.display()))
}

fn find(item: &str) -> Option<&'static Binder> {
    let path = item.strip_prefix("saintsdragons:")?;
    BINDERS.iter().find(|binder| binder.item == path)
}

fn nested<'a>(map: &'a mut Compound, key: &str) -> Option<&'a mut Compound> {
    match map
        .entry(key.to_owned())
        .or_insert_with(|| Value::Compound(Compound::new()))
    {
        Value::Compound(map) => Some(map),
        _ => None,
    }
}

fn uuid(value: [u8; 16]) -> Value {
    Value::IntArray(IntArray::new(
        value
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(i32::from_be_bytes)
            .collect(),
    ))
}

fn read_uuid(value: &Value) -> Option<[u8; 16]> {
    let Value::IntArray(words) = value else {
        return None;
    };
    let words: &[i32; 4] = (&words[..]).try_into().ok()?;
    let mut bytes = [0; 16];
    for (chunk, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        chunk.copy_from_slice(&word.to_be_bytes());
    }
    Some(bytes)
}

fn destroyed_identity(bytes: &[u8]) -> Option<([u8; 16], [u8; 16])> {
    let stack: Compound = fastnbt::from_bytes(bytes).ok()?;
    let Value::String(item) = stack.get("id")? else {
        return None;
    };
    let binder = find(item)?;
    let Value::Compound(components) = stack.get("components")? else {
        return None;
    };
    let Value::Compound(custom) = components.get("minecraft:custom_data")? else {
        return None;
    };
    if custom.get("IsBound") != Some(&Value::Byte(1)) {
        return None;
    }
    let dragon = custom.get("BoundDragonUUID")?;
    let Value::Compound(saved) = custom.get(binder.field)? else {
        return None;
    };
    if saved.get("UUID") != Some(dragon) {
        return None;
    }
    Some((
        read_uuid(custom.get("BoundOwnerUUID")?)?,
        read_uuid(dragon)?,
    ))
}

/// BinderComponentUtil.handleDestroyedBoundBinder.
fn destroyed(world: World<'_>, bytes: &[u8], _cause: &str) {
    if let Some((owner, dragon)) = destroyed_identity(bytes) {
        crate::codex::remove_record(world, owner, dragon);
    }
}

fn say(player: Entity<'_>, text: &str) {
    if let Some(mobs) = MOBS.get() {
        mobs.message(player, text, true);
    }
}

pub fn capture(click: &mut UseMob<'_>, item: &str) -> Option<UseResult> {
    let binder = find(item)?;
    let (Some(player), Some(mob), Some(mobs), Some(containers)) =
        (click.player, click.mob, MOBS.get(), CONTAINERS.get())
    else {
        return Some(UseResult::Fail);
    };
    if mobs.kind(mob) != Some(binder.dragon) {
        return None;
    }
    click.cooldown(item, CLICK_COOLDOWN);
    let _transfer = TRANSFER.lock().unwrap_or_else(PoisonError::into_inner);
    if !taming::is_owner(mob, player) {
        say(player, "You don't own this dragon");
        return Some(UseResult::Fail);
    }
    if !mobs.passengers(mob).is_empty() || mob.vehicle().is_some() {
        say(player, "This creature cannot be bound right now");
        return Some(UseResult::Fail);
    }
    Some(taming::with_attachment_lock(|| {
        if !binder.allows_age(crate::eggs::is_juvenile(mob))
            || (binder.dragon == "saintsdragons:raevyx" && !crate::combat_raevyx::can_bind(mob))
            || (binder.dragon == "saintsdragons:nulljaw" && !crate::combat_nulljaw::can_bind(mob))
            || (binder.dragon == crate::CINDERVANE
                && !cindervane_bindable(
                    mob.flags() & moddedmc_api::entities::ENTITY_ALIVE != 0,
                    crate::rider_actions::cinder_accelerating(mob),
                ))
            || (binder.dragon == "saintsdragons:volitans" && !crate::combat_volitans::can_bind(mob))
            || (binder.dragon == "saintsdragons:ignivorus"
                && !crate::combat_ignivorus::can_bind(mob))
            || (binder.dragon == crate::wild::VARASUCHUS
                && !crate::combat_varasuchus::can_bind(mob))
            || (binder.dragon == "saintsdragons:sylvestria"
                && !crate::combat_sylvestria::can_bind(click.world, mob))
            || !sleeping_dragon_bindable(
                binder.dragon,
                mob.flags() & moddedmc_api::entities::ENTITY_ALIVE != 0,
                crate::roost::sleep_clip(mob.id()),
            )
            || !mobs.passengers(mob).is_empty()
            || mob.vehicle().is_some()
        {
            say(player, "This creature cannot be bound right now");
            return UseResult::Fail;
        }
        capture_stack(click, binder, player, mob, *containers).unwrap_or(UseResult::Fail)
    }))
}

fn sleeping_dragon_bindable(kind: &str, alive: bool, sleep_clip: Option<&str>) -> bool {
    !matches!(
        kind,
        "saintsdragons:stegonaut" | "saintsdragons:atroxiia" | "saintsdragons:hakuguma"
    ) || (alive && sleep_clip != Some("sleep"))
}

fn cindervane_bindable(alive: bool, accelerating: bool) -> bool {
    alive && !accelerating
}

// Native 26.4.1 serializes text as a compact String or a text Compound
// with optional style fields and an ordered list of extra components. Bound
// the new traversal; unsupported input keeps the previous root-text fallback.
const MAX_LITERAL_NAME_DEPTH: usize = 64;
const MAX_LITERAL_NAME_NODES: usize = 4096;
const MAX_LITERAL_NAME_BYTES: usize = 64 * 1024;

fn literal_name_node(value: &Value) -> Option<(&str, &[Value])> {
    match value {
        Value::String(text) => Some((text, &[])),
        Value::Compound(fields) => {
            if !fields.iter().all(|(key, value)| {
                matches!(
                    (key.as_str(), value),
                    ("text" | "color" | "insertion" | "font", Value::String(_))
                        | ("extra", Value::List(_))
                        | (
                            "bold" | "italic" | "underlined" | "strikethrough" | "obfuscated",
                            Value::Byte(0 | 1)
                        )
                        | ("shadow_color", Value::Int(_))
                        | ("click_event" | "hover_event", Value::Compound(_))
                )
            }) {
                return None;
            }
            let Value::String(text) = fields.get("text")? else {
                return None;
            };
            let children = match fields.get("extra") {
                Some(Value::List(children)) => children.as_slice(),
                None => &[],
                _ => return None,
            };
            Some((text, children))
        }
        _ => None,
    }
}

fn literal_saved_name(value: &Value) -> Option<String> {
    let mut pending = vec![(value, 0)];
    let mut seen = 0usize;
    let mut result = String::new();
    while let Some((node, depth)) = pending.pop() {
        seen += 1;
        if depth > MAX_LITERAL_NAME_DEPTH || seen > MAX_LITERAL_NAME_NODES {
            return None;
        }
        // The native NBT writer wraps compact strings in mixed-type lists
        // as an exact one-key compound. Only list children can have this shape.
        let node = match node {
            Value::Compound(fields)
                if depth > 0
                    && fields.len() == 1
                    && matches!(fields.get(""), Some(Value::String(_))) =>
            {
                fields.get("")?
            }
            _ => node,
        };
        let (text, children) = literal_name_node(node)?;
        if text.len() > MAX_LITERAL_NAME_BYTES.saturating_sub(result.len())
            || children.len()
                > MAX_LITERAL_NAME_NODES
                    .saturating_sub(seen)
                    .saturating_sub(pending.len())
            || (depth == MAX_LITERAL_NAME_DEPTH && !children.is_empty())
        {
            return None;
        }
        result.push_str(text);
        pending.extend(children.iter().rev().map(|child| (child, depth + 1)));
    }
    Some(result)
}

fn saved_name_value(value: &Value) -> Option<String> {
    match value {
        Value::String(name) => Some(name.clone()),
        Value::Compound(display) => match display.get("text") {
            Some(Value::String(name)) => literal_saved_name(value).or_else(|| Some(name.clone())),
            _ => None,
        },
        _ => None,
    }
}

pub fn saved_name(mob: Entity<'_>) -> Option<String> {
    let bytes = STORAGE.get()?.save(mob)?;
    let nbt: Compound = fastnbt::from_bytes(&bytes).ok()?;
    saved_name_value(nbt.get("CustomName")?)
}

/// Match the checkpoint (not just the outer binder's display data) to this click.
fn saved_identity(saved: &Compound, binder: &Binder, owner: [u8; 16]) -> Option<[u8; 16]> {
    let Value::Compound(data) = saved.get("data")? else {
        return None;
    };
    let Value::Compound(namespace) = data.get("moddedmc")? else {
        return None;
    };
    let Value::ByteArray(state) = namespace.get("state")? else {
        return None;
    };
    if !matches!(namespace.get("mob"), Some(Value::String(kind)) if kind == binder.dragon)
        || taming::saved_owner(state)? != owner
    {
        return None;
    }
    read_uuid(saved.get("UUID")?).filter(|id| *id != [0; 16])
}

fn capture_stack(
    click: &mut UseMob<'_>,
    binder: &Binder,
    player: Entity<'_>,
    mob: Entity<'_>,
    containers: MobContainers,
) -> Option<UseResult> {
    if click.stack.count() != 1 {
        return None;
    }
    let mobs = MOBS.get()?;
    let owner = mobs.uuid(player)?;
    let dragon = mobs.uuid(mob)?;
    let mut item: Compound = fastnbt::from_bytes(&click.stack.read()?).ok()?;
    let custom = nested(nested(&mut item, "components")?, "minecraft:custom_data")?;
    if custom
        .get("IsBound")
        .is_some_and(|flag| flag != &Value::Byte(0))
        || BINDERS.iter().any(|b| custom.contains_key(b.field))
        || custom.contains_key("BoundDragonUUID")
    {
        say(player, "This binder already contains a creature");
        return Some(UseResult::Fail);
    }
    let id = mob.id();
    let name = mob.display_name().unwrap_or_else(|| binder.name.to_owned());
    let owner_name = player.display_name();
    // No host calls while the player and entity are checkpointed. Publish the
    // codex entry and forget transient flight state only after the transfer.
    let record = crate::codex::snapshot(click.world, mob, Some(&name));
    if !containers.capture(click, |bytes| {
        let saved = fastnbt::from_bytes(bytes).ok()?;
        if saved_identity(&saved, binder, owner)? != dragon {
            return None;
        }
        filled_stack(item, binder, owner, owner_name, &name, saved)
    }) {
        say(player, "This creature cannot be bound right now");
        return Some(UseResult::Fail);
    }
    if let Some(record) = record {
        crate::codex::remember_record(click.world, record);
    }
    flight::forget(id);
    if binder.dragon == "saintsdragons:volitans" {
        crate::combat_volitans::forget(id);
    }
    say(player, &format!("Bound {name} in the binder!"));
    crate::advancements::award(player, "pocket_dragon", "bind_dragon");
    Some(UseResult::Consume)
}

fn filled_stack(
    mut item: Compound,
    binder: &Binder,
    owner: [u8; 16],
    owner_name: Option<String>,
    name: &str,
    saved: Compound,
) -> Option<Vec<u8>> {
    let components = nested(&mut item, "components")?;
    let custom = nested(components, "minecraft:custom_data")?;
    custom.insert("BoundDragonUUID".into(), saved.get("UUID")?.clone());
    custom.insert("BoundDragonName".into(), Value::String(name.to_owned()));
    custom.insert("BoundOwnerUUID".into(), uuid(owner));
    set_bound_names(custom, owner_name, saved.get("CustomName").cloned());
    custom.insert("IsBound".into(), Value::Byte(1));
    custom.insert(binder.field.into(), Value::Compound(saved));
    components.insert(
        "minecraft:enchantment_glint_override".into(),
        Value::Byte(1),
    );
    components.insert("minecraft:lore".into(), binder.lore(Some(name)));
    fastnbt::to_bytes(&item).ok()
}

pub fn use_on_block(click: &mut UseOnBlock<'_>) -> Option<UseResult> {
    let binder = find(click.item)?;
    let player = click.player?;
    let at = [
        f64::from(click.position.x) + 0.5,
        f64::from(click.position.y) + 1.0,
        f64::from(click.position.z) + 0.5,
    ];
    let result = release(binder, player, click.world, at, Source::Block(click));
    if result != UseResult::Pass {
        click.cooldown(CLICK_COOLDOWN);
    }
    Some(result)
}

pub fn use_in_air(click: &mut UseItem<'_>) -> UseResult {
    let (Some(binder), Some(player)) = (
        find(click.item).filter(|binder| binder.flying),
        click.player,
    ) else {
        return UseResult::Pass;
    };
    let Some(view) = player.view() else {
        return UseResult::Fail;
    };
    let (yaw_sin, yaw_cos) = f64::from(click.yaw).to_radians().sin_cos();
    let (pitch_sin, pitch_cos) = f64::from(click.pitch).to_radians().sin_cos();
    let at = flight::add(
        view.position,
        [
            -yaw_sin * pitch_cos * 5.0,
            -pitch_sin * 5.0,
            yaw_cos * pitch_cos * 5.0,
        ],
    );
    release(binder, player, click.world, at, Source::Air(click))
}

enum Source<'a, 'world> {
    Block(&'a mut UseOnBlock<'world>),
    Air(&'a mut UseItem<'world>),
}

fn release(
    binder: &Binder,
    player: Entity<'_>,
    world: World<'_>,
    at: [f64; 3],
    mut source: Source<'_, '_>,
) -> UseResult {
    let _transfer = TRANSFER.lock().unwrap_or_else(PoisonError::into_inner);
    let airborne = matches!(source, Source::Air(_));
    let stack = match &mut source {
        Source::Block(click) => &mut click.stack,
        Source::Air(click) => &mut click.stack,
    };
    let (Some(mobs), Some(entities), Some(containers)) =
        (MOBS.get(), ENTITIES.get(), CONTAINERS.get())
    else {
        return UseResult::Fail;
    };
    let (Some(owner), Some(mode @ 0..=2)) = (mobs.uuid(player), mobs.game_mode(player)) else {
        return UseResult::Fail;
    };
    let Some(original) = stack.read() else {
        return UseResult::Pass;
    };
    let Release {
        cleared,
        saved,
        name,
        dragon,
    } = match release_stacks(&original, stack.count(), binder, owner, airborne) {
        Ok(Some(release)) => release,
        Ok(None) => return UseResult::Pass,
        Err(message) => {
            say(player, message);
            return UseResult::Fail;
        }
    };
    let containers = if mode == 1 {
        // A bound pet must retain its identity and empty this binder in the same decision.
        // An older host cannot commit this policy; leave the filled binder untouched.
        let Some(single_use) = SINGLE_USE_CONTAINERS.get() else {
            say(
                player,
                "This server needs a newer host to release a bound creature in Creative.",
            );
            return UseResult::Fail;
        };
        single_use
    } else {
        containers
    };
    let released = match source {
        Source::Block(click) => containers.release(click, binder.dragon, &saved, at, &cleared),
        Source::Air(click) => containers.release_in_air(click, binder.dragon, &saved, at, &cleared),
    }
    .is_some();
    if !released {
        say(
            player,
            &format!("Could not release {name} here. Try again nearby."),
        );
        return UseResult::Fail;
    }
    entities.with_entity_uuid(world, dragon, |world, dragon| {
        crate::codex::remember(world, dragon, None);
        if airborne {
            finish_air_release(dragon);
        }
    });
    say(player, &format!("Released {name} from the binder!"));
    UseResult::Consume
}

/// Journaled publication can occur after the click, including after a restart.
/// Keep the launch on the dragon, not in a transient queue or the now-empty item.
pub(crate) fn finish_air_release(dragon: Entity<'_>) {
    if dragon.data(AIR_RELEASE).is_some()
        && let Some(kind) = MOBS.get().and_then(|mobs| mobs.kind(dragon))
        && BINDERS.iter().any(|b| b.flying && b.dragon == kind)
        // A juvenile Sylvestria can be released in air, but never launches.
        && ((kind == "saintsdragons:sylvestria" && crate::eggs::is_juvenile(dragon))
            || flight::ensure_binder_release(dragon))
    {
        let _ = dragon.set_data(AIR_RELEASE, &[]);
    }
}

struct Release {
    dragon: [u8; 16],
    cleared: Vec<u8>,
    saved: Vec<u8>,
    name: String,
}

fn set_bound_names(custom: &mut Compound, owner_name: Option<String>, dragon_name: Option<Value>) {
    custom.remove("BoundOwnerName");
    custom.remove("BoundCustomName");
    if let Some(name) = owner_name {
        custom.insert("BoundOwnerName".into(), Value::String(name));
    }
    // Preserve the native text component, including formatting, without flattening it.
    if let Some(name) = dragon_name {
        custom.insert("BoundCustomName".into(), name);
    }
}

fn clear_bound_names(custom: &mut Compound, saved: &mut Compound) {
    custom.remove("BoundOwnerName");
    if let Some(name) = custom.remove("BoundCustomName") {
        saved.insert("CustomName".into(), name);
    }
}

fn release_stacks(
    original: &[u8],
    count: u32,
    binder: &Binder,
    owner: [u8; 16],
    airborne: bool,
) -> Result<Option<Release>, &'static str> {
    const CORRUPT: &str = "The binder data is corrupted";
    let mut item: Compound = fastnbt::from_bytes(original).map_err(|_| CORRUPT)?;
    let components = nested(&mut item, "components").ok_or(CORRUPT)?;
    let custom = nested(components, "minecraft:custom_data").ok_or(CORRUPT)?;
    if custom.get("IsBound") != Some(&Value::Byte(1)) {
        return Ok(None);
    }
    if count != 1
        || BINDERS
            .iter()
            .any(|other| other.field != binder.field && custom.contains_key(other.field))
    {
        return Err(CORRUPT);
    }
    if custom.get("BoundOwnerUUID") != Some(&uuid(owner)) {
        return Err("You can only release dragons you own");
    }
    let Some(Value::Compound(mut saved)) = custom.remove(binder.field) else {
        return Err(CORRUPT);
    };
    let dragon = saved_identity(&saved, binder, owner).ok_or(CORRUPT)?;
    if custom.get("BoundDragonUUID") != Some(&uuid(dragon)) {
        return Err(CORRUPT);
    }
    let name = match custom.remove("BoundDragonName") {
        Some(Value::String(name)) => name,
        _ => binder.name.to_owned(),
    };
    saved.remove("NoGravity");
    let data = nested(&mut saved, "data").ok_or(CORRUPT)?;
    if airborne {
        if !binder.flying {
            return Err(CORRUPT);
        }
        data.insert(AIR_RELEASE.into(), Value::Compound(Compound::new()));
    } else {
        data.remove(AIR_RELEASE);
    }
    clear_bound_names(custom, &mut saved);
    for key in ["BoundDragonUUID", "BoundOwnerUUID", "IsBound"] {
        custom.remove(key);
    }
    if custom.is_empty() {
        components.remove("minecraft:custom_data");
    }
    components.remove("minecraft:enchantment_glint_override");
    components.insert("minecraft:lore".into(), binder.lore(None));
    Ok(Some(Release {
        dragon,
        cleared: fastnbt::to_bytes(&item).map_err(|_| CORRUPT)?,
        saved: fastnbt::to_bytes(&saved).map_err(|_| CORRUPT)?,
        name,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastnbt::ByteArray;

    fn literal_component(text: &str, extra: Vec<Value>) -> Value {
        Value::Compound(Compound::from([
            ("text".into(), Value::String(text.into())),
            ("extra".into(), Value::List(extra)),
        ]))
    }

    #[test]
    fn saved_literal_names_include_nested_extra_in_order() {
        let child = Value::Compound(Compound::from([
            ("text".into(), Value::String("B".into())),
            (
                "extra".into(),
                Value::List(vec![Value::String("📘".into())]),
            ),
            ("bold".into(), Value::Byte(1)),
            ("color".into(), Value::String("red".into())),
            (
                "hover_event".into(),
                Value::Compound(Compound::from([
                    ("action".into(), Value::String("show_text".into())),
                    ("value".into(), Value::String("not displayed".into())),
                ])),
            ),
        ]));
        // The heterogeneous logical extra list is serialized as a homogeneous
        // Compound list with the compact String wrapped under an empty key.
        let wrapped = Value::Compound(Compound::from([("".into(), Value::String(" λ".into()))]));
        let value = literal_component("A", vec![wrapped, child]);
        let bytes = fastnbt::to_bytes(&Compound::from([("CustomName".into(), value)])).unwrap();
        let saved: Compound = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(
            saved_name_value(&saved["CustomName"]).as_deref(),
            Some("A λB📘")
        );
        assert_eq!(
            saved_name_value(&literal_component("", vec![Value::String("Child".into())]))
                .as_deref(),
            Some("Child")
        );
        assert_eq!(
            saved_name_value(&Value::String("{literal}".into())).as_deref(),
            Some("{literal}")
        );
    }

    #[test]
    fn unsupported_or_malformed_components_keep_old_root_name() {
        let translated = Value::Compound(Compound::from([(
            "translate".into(),
            Value::String("example.name".into()),
        )]));
        assert_eq!(saved_name_value(&translated), None);
        let mixed = literal_component("Root", vec![Value::String(" partial".into()), translated]);
        assert_eq!(saved_name_value(&mixed).as_deref(), Some("Root"));
        for malformed in [
            Value::Compound(Compound::from([
                ("text".into(), Value::String("Root".into())),
                ("extra".into(), Value::String("not a list".into())),
            ])),
            Value::Compound(Compound::from([
                ("text".into(), Value::String("Root".into())),
                ("selector".into(), Value::String("@s".into())),
                (
                    "extra".into(),
                    Value::List(vec![Value::String(" ignored".into())]),
                ),
            ])),
            literal_component("Root", vec![Value::Int(5)]),
            literal_component(
                "Root",
                vec![Value::Compound(Compound::from([(
                    "".into(),
                    literal_component("wrapped compound", vec![]),
                )]))],
            ),
        ] {
            assert_eq!(literal_saved_name(&malformed), None);
            assert_eq!(saved_name_value(&malformed).as_deref(), Some("Root"));
        }
        assert_eq!(saved_name_value(&Value::Int(5)), None);
    }

    #[test]
    fn literal_name_traversal_is_bounded_with_legacy_fallback() {
        let mut nested = Value::String("end".into());
        for _ in 0..MAX_LITERAL_NAME_DEPTH {
            nested = literal_component("", vec![nested]);
        }
        assert_eq!(literal_saved_name(&nested).as_deref(), Some("end"));
        let too_deep = literal_component("Root", vec![nested]);
        assert_eq!(literal_saved_name(&too_deep), None);
        assert_eq!(saved_name_value(&too_deep).as_deref(), Some("Root"));

        let many = vec![Value::String("x".into()); MAX_LITERAL_NAME_NODES - 1];
        assert_eq!(
            literal_saved_name(&literal_component("", many)).map(|name| name.len()),
            Some(MAX_LITERAL_NAME_NODES - 1)
        );
        let too_many = literal_component(
            "Root",
            vec![Value::String("x".into()); MAX_LITERAL_NAME_NODES],
        );
        assert_eq!(literal_saved_name(&too_many), None);
        assert_eq!(saved_name_value(&too_many).as_deref(), Some("Root"));

        let full = literal_component(
            "",
            vec![Value::String("é".repeat(MAX_LITERAL_NAME_BYTES / 2))],
        );
        assert_eq!(
            literal_saved_name(&full).map(|name| name.len()),
            Some(MAX_LITERAL_NAME_BYTES)
        );
        let too_long = literal_component("Root", vec![full]);
        assert_eq!(literal_saved_name(&too_long), None);
        assert_eq!(saved_name_value(&too_long).as_deref(), Some("Root"));
    }

    fn snapshot(binder: &Binder, owner: [u8; 16]) -> Compound {
        let mut state = vec![1, 0, 1]; // Oldest supported tamed state, including a saddle.
        state.extend(owner.map(u8::cast_signed));
        let namespace = Compound::from([
            ("mob".into(), Value::String(binder.dragon.into())),
            ("state".into(), Value::ByteArray(ByteArray::new(state))),
        ]);
        let data = Compound::from([("moddedmc".into(), Value::Compound(namespace))]);
        Compound::from([
            ("data".into(), Value::Compound(data)),
            ("UUID".into(), uuid([64; 16])),
            ("Health".into(), Value::Float(25.5)),
            (
                "CustomName".into(),
                Value::Compound(Compound::from([
                    ("text".into(), Value::String("Ember".into())),
                    ("bold".into(), Value::Byte(1)),
                ])),
            ),
        ])
    }

    #[test]
    fn release_binders_use_their_own_species_and_capture_keys() {
        let ground = find("saintsdragons:hakuguma_binder").unwrap();
        assert_eq!(ground.dragon, "saintsdragons:hakuguma");
        assert_eq!(ground.field, "HakugumaData");
        assert!(!ground.flying);
        assert!(!sleeping_dragon_bindable(
            ground.dragon,
            true,
            Some("sleep")
        ));
        assert!(sleeping_dragon_bindable(ground.dragon, true, None));

        let flying = find("saintsdragons:sylvestria_binder").unwrap();
        assert_eq!(flying.dragon, "saintsdragons:sylvestria");
        assert_eq!(flying.field, "SylvestriaData");
        assert!(flying.flying);
    }

    #[test]
    fn every_binder_checks_the_saved_dragon_and_returns_the_same_item() {
        let owner = [231; 16];
        for binder in BINDERS {
            let other = BINDERS.iter().find(|b| b.dragon != binder.dragon).unwrap();
            let saved = snapshot(binder, owner);
            assert_eq!(saved_identity(&saved, binder, owner), Some([64; 16]));
            assert_eq!(saved_identity(&saved, other, owner), None);
            assert_eq!(saved_identity(&saved, binder, [0; 16]), None);

            let custom = Compound::from([("Marker".into(), Value::Int(3701))]);
            let components = Compound::from([
                ("minecraft:custom_data".into(), Value::Compound(custom)),
                ("minecraft:lore".into(), binder.lore(None)),
                (
                    "minecraft:custom_name".into(),
                    Value::String("Keeper".into()),
                ),
            ]);
            let item = Compound::from([
                (
                    "id".into(),
                    Value::String(format!("saintsdragons:{}", binder.item)),
                ),
                ("components".into(), Value::Compound(components)),
                ("count".into(), Value::Int(1)),
            ]);
            let filled = filled_stack(
                item.clone(),
                binder,
                owner,
                Some("Tester".into()),
                "Ember",
                saved.clone(),
            )
            .unwrap();
            assert!(release_stacks(&filled, 2, binder, owner, false).is_err());
            assert!(release_stacks(&filled, 1, binder, [5; 16], false).is_err());
            assert!(release_stacks(&filled, 1, other, owner, false).is_err());
            let mut mixed: Compound = fastnbt::from_bytes(&filled).unwrap();
            nested(
                nested(&mut mixed, "components").unwrap(),
                "minecraft:custom_data",
            )
            .unwrap()
            .insert(other.field.into(), Value::Compound(snapshot(other, owner)));
            assert!(
                release_stacks(&fastnbt::to_bytes(&mixed).unwrap(), 1, binder, owner, false)
                    .is_err()
            );
            let release = release_stacks(&filled, 1, binder, owner, false)
                .unwrap()
                .unwrap();
            assert_eq!(release.dragon, [64; 16]);
            assert_eq!(
                fastnbt::from_bytes::<Compound>(&release.cleared).unwrap(),
                item
            );
            assert_eq!(
                fastnbt::from_bytes::<Compound>(&release.saved).unwrap(),
                saved
            );

            let air = release_stacks(&filled, 1, binder, owner, true);
            if binder.flying {
                let mut launch =
                    fastnbt::from_bytes::<Compound>(&air.unwrap().unwrap().saved).unwrap();
                assert!(
                    nested(&mut launch, "data")
                        .unwrap()
                        .contains_key(AIR_RELEASE)
                );
            } else {
                assert!(air.is_err());
            }

            let mut mismatched = fastnbt::from_bytes::<Compound>(&filled).unwrap();
            let components = nested(&mut mismatched, "components").unwrap();
            let data = nested(components, "minecraft:custom_data").unwrap();
            data.insert("BoundDragonUUID".into(), uuid([98; 16]));
            let mismatch = fastnbt::to_bytes(&mismatched).unwrap();
            assert!(release_stacks(&mismatch, 1, binder, owner, false).is_err());
        }
    }
}
