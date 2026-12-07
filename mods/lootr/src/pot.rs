//! A pot stays in the world; its loot and four decorations are awarded per owner.
use super::*;
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    abi::{CollisionBox, CollisionContext},
    block_output::{ArchiveEdit, HeldEdit},
    interaction::{BlockAttackStart, Stack},
    mobs::ProjectileImpact,
};

const FULL_POT: CollisionBox = CollisionBox {
    min: [1.0 / 16.0, 0.0, 1.0 / 16.0],
    max: [15.0 / 16.0, 1.0, 15.0 / 16.0],
};
const BROKEN_POT: CollisionBox = CollisionBox {
    max: [15.0 / 16.0, 0.5, 15.0 / 16.0],
    ..FULL_POT
};
type PotOwners = HashMap<Pos, Vec<[u8; 16]>>;
static OPEN_POTS: LazyLock<std::sync::RwLock<HashMap<usize, PotOwners>>> =
    LazyLock::new(|| std::sync::RwLock::new(HashMap::new()));

pub(super) fn register_shape(
    content: content::Content,
    registry: &mut Registry<'_>,
    selector: &str,
) -> Result<(), RegistrationError> {
    content.set_state_shapes(
        registry,
        selector,
        &[FULL_POT],
        &[FULL_POT],
        Some(collision),
    )
}

pub(super) fn record_owners(world: World<'_>, pos: Pos, owners: &[[u8; 16]]) {
    if let Ok(mut worlds) = OPEN_POTS.write() {
        if owners.is_empty() {
            if let Some(pots) = worlds.get_mut(&(world.as_raw() as usize)) {
                pots.remove(&pos);
            }
        } else {
            worlds
                .entry(world.as_raw() as usize)
                .or_default()
                .insert(pos, owners.to_vec());
        }
    }
}

pub(super) fn forget_unloaded(world: World<'_>, events: &[content::ContentEvent]) {
    if events.is_empty() {
        return;
    }
    if let Ok(mut worlds) = OPEN_POTS.write()
        && let Some(pots) = worlds.get_mut(&(world.as_raw() as usize))
    {
        for event in events {
            if event.reason == content::UNLOADED {
                pots.remove(&event.position);
            }
        }
    }
}

unsafe extern "C" fn collision(
    context: *const CollisionContext,
    out: *mut CollisionBox,
    capacity: usize,
) -> usize {
    // SAFETY: the registered host callback lends this context and its output buffer.
    let Some(context) = (unsafe { context.as_ref() }) else {
        return usize::MAX;
    };
    if capacity == 0 || out.is_null() {
        return usize::MAX;
    }
    // SAFETY: world and entity are live throughout this host callback.
    let Some((world, entity)) = (unsafe { context.world_and_entity() }) else {
        return usize::MAX;
    };
    let short = if context.is_player {
        OPEN_POTS.read().is_ok_and(|worlds| {
            worlds
                .get(&(world.as_raw() as usize))
                .and_then(|pots| pots.get(&context.position))
                .is_some_and(|owners| {
                    visual::viewer(entity, 0).is_some_and(|owner| owners.contains(&owner))
                })
        })
    } else {
        matches!(entity.type_id(), "item" | "minecraft:item")
    };
    if !short {
        return usize::MAX;
    }
    // SAFETY: the host provided at least one writable slot.
    unsafe { out.write(BROKEN_POT) };
    1
}

#[derive(Clone, Copy)]
pub(super) enum ClaimSource {
    Interaction,
    Brush {
        incarnation: u64,
        face: u8,
        finish: bool,
    },
    Projectile(u64),
}

impl ClaimSource {
    fn accepts(self, in_reach: bool, incarnation: u64) -> bool {
        match self {
            Self::Interaction => in_reach,
            Self::Brush {
                incarnation: expected,
                ..
            } => in_reach && expected == incarnation,
            Self::Projectile(expected) => expected == incarnation,
        }
    }
}

pub(super) fn used(runtime: Runtime, ctx: &UseBlock<'_>) -> BlockUseResult {
    let Some(entity) = ctx.player else {
        return BlockUseResult::Fail;
    };
    if claim(
        runtime,
        ctx.world,
        entity,
        ctx.position,
        ctx.state,
        ClaimSource::Interaction,
        None,
    )
    .is_some()
    {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

pub(super) fn attacked(ctx: &BlockAttackStart<'_>) -> bool {
    let Some(runtime) = RUNTIME.get().copied() else {
        return false;
    };
    if variants::kind(runtime.api.content, ctx.state).is_some_and(variants::Variant::pot) {
        let _ = claim(
            runtime,
            ctx.world,
            ctx.player,
            ctx.position,
            ctx.state,
            ClaimSource::Interaction,
            None,
        );
    }
    // The independent block permission callback controls actual destruction.
    false
}

pub(super) fn projectile_hit(hit: ProjectileImpact<'_>) -> bool {
    let (Some(runtime), Some(pos)) = (RUNTIME.get().copied(), hit.block) else {
        return false;
    };
    let mut states = [0];
    if hit.world_border
        || !hit.world.read(&[pos], &mut states)
        || !variants::kind(runtime.api.content, states[0]).is_some_and(variants::Variant::pot)
    {
        return false;
    }
    if let Some(snapshot) = hit.world.entity_snapshot(pos)
        && snapshot.state == states[0]
        && let Some(owner) = hit.projectile.projectile_owner()
    {
        runtime
            .api
            .entities
            .with_entity(hit.world, owner, |player| {
                claim(
                    runtime,
                    hit.world,
                    player,
                    pos,
                    snapshot.state,
                    ClaimSource::Projectile(snapshot.incarnation),
                    None,
                );
            });
    }
    false
}

pub(super) fn claim(
    runtime: Runtime,
    world: World<'_>,
    entity: Entity<'_>,
    pos: Pos,
    expected_state: u32,
    source: ClaimSource,
    wear: Option<(&mut Stack<'_>, &[u8])>,
) -> Option<bool> {
    let player = entity.as_player()?;
    let config = POLICY.get()?;
    if runtime.api.mobs.game_mode(entity)? == 3 {
        return Some(false);
    }
    let owner = inventory_owner(runtime.api.mobs, entity, config.team_loot)?;
    let dimension = world.dimension_id()?;
    let site = state::Site {
        dimension: dimension.into(),
        position: position(pos),
    };
    let guard = LOCK.lock().ok()?;
    if site_decaying(dimension, site.position) {
        return None;
    }
    let initial = world.entity_snapshot(pos)?;
    if initial.state != expected_state
        || !source.accepts(within_reach(&player, &site), initial.incarnation)
    {
        return None;
    }
    let (_, incarnation) = chest_data(world, pos)?;
    let snapshot = world.entity_snapshot(pos)?;
    if snapshot.incarnation != incarnation
        || snapshot.incarnation != initial.incarnation
        || snapshot.state != expected_state
    {
        return None;
    }
    let kind = variants::kind(runtime.api.content, snapshot.state)?;
    if !kind.single_slot() {
        return None;
    }
    let chest: ChestData = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    if chest.locked() || chest.reference != 0 || chest.table.as_deref().is_none_or(str::is_empty) {
        return None;
    }
    let index = shards::shard_for(&chest.id)?;
    let mut store = ShardStore { runtime, world };
    shards::load_or_init(&mut store, index)?;
    // Preserve the exact persisted bytes, including legacy representation.
    let before = runtime.api.saved.read(&world, runtime.keys[index])?;
    let mut shard = shards::Shard::decode(index, &before)?;
    let data = &mut shard.archive;
    if !data.bind_site(&chest.id, &site) {
        return None;
    }
    // PotLootrType.canRefresh/canDecay both return false.
    let first = !data.has_owner_claim(&chest.id, owner);
    let table = chest.table.as_deref();
    let mut table_failure = None;
    let Some(id) = data.open_bounded(&chest.id, owner, 1, shards::MAX_ID, || {
        let Some(table) = table else {
            return Some(vec![None]);
        };
        let slots = if kind.brushable() {
            runtime
                .api
                .loot
                .first_stack(
                    world,
                    &player,
                    table,
                    loot_seed(chest.seed, runtime.randomise_seed),
                    pos,
                )
                .map(|first| vec![first])
                .ok_or_else(|| {
                    if runtime.api.loot.table_exists(world, table) == Some(false) {
                        "could not resolve"
                    } else {
                        "could not resolve or generate"
                    }
                })
        } else {
            roll_private_loot(runtime, world, &player, table, chest.seed, pos, 1)
        };
        slots
            .map_err(|failure| table_failure = Some((table, failure)))
            .ok()
    }) else {
        drop(guard);
        if let Some((table, failure)) = table_failure {
            report_loot_failure(&player, dimension, pos, table, failure);
        }
        return None;
    };
    let record = data.get_mut(id, owner)?;
    if record.site.as_ref().is_some_and(|old| old != &site) {
        return None;
    }
    record.site = Some(site.clone());
    let brush_start = matches!(source, ClaimSource::Brush { finish: false, .. });
    let pending = !record.visual_opened;
    let slots = record.slots();
    let [loot] = slots.as_slice() else {
        return None;
    };
    if !first && (brush_start || loot.is_none()) {
        if kind.pot() {
            visual::wobble(runtime, world, pos, &chest, &shard.archive);
        }
        return Some(loot.is_some());
    }
    let mut drops = if kind.pot() {
        decorations(&snapshot.nbt)?
    } else {
        Vec::new()
    };
    if let Some(loot) = loot
        && !brush_start
    {
        let drop = if kind.brushable() {
            use rand::Rng;
            brush_drop(loot, rand::rng().random_range(10..=30))?
        } else {
            loot.clone()
        };
        drops.push(drop);
    }
    if !drops.iter().all(|bytes| {
        runtime
            .api
            .stacks
            .info(bytes)
            .is_some_and(|info| info.count > 0 && info.count <= info.max_count)
    }) {
        return None;
    }
    let has_loot = loot.is_some();
    let completed = !brush_start && (!kind.brushable() || has_loot);
    let credit = completed && (first || (kind.brushable() && pending));
    if !brush_start {
        record.replace_if_matches(std::iter::once(loot.as_deref()), std::iter::once(None))?;
    }
    data.mark_visual(&chest.id, owner, completed);
    let award = if credit {
        Some(progression::book(
            runtime,
            world,
            entity,
            progression::container_trigger(kind),
            &mut shard,
        )?)
    } else {
        None
    };
    let replacement = shard.encode()?;
    let refs = drops.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let origin = drop_origin(pos, source);
    // A newly initialized shard may exist only in the save cache. Commit its
    // unchanged preimage before the guarded archive/output decision.
    if runtime
        .api
        .saved
        .commit(&world, runtime.keys[index], &before)
        != Some(true)
    {
        return None;
    }
    // This host operation only checkpoints the unchanged source and saved
    // archive; it invokes no gameplay callbacks. Keep the archive lock until
    // the CAS finishes so another local writer cannot overwrite the decision.
    let archive = ArchiveEdit {
        key: runtime.keys[index],
        expected: Some(&before),
        replacement: &replacement,
    };
    let committed = if let Some((stack, expected)) = wear.filter(|_| credit) {
        let worn = runtime.api.stacks.damage(expected, 1)?;
        runtime.api.held_archive_drops.spawn(
            world,
            origin,
            &refs,
            archive,
            (pos, &snapshot),
            HeldEdit {
                player: entity,
                stack,
                expected,
                replacement: &worn,
            },
        )
    } else {
        runtime
            .api
            .archive_drops
            .spawn(world, origin, &refs, archive, Some((pos, &snapshot)))
    };
    if !committed {
        return None;
    }
    if kind.pot() {
        visual::wobble(runtime, world, pos, &chest, &shard.archive);
    } else if !brush_start {
        visual::publish(runtime, world, pos, &chest, Some(&shard.archive));
    }
    if let Some(award) = award {
        award.committed();
    }
    drop(guard);
    if kind.pot() {
        visual::pot_break(runtime, world, pos, entity);
    }
    if let Some(award) = award {
        award.project(runtime, entity);
    }
    Some(if brush_start { has_loot } else { credit })
}

fn brush_drop(stack: &[u8], maximum: i32) -> Option<Vec<u8>> {
    let mut fields: HashMap<String, Value> = fastnbt::from_bytes(stack).ok()?;
    let Some(Value::Int(count)) = fields.get_mut("count") else {
        return None;
    };
    if *count <= maximum {
        return Some(stack.to_vec());
    }
    *count = maximum;
    fastnbt::to_bytes(&fields).ok()
}

fn drop_origin(pos: Pos, source: ClaimSource) -> [f64; 3] {
    let mut origin = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 1.625,
        f64::from(pos.z) + 0.5,
    ];
    if let ClaimSource::Brush { face, .. } = source {
        origin[1] -= 1.0;
        match face {
            0 => origin[1] -= 1.0,
            2 => origin[2] -= 1.0,
            3 => origin[2] += 1.0,
            4 => origin[0] -= 1.0,
            5 => origin[0] += 1.0,
            _ => origin[1] += 1.0,
        }
    }
    origin
}

pub(super) fn sherd_visuals(nbt: &[u8]) -> [String; 4] {
    let stacks = decorations(nbt).unwrap_or_default();
    std::array::from_fn(|side| {
        stacks
            .get(side)
            .and_then(|bytes| {
                let stack = fastnbt::from_bytes::<HashMap<String, Value>>(bytes).ok()?;
                let Value::String(id) = stack.get("id")? else {
                    return None;
                };
                (id.len() <= 128
                    && id.bytes().all(|byte| {
                        byte.is_ascii_lowercase()
                            || byte.is_ascii_digit()
                            || b":_-./".contains(&byte)
                    }))
                .then(|| id.clone())
            })
            .unwrap_or_else(|| "minecraft:brick".into())
    })
}

fn decoration_stack(value: Option<&Value>) -> Option<Vec<u8>> {
    let mut fields = match value {
        None => HashMap::from([("id".into(), Value::String("minecraft:brick".into()))]),
        Some(Value::String(id)) => HashMap::from([("id".into(), Value::String(id.clone()))]),
        Some(Value::Compound(fields)) => fields.clone(),
        _ => return None,
    };
    fields.insert("count".into(), Value::Int(1));
    canonical_decoration(fields)
}

/// Vanilla's saved stack codec permits an omitted count or component patch.
/// The native journal accepts only the explicit canonical stack form.
fn canonical_decoration(mut fields: HashMap<String, Value>) -> Option<Vec<u8>> {
    let Some(Value::String(id)) = fields.get_mut("id") else {
        return None;
    };
    if id.is_empty() || id == "minecraft:air" || id == "air" {
        return None;
    }
    if !id.contains(':') {
        *id = format!("minecraft:{id}");
    }
    match fields.entry("count".into()).or_insert(Value::Int(1)) {
        Value::Int(count) if *count > 0 => {}
        _ => return None,
    }
    fields
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()));
    fastnbt::to_bytes(&fields).ok()
}

fn decorations(bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    let fields: HashMap<String, Value> = fastnbt::from_bytes(bytes).ok()?;
    if let Some(Value::List(sides)) = fields.get("LootrDecorations") {
        if sides.len() != 4 {
            return None;
        }
        return sides
            .iter()
            .map(|side| {
                let Value::Compound(stack) = side else {
                    return None;
                };
                canonical_decoration(stack.clone())
            })
            .collect();
    }
    match fields.get("sherds") {
        None => (0..4).map(|_| decoration_stack(None)).collect(),
        Some(Value::Compound(sides)) => ["back", "left", "right", "front"]
            .iter()
            .map(|side| decoration_stack(sides.get(*side)))
            .collect(),
        Some(Value::List(sides)) if sides.len() == 4 => sides
            .iter()
            .map(|side| decoration_stack(Some(side)))
            .collect(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brushing_caps_the_first_stack_without_losing_its_components() {
        let mut stack = HashMap::from([
            ("id", Value::String("minecraft:brick".into())),
            ("count", Value::Int(64)),
            (
                "components",
                Value::Compound(HashMap::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(HashMap::new()),
                )])),
            ),
        ]);
        let original = fastnbt::to_bytes(&stack).unwrap();
        let capped = brush_drop(&original, 18).unwrap();
        stack.insert("count", Value::Int(18));
        assert_eq!(
            fastnbt::from_bytes::<HashMap<String, Value>>(&capped).unwrap(),
            stack
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect()
        );
    }

    #[test]
    fn only_an_attributed_impact_can_claim_outside_interaction_range() {
        assert!(!ClaimSource::Interaction.accepts(false, 7));
        assert!(
            !ClaimSource::Brush {
                incarnation: 7,
                face: 2,
                finish: true,
            }
            .accepts(false, 7)
        );
        assert!(ClaimSource::Projectile(7).accepts(false, 7));
        assert!(!ClaimSource::Projectile(7).accepts(true, 8));
    }

    #[test]
    fn pot_reads_released_decoration_stacks_without_flattening_their_counts() {
        let side = HashMap::from([
            (
                "id".into(),
                Value::String("minecraft:angler_pottery_sherd".into()),
            ),
            ("count".into(), Value::Int(2)),
            (
                "components".into(),
                Value::Compound(HashMap::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(HashMap::from([("marker".into(), Value::Int(7))])),
                )])),
            ),
        ]);
        let nbt = fastnbt::to_bytes(&HashMap::from([(
            "LootrDecorations",
            Value::List(vec![Value::Compound(side.clone()); 4]),
        )]))
        .unwrap();
        let stacks = decorations(&nbt).unwrap();
        assert_eq!(stacks.len(), 4);
        for stack in stacks {
            assert_eq!(
                fastnbt::from_bytes::<HashMap<String, Value>>(&stack).unwrap(),
                side
            );
        }
    }

    #[test]
    fn pot_decorations_preserve_components_and_supply_missing_bricks() {
        let side = Value::Compound(HashMap::from([
            (
                "id".into(),
                Value::String("minecraft:angler_pottery_sherd".into()),
            ),
            (
                "components".into(),
                Value::Compound(HashMap::from([(
                    "minecraft:custom_name".into(),
                    Value::String("sample".into()),
                )])),
            ),
        ]));
        let nbt = fastnbt::to_bytes(&HashMap::from([(
            "sherds",
            Value::Compound(HashMap::from([("left".into(), side.clone())])),
        )]))
        .unwrap();
        let drops = decorations(&nbt).unwrap();
        assert_eq!(drops.len(), 4);
        let left: HashMap<String, Value> = fastnbt::from_bytes(&drops[1]).unwrap();
        let Value::Compound(expected) = side else {
            panic!("compound")
        };
        assert_eq!(left.get("components"), expected.get("components"));
        assert_eq!(left["count"], Value::Int(1));
        let brick: HashMap<String, Value> = fastnbt::from_bytes(&drops[0]).unwrap();
        assert_eq!(brick["id"], Value::String("minecraft:brick".into()));
        let invalid = fastnbt::to_bytes(&HashMap::from([("sherds", Value::Int(4))])).unwrap();
        assert!(decorations(&invalid).is_none());
    }

    #[test]
    fn release_decoration_omitted_components_are_canonicalized_without_losing_count() {
        let side = Value::Compound(HashMap::from([
            ("id".into(), Value::String("angler_pottery_sherd".into())),
            ("count".into(), Value::Int(2)),
        ]));
        let nbt = fastnbt::to_bytes(&HashMap::from([(
            "LootrDecorations",
            Value::List(vec![side; 4]),
        )]))
        .unwrap();
        for bytes in decorations(&nbt).unwrap() {
            let saved: HashMap<String, Value> = fastnbt::from_bytes(&bytes).unwrap();
            assert_eq!(
                saved["id"],
                Value::String("minecraft:angler_pottery_sherd".into())
            );
            assert_eq!(saved["count"], Value::Int(2));
            assert_eq!(saved["components"], Value::Compound(HashMap::new()));
        }
    }
}
