//! Server-side picking of the released ChainConveyorOBB. Only the live,
//! mutually connected strands in front of the player's vanilla outline hit
//! are selectable; no client-supplied conveyor coordinates are trusted.
use super::*;
use crate::collider::Collider;
use moddedmc_api::{
    block_output::CellEdit,
    content::{CollisionBox, EntitySnapshot},
    entities::{ENTITY_ALIVE, ENTITY_SNEAKING},
    interaction::{ItemUse, ItemUsePhase, ItemUseResult, PreUseRay},
    multi_entity_cas,
};

#[derive(Clone, Copy)]
struct Target {
    from: Pos,
    step: Offset,
    position: f32,
    reversed: bool,
    hit: f64,
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}
fn norm(v: [f64; 3]) -> f64 {
    dot(v, v).sqrt()
}

fn pick_strand(
    from: Pos,
    step: Offset,
    reversed: bool,
    eye: [f64; 3],
    end: [f64; 3],
) -> Option<Target> {
    let geometry = stats(step, reversed);
    let start = package_position(from, 0., Some(step), reversed).0;
    let finish = package_position(from, geometry.length, Some(step), reversed).0;
    let delta = sub(finish, start);
    let len = norm(delta);
    let forward = delta.map(|v| v / len);
    let horizontal = delta[0].hypot(delta[2]);
    let right = [delta[2] / horizontal, 0., -delta[0] / horizontal];
    let up = [
        forward[1] * right[2],
        forward[2] * right[0] - forward[0] * right[2],
        -forward[1] * right[0],
    ];
    let local = |p| {
        let d = sub(p, start);
        [dot(d, right), dot(d, up), dot(d, forward)]
    };
    let shape = Collider::from_shape(CollisionBox {
        min: [-0.175, -0.175, 0.],
        max: [0.175, 0.175, len],
    });
    let a = local(eye);
    let b = local(end);
    let hit = shape.clip(a, b)?;
    let p = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * hit);
    // ChainConveyorOBB.getChainPosition: quantize the length to its released
    // one-block selection dots with the 0.025 end offset.
    let dots = (f64::from(length(step)) - 3.).round();
    let margin = len - dots;
    let position = ((norm(p).min(len) - margin)
        .clamp(0., (len - margin * 2.).max(0.))
        .round()
        + margin
        + 0.025)
        .clamp(0., len) as f32;
    Some(Target {
        from,
        step,
        position,
        reversed,
        hit,
    })
}

fn pick(kinetics: &Kinetics, eye: [f64; 3], end: [f64; 3]) -> Option<Target> {
    if !eye.iter().chain(&end).all(|v| v.is_finite()) || norm(sub(eye, end)) > 64. {
        return None;
    }
    let mut best: Option<Target> = None;
    for from in kinetics.iter_kind(crate::kinetics::KindBucket::ChainConveyor) {
        if [from.x, from.y, from.z]
            .into_iter()
            .zip(eye)
            .any(|(a, b)| (f64::from(a) - b).abs() > 40.)
        {
            continue;
        }
        let Some(conveyor) = kinetics.get(from).and_then(|be| be.conveyor.as_ref()) else {
            continue;
        };
        for step in conveyor.connections() {
            if !kinetics
                .get(offset(from, step))
                .and_then(|be| be.conveyor.as_ref())
                .is_some_and(|c| c.connected(step.map(|v| -v)))
            {
                continue;
            }
            if let Some(target) = pick_strand(from, step, conveyor.reversed, eye, end)
                && best.is_none_or(|b| target.hit < b.hit)
            {
                best = Some(target);
            }
        }
    }
    best
}

// The released endpoint interaction box extends one block from its center.
// Its eight selection points are spaced 45 degrees apart.
fn pick_loop(kinetics: &Kinetics, eye: [f64; 3], end: [f64; 3]) -> Option<(Pos, f32, bool, f64)> {
    if !eye.iter().chain(&end).all(|v| v.is_finite()) || norm(sub(eye, end)) > 64. {
        return None;
    }
    let shape = Collider::from_shape(CollisionBox {
        min: [-1., 0., -1.],
        max: [1., 0.5, 1.],
    });
    kinetics
        .iter_kind(crate::kinetics::KindBucket::ChainConveyor)
        .filter_map(|pos| {
            let base = [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y),
                f64::from(pos.z) + 0.5,
            ];
            let a = sub(eye, base);
            let b = sub(end, base);
            let hit = shape.clip(a, b)?;
            let point: [f64; 3] = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * hit);
            let angle = loop_angle(point[0], point[2]);
            let be = kinetics.get(pos)?;
            be.conveyor.as_ref()?;
            Some((pos, angle, be.get_speed() < 0., hit))
        })
        .min_by(|a, b| a.3.total_cmp(&b.3))
}

pub(super) fn has_chain_target(kinetics: &Kinetics, eye: [f64; 3], end: [f64; 3]) -> bool {
    pick(kinetics, eye, end).is_some() || pick_loop(kinetics, eye, end).is_some()
}

pub(super) fn loop_angle(x: f64, z: f64) -> f32 {
    // Java Math.round rounds ties towards positive infinity.
    wrap(((x.atan2(z).to_degrees() / 45. + 0.5).floor() * 45.) as f32)
}

fn select_loop(world: World<'_>, player: i32, from: Pos, angle: f32) -> Option<()> {
    let now = moddedmc_api::tick_count();
    let first = Selection {
        pos: from,
        incarnation: world.entity_snapshot(from)?.incarnation,
        expires: now.saturating_add(1200),
    };
    let mut selections = PORT_SELECTIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    selections.retain(|_, s| s.first.expires > now);
    selections.insert(
        (world.id(), player),
        PortSelection {
            first,
            angle,
            second: None,
            direct: None,
        },
    );
    Some(())
}

pub(super) fn ordinary_loop_player(player: Entity<'_>) -> bool {
    !player.is_simulated_player()
        && player.player_selected_slot().is_some_and(|slot| slot < 9)
        && player.player_inventory_item(40).is_none()
        && moddedmc_api::mobs::require()
            .ok()
            .and_then(|api| api.game_mode(player))
            == Some(0)
}

fn stopped_saved_fields(before: &[u8], live: &Data) -> Option<HashMap<String, Value>> {
    let saved = fastnbt::from_bytes::<Data>(before).ok()?;
    // The complete stopped serial chain row must already agree; unlike
    // moving pickup, there is no interpolation exception. Ignore only the
    // explicit serde-skipped visual handles/flip scratch state.
    if fastnbt::to_value(&saved).ok()? != fastnbt::to_value(live).ok()? {
        return None;
    }
    let fields = fastnbt::from_bytes::<HashMap<String, Value>>(before).ok()?;
    if fields.get("Speed") != Some(&Value::Float(0.0)) {
        return None;
    }
    let saved_fields =
        fastnbt::from_bytes::<HashMap<String, Value>>(&fastnbt::to_bytes(&saved).ok()?).ok()?;
    // The three persisted chain fields must be complete and exactly
    // round-trip. Do not materialize a missing old field or discard an
    // unknown nested row member during the paid transaction.
    if ["Connections", "TravellingPackages", "LoopingPackages"]
        .into_iter()
        .any(|key| fields.get(key) != saved_fields.get(key))
    {
        return None;
    }
    Some(fields)
}

fn paid_loop_image(
    before: &[u8],
    live: &Data,
    angle: f32,
    item: &Value,
) -> Option<(Data, Vec<u8>)> {
    if !angle.is_finite() {
        return None;
    }
    let mut fields = stopped_saved_fields(before, live)?;
    let mut after = live.clone();
    after.looping_packages.push(ChainPackage {
        position: angle,
        item: item.clone(),
        just_flipped: false,
        visual_id: 0,
    });
    // Preserve the whole native host and kinetic root; alter only the
    // same three flattened chain fields the existing save path writes.
    fields.extend(
        fastnbt::from_bytes::<HashMap<String, Value>>(&fastnbt::to_bytes(&after).ok()?).ok()?,
    );
    Some((after, fastnbt::to_bytes(&fields).ok()?))
}

fn canonical_package(bytes: &[u8], item: &Value) -> bool {
    let Some(stacks) = STACKS.get() else {
        return false;
    };
    if !package_valid(item) || !crate::manual_machine_pickup::stack_shape(item) {
        return false;
    }
    stacks
        .info(bytes)
        .is_some_and(|info| info.count == 1 && info.count <= info.max_count)
        && stacks
            .damage(bytes, 0)
            .is_some_and(|native| crate::manual_machine_pickup::same_saved_stack(item, &native))
}

/// A stopped, unconnected loop has exactly one loaded custody owner.
/// None is an unsupported old route; Some(false) is an admitted refusal.
pub(super) fn insert_paid_loop(
    world: World<'_>,
    from: Pos,
    angle: f32,
    bytes: &[u8],
    item: &Value,
    commit: impl FnOnce(&EntitySnapshot, &[u8]) -> bool,
) -> Option<bool> {
    crate::with_world(world, |kinetics| {
        let be = kinetics.get_mut(from)?;
        let stopped = be.kind == Kind::ChainConveyor
            && be.speed.to_bits() == 0.0f32.to_bits()
            && be.get_speed().to_bits() == 0.0f32.to_bits();
        let dirty = be.dirty;
        let conveyor = be.conveyor.as_mut()?;
        if !stopped
            || !conveyor.data.connections.is_empty()
            || !conveyor.data.travelling_packages.is_empty()
        {
            return None;
        }
        if !package_valid(item) {
            return None;
        }
        if dirty || !conveyor.can_accept() || !canonical_package(bytes, item) {
            return Some(false);
        }
        let Some(before) = world.entity_snapshot(from) else {
            return Some(false);
        };
        if crate::states()
            .is_none_or(|states| states.kind(before.state) != Some(Kind::ChainConveyor))
        {
            return Some(false);
        }
        let Some((after, replacement)) = paid_loop_image(&before.nbt, &conveyor.data, angle, item)
        else {
            return Some(false);
        };
        if !commit(&before, &replacement) {
            return Some(false);
        }
        conveyor.data = after;
        Some(true)
    })
}

fn settle_ray_loop(
    ctx: &ItemUse<'_>,
    player: Entity<'_>,
    pos: Pos,
    before: &EntitySnapshot,
    replacement: &[u8],
    bytes: &[u8],
) -> bool {
    let Some(slot) = player.player_selected_slot().filter(|slot| *slot < 9) else {
        return false;
    };
    multi_entity_cas::require_player_cells().is_ok_and(|cells| {
        cells.compare(
            ctx.world,
            player,
            &[SlotEdit {
                slot,
                expected: bytes,
                replacement: &[],
            }],
            &[CellEdit {
                position: pos,
                state: before.state,
                incarnation: before.incarnation,
                expected: Some(&before.nbt),
                replacement_state: before.state,
                replacement: Some(replacement),
            }],
            &[],
        )
    })
}

pub(super) fn insert_loop(world: World<'_>, from: Pos, angle: f32, item: Value) -> bool {
    if !package_valid(&item) {
        return false;
    }
    crate::with_world(world, |kinetics| {
        let Some(be) = kinetics.get_mut(from) else {
            return false;
        };
        let Some(conveyor) = be.conveyor.as_mut().filter(|c| c.can_accept()) else {
            return false;
        };
        conveyor.add_loop(ChainPackage {
            position: angle,
            item,
            just_flipped: false,
            visual_id: 0,
        });
        be.dirty = true;
        crate::flush(world, kinetics);
        true
    })
}

// A real pre-use ray is already clipped by the owner. Never extend it
// to a client-supplied target or beyond the native player's current reach.
fn bounded_package_ray(eye: [f64; 3], end: [f64; 3], reach: f64) -> Option<[f64; 3]> {
    if !eye.iter().chain(&end).all(|v| v.is_finite())
        || !reach.is_finite()
        || !(0.0..=64.0).contains(&reach)
        || reach == 0.0
    {
        return None;
    }
    let delta = sub(end, eye);
    let distance = norm(delta);
    if !distance.is_finite() || distance == 0.0 {
        return None;
    }
    if distance > reach {
        Some(std::array::from_fn(|i| {
            eye[i] + delta[i] * reach / distance
        }))
    } else {
        Some(end)
    }
}

#[derive(Clone, Copy)]
struct PackageTarget {
    from: Pos,
    step: Option<Offset>,
    position: f32,
}

fn pick_package(kinetics: &Kinetics, eye: [f64; 3], end: [f64; 3]) -> Option<PackageTarget> {
    let strand = pick(kinetics, eye, end);
    // Same selection and tie priority as the existing ordinary item-use route.
    if let Some((from, angle, _, hit)) = pick_loop(kinetics, eye, end)
        && strand.is_none_or(|target| hit <= target.hit)
    {
        return Some(PackageTarget {
            from,
            step: None,
            position: angle,
        });
    }
    strand.map(|target| PackageTarget {
        from: target.from,
        step: Some(target.step),
        position: target.position,
    })
}

/// Build only the source after-image. A local offer counts the source;
/// a directed offer counts the exact reciprocal destination, not the source.
/// Neither image is changed by an offered or rejected transaction.
fn connected_package_image(
    before: &[u8],
    source: &Conveyor,
    destination: Option<(&[u8], &Conveyor)>,
    step: Option<Offset>,
    position: f32,
    item: &Value,
    capacity: usize,
) -> Option<(Data, Vec<u8>)> {
    if !package_valid(item) || !position.is_finite() || position < 0.0 {
        return None;
    }
    let Some(step) = step else {
        return (position < 360.0 && source.can_accept_at_capacity(capacity))
            .then(|| paid_loop_image(before, &source.data, position, item))
            .flatten();
    };
    let (destination_image, destination) = destination?;
    if !source.connected(step)
        || !destination.connected(step.map(|v| -v))
        || !destination.can_accept_at_capacity(capacity)
        || position > stats(step, source.reversed).length
    {
        return None;
    }
    let mut fields = stopped_saved_fields(before, &source.data)?;
    stopped_saved_fields(destination_image, &destination.data)?;
    let mut after = source.clone();
    after.add_travel(
        step,
        ChainPackage {
            position,
            item: item.clone(),
            just_flipped: false,
            visual_id: 0,
        },
    );
    fields.extend(
        fastnbt::from_bytes::<HashMap<String, Value>>(&fastnbt::to_bytes(&after.data).ok()?)
            .ok()?,
    );
    Some((after.data, fastnbt::to_bytes(&fields).ok()?))
}

fn stopped_connected_snapshot(world: World<'_>, pos: Pos) -> Option<EntitySnapshot> {
    let snapshot = world.entity_snapshot(pos)?;
    (snapshot.incarnation != 0
        && crate::states()?.kind(snapshot.state) == Some(Kind::ChainConveyor))
    .then_some(snapshot)
}

fn stopped_single(kinetics: &Kinetics, pos: Pos) -> Option<(&Conveyor, Offset, bool)> {
    let be = kinetics.get(pos)?;
    let conveyor = be.conveyor.as_ref()?;
    if be.kind != Kind::ChainConveyor
        || be.speed.to_bits() != 0.0f32.to_bits()
        || be.get_speed().to_bits() != 0.0f32.to_bits()
        || conveyor.data.connections.len() != 1
    {
        return None;
    }
    Some((conveyor, conveyor.connections().next()?, be.dirty))
}

fn settle_stopped_package(
    ctx: &PreUseRay<'_>,
    target: PackageTarget,
    source: &Conveyor,
    destination: &Conveyor,
    to: Pos,
    item: &Value,
) -> Option<Data> {
    if !canonical_package(ctx.stack_nbt, item) {
        return None;
    }
    let slot = ctx.player.player_selected_slot().filter(|&slot| slot < 9)?;
    let before = stopped_connected_snapshot(ctx.world, target.from)?;
    let other_before = if target.step.is_some() {
        Some(stopped_connected_snapshot(ctx.world, to)?)
    } else {
        None
    };
    let (after, replacement) = connected_package_image(
        &before.nbt,
        source,
        other_before
            .as_ref()
            .map(|snapshot| (snapshot.nbt.as_slice(), destination)),
        target.step,
        target.position,
        item,
        crate::server_settings::chain_conveyor_capacity(),
    )?;
    let mut participants = vec![multi_entity_cas::Participant {
        position: target.from,
        expected: &before,
        replacement: &replacement,
    }];
    if let Some(snapshot) = other_before.as_ref() {
        // The receiver is a read witness, not a second mutation.
        participants.push(multi_entity_cas::Participant {
            position: to,
            expected: snapshot,
            replacement: &snapshot.nbt,
        });
    }
    if ctx.player.player_selected_slot() != Some(slot)
        || ctx.player.player_inventory_stack(slot).as_deref() != Some(ctx.stack_nbt)
    {
        return None;
    }
    let paid = multi_entity_cas::require_player().ok()?.compare_player(
        ctx.world,
        ctx.player,
        &[SlotEdit {
            slot,
            expected: ctx.stack_nbt,
            replacement: &[],
        }],
        &participants,
        None,
    );
    paid.then_some(after)
}

/// The released click sends the dedicated chain packet and cancels ordinary
/// item use even when capacity refuses. Keep this exact stopped, connected,
/// ordinary survival slice ahead of generic timed package use and pickup.
/// Other player/profile or kinetic topologies retain their old handlers.
pub(super) fn pre_use_stopped_package(ctx: &PreUseRay<'_>) -> bool {
    if !ctx.may_build
        || !ctx.main_hand
        || ctx.sneaking
        || !ctx.player.may_build()
        || ctx.player.flags() & ENTITY_ALIVE == 0
        || !ordinary_loop_player(ctx.player)
    {
        return false;
    }
    let Ok(item) = fastnbt::from_bytes::<Value>(ctx.stack_nbt) else {
        return false;
    };
    if !item_id(&item).is_some_and(package::is_package) {
        return false;
    }
    let Some(end) = bounded_package_ray(ctx.eye, ctx.end, ctx.reach) else {
        return false;
    };
    crate::with_world(ctx.world, |kinetics| {
        let Some(target) = pick_package(kinetics, ctx.eye, end) else {
            return false;
        };
        // Admit only the same finite, mutually-connected single strand
        // stopped topology. Moving, unconnected, and multi-link paths are
        // still handled by the existing code.
        let Some((source, step, dirty)) = stopped_single(kinetics, target.from) else {
            return false;
        };
        let to = offset(target.from, step);
        let Some((destination, reverse, other_dirty)) = stopped_single(kinetics, to) else {
            return false;
        };
        if reverse != step.map(|v| -v) {
            return false;
        }

        // From here the gesture belongs to this chain, including every
        // refusal. No missed CAS, stale cell or full capacity may fall
        // through to ordinary package charge or package pickup.
        if dirty
            || (target.step.is_some() && other_dirty)
            || target.step.is_some_and(|selected| selected != step)
        {
            return true;
        }
        let committed = settle_stopped_package(ctx, target, source, destination, to, &item);
        if let Some(after) = committed {
            // The same Kinetics lock covered the preimage and settlement.
            // Only the committed source changes in the live projection.
            if let Some(conveyor) = kinetics
                .get_mut(target.from)
                .and_then(|be| be.conveyor.as_mut())
            {
                conveyor.data = after;
            }
        }
        true
    })
}

pub(crate) fn use_item(ctx: &mut ItemUse<'_>) -> Option<ItemUseResult> {
    if ctx.phase != ItemUsePhase::Start {
        return None;
    }
    let frog = ctx.main_hand && ctx.item == crate::logistics_port::FROG;
    let rideable = riding::rideable(ctx.item);
    if !frog && !rideable && !(ctx.main_hand && package::is_package(ctx.item)) {
        return None;
    }
    let player = ctx.player.filter(|p| p.may_build())?;
    let mut eye = player.view()?.position;
    eye[1] += player.eye_height()?;
    if rideable && player.flags() & ENTITY_SNEAKING == 0 {
        mount(ctx.world, player, eye, ctx.hit)?;
        ctx.action_bar("Riding chain conveyor; sneak to dismount");
        return Some(ItemUseResult::Handled);
    }
    let (strand, loop_target) = crate::with_world(ctx.world, |kinetics| {
        (
            pick(kinetics, eye, ctx.hit),
            (!rideable)
                .then(|| pick_loop(kinetics, eye, ctx.hit))
                .flatten(),
        )
    });
    if let Some((from, angle, _, hit)) = loop_target
        && strand.is_none_or(|target| hit <= target.hit)
    {
        if frog {
            select_loop(ctx.world, player.id(), from, angle)?;
            ctx.action_bar("Conveyor target selected; place Frogport nearby");
        } else {
            let bytes = ctx.stack.read()?;
            let item = fastnbt::from_bytes::<Value>(&bytes).ok()?;
            if ctx.main_hand
                && !ctx.creative
                && player.flags() & ENTITY_SNEAKING == 0
                && ordinary_loop_player(player)
                && insert_paid_loop(ctx.world, from, angle, &bytes, &item, |before, after| {
                    settle_ray_loop(ctx, player, from, before, after, &bytes)
                })
                .is_some()
            {
                // Both a committed journal and an admitted refusal handle
                // the original ray. The staged hand is never shrunk again.
                return Some(ItemUseResult::Handled);
            }
            if insert_loop(ctx.world, from, angle, item) && !ctx.creative {
                ctx.stack.shrink(1);
            }
        }
        return Some(ItemUseResult::Handled);
    }
    let target = strand?;
    let to = offset(target.from, target.step);
    if frog {
        let now = moddedmc_api::tick_count();
        let selection = |pos| {
            Some(Selection {
                pos,
                incarnation: ctx.world.entity_snapshot(pos)?.incarnation,
                expires: now.saturating_add(1200),
            })
        };
        let first = selection(target.from)?;
        let second = selection(to)?;
        let mut selections = PORT_SELECTIONS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        selections.retain(|_, s| s.first.expires > now);
        selections.insert(
            (ctx.world.id(), player.id()),
            PortSelection {
                first,
                angle: target.position,
                second: Some(second),
                direct: Some(target.reversed),
            },
        );
        ctx.action_bar("Straight chain point selected; place Frogport within reach");
    } else if rideable {
        disconnect(ctx.world, target, ctx.creative, |bytes| ctx.give(bytes))?;
        ctx.action_bar("Chain Conveyors disconnected");
    } else {
        let item = ctx
            .stack
            .read()
            .and_then(|b| fastnbt::from_bytes::<Value>(&b).ok())?;
        if !package_valid(&item) {
            return Some(ItemUseResult::Handled);
        }
        let inserted = crate::with_world(ctx.world, |kinetics| {
            if !kinetics
                .get(to)
                .and_then(|be| be.conveyor.as_ref())
                .is_some_and(|conveyor| conveyor.can_accept())
            {
                return false;
            }
            let Some(be) = kinetics.get_mut(target.from) else {
                return false;
            };
            let Some(conveyor) = be.conveyor.as_mut().filter(|c| c.connected(target.step)) else {
                return false;
            };
            conveyor.add_travel(
                target.step,
                ChainPackage {
                    position: target.position,
                    item,
                    just_flipped: false,
                    visual_id: 0,
                },
            );
            be.dirty = true;
            crate::flush(ctx.world, kinetics);
            true
        });
        if inserted && !ctx.creative {
            ctx.stack.shrink(1);
        }
    }
    Some(ItemUseResult::Handled)
}

fn mount(world: World<'_>, player: Entity<'_>, eye: [f64; 3], end: [f64; 3]) -> Option<()> {
    crate::with_world(world, |kinetics| {
        let strand = pick(kinetics, eye, end);
        let loop_target = pick_loop(kinetics, eye, end);
        if let Some((from, angle, reversed, hit)) = loop_target
            && strand.is_none_or(|target| hit <= target.hit)
        {
            riding::embark(kinetics, player, from, None, angle, reversed);
        } else {
            let target = strand?;
            riding::embark(
                kinetics,
                player,
                target.from,
                Some(target.step),
                target.position,
                target.reversed,
            );
        }
        Some(())
    })
}

fn disconnect(
    world: World<'_>,
    target: Target,
    creative: bool,
    give: impl FnOnce(&[u8]) -> bool,
) -> Option<()> {
    let states = crate::states()?;
    let refund =
        fastnbt::to_bytes(&fastnbt::nbt!({"id":CHAIN,"count":chain_cost(target.step) as i32}))
            .ok()?;
    let dropped = crate::with_world(world, |kinetics| {
        let mut level = WorldLevel { world, states };
        let dropped = kinetics.disconnect_conveyors(
            &mut level,
            target.from,
            offset(target.from, target.step),
        )?;
        crate::flush(world, kinetics);
        Some(dropped)
    })?;
    for (pos, package) in dropped {
        drop_packages(world, pos, [package]);
    }
    if !creative {
        let _ = give(&refund);
    }
    Some(())
}

/// The release checks both hands independently of which item's use callback
/// fires. The global, clipped ray also reaches vanilla and third-party items.
pub(super) fn pre_use_riding(ctx: &PreUseRay<'_>) -> bool {
    if !ctx.may_build || ctx.player.flags() & ENTITY_ALIVE == 0 {
        return false;
    }
    if !riding::holding_rideable(ctx.player) {
        return false;
    }
    if ctx.sneaking {
        // Preserve the endpoint's sneak-wrench pickup. Only an exposed
        // straight strand can be disconnected by this gesture.
        if ctx.block.is_some_and(|(pos, _)| {
            crate::states()
                .is_some_and(|s| s.kind(read(ctx.world, pos)) == Some(Kind::ChainConveyor))
        }) {
            return false;
        }
        let Some(mode @ (0 | 1)) = moddedmc_api::mobs::require()
            .ok()
            .and_then(|mobs| mobs.game_mode(ctx.player))
        else {
            return false;
        };
        let Some(interaction) = crate::INTERACTION.get() else {
            return false;
        };
        let Some(target) =
            crate::with_world(ctx.world, |kinetics| pick(kinetics, ctx.eye, ctx.end))
        else {
            return false;
        };
        if disconnect(ctx.world, target, mode == 1, |bytes| {
            interaction.give(ctx.player, bytes)
        })
        .is_none()
        {
            return false;
        }
        if let Some(player) = ctx.player.as_player() {
            player.action_bar("Chain Conveyors disconnected");
        }
        return true;
    }
    if mount(ctx.world, ctx.player, ctx.eye, ctx.end).is_none() {
        return false;
    }
    if let Some(player) = ctx.player.as_player() {
        player.action_bar("Riding chain conveyor; sneak to dismount");
    }
    true
}

#[cfg(test)]
mod stopped_paid_loop_tests {
    use super::*;

    fn package(mark: i32) -> Value {
        fastnbt::nbt!({
            "id": "create:cardboard_package_10x8", "count": 1i32,
            "components": {"minecraft:custom_data": {
                "ChainLoopPaid": mark,
                "create:package": {
                    "package_address": "PaidLoop",
                    "package_contents": [{"slot": 0i32, "item": {
                        "id": "minecraft:emerald", "count": 11i32,
                    }}],
                },
            }},
        })
    }

    #[test]
    fn stopped_loop_image_preserves_other_saved_fields_and_exact_paid_item() {
        let mut old = Data::default();
        old.looping_packages.push(ChainPackage {
            position: 45.0,
            item: package(9901),
            just_flipped: true,
            visual_id: 71,
        });
        let mut fields =
            fastnbt::from_bytes::<HashMap<String, Value>>(&fastnbt::to_bytes(&old).unwrap())
                .unwrap();
        fields.insert("Speed".to_owned(), Value::Float(0.0));
        fields.insert("Other".to_owned(), Value::Int(9909));
        let before = fastnbt::to_bytes(&fields).unwrap();
        let second = package(9902);
        let (after, replacement) = paid_loop_image(&before, &old, 90.0, &second).unwrap();
        assert_eq!(after.looping_packages.len(), 2);
        assert_eq!(after.looping_packages[0].visual_id, 71);
        assert_eq!(after.looping_packages[1].item, second);
        assert_eq!(old.looping_packages.len(), 1);
        fields.extend(
            fastnbt::from_bytes::<HashMap<String, Value>>(&fastnbt::to_bytes(&after).unwrap())
                .unwrap(),
        );
        assert_eq!(
            fastnbt::from_bytes::<HashMap<String, Value>>(&replacement).unwrap(),
            fields
        );
    }

    #[test]
    fn default_capacity_refuses_after_twenty_and_accepts_after_removal() {
        let capacity = crate::release_settings::StartupSettings::DEFAULT.chain_conveyor_capacity;
        let mut conveyor = Conveyor::default();
        for mark in 0..capacity {
            assert!(conveyor.can_accept_at_capacity(capacity));
            conveyor.add_loop(ChainPackage {
                position: 0.0,
                item: package(mark as i32),
                just_flipped: false,
                visual_id: 0,
            });
        }
        assert_eq!(capacity, 20);
        assert!(!conveyor.can_accept_at_capacity(capacity));
        conveyor.data.looping_packages.remove(0);
        assert!(conveyor.can_accept_at_capacity(capacity));
    }

    #[test]
    fn released_configured_capacity_distinguishes_loop_and_travel_entries() {
        use crate::release_settings::StartupSettings;
        let settings =
            StartupSettings::read(&"[logistics]\nchainConveyorCapacity = 2".parse().unwrap());
        let capacity = settings.chain_conveyor_capacity;
        assert_eq!(capacity, 2);
        for invalid in ["0", "-1", "2147483648", "2.0", "true"] {
            let raw = format!("[logistics]\nchainConveyorCapacity = {invalid}");
            assert_eq!(
                StartupSettings::read(&raw.parse().unwrap()).chain_conveyor_capacity,
                20
            );
        }
        let raw = "[logistics]\nchainConveyorCapacity = 2147483647";
        assert_eq!(
            StartupSettings::read(&raw.parse().unwrap()).chain_conveyor_capacity,
            2147483647
        );
        let chain_package = |mark| ChainPackage {
            position: 0.0,
            item: package(mark),
            just_flipped: false,
            visual_id: 0,
        };
        let mut conveyor = Conveyor::default();
        let step = [6, 0, 0];
        conveyor.connect(step);
        conveyor.add_travel(step, chain_package(9901));
        conveyor.add_travel(step, chain_package(9902));
        assert!(conveyor.can_accept_at_capacity(capacity));
        conveyor.add_loop(chain_package(9903));
        assert!(!conveyor.can_accept_at_capacity(capacity));
        assert!(conveyor.can_accept_from_other_at_capacity(capacity));
        // A saved travelling entry remains counted even after its last item
        // was removed, matching the released map until the link is removed.
        conveyor.data.travelling_packages[0].packages.clear();
        assert!(!conveyor.can_accept_at_capacity(capacity));
        conveyor.add_loop(chain_package(9904));
        assert!(!conveyor.can_accept_from_other_at_capacity(capacity));
        conveyor.data.looping_packages.remove(0);
        assert!(conveyor.can_accept_from_other_at_capacity(capacity));
        assert!(!conveyor.can_accept_at_capacity(capacity));
        assert!(conveyor.disconnect(step).is_empty());
        assert!(conveyor.can_accept_at_capacity(capacity));
    }

    fn saved_image(conveyor: &Conveyor) -> Vec<u8> {
        let mut fields = fastnbt::from_bytes::<HashMap<String, Value>>(
            &fastnbt::to_bytes(&conveyor.data).unwrap(),
        )
        .unwrap();
        fields.insert("Speed".to_owned(), Value::Float(0.0));
        fields.insert("Other".to_owned(), Value::Int(9910));
        fastnbt::to_bytes(&fields).unwrap()
    }

    #[test]
    fn connected_pre_use_full_local_refuses_but_same_strand_appends_again() {
        let step = [6, 0, 0];
        let make = |mark| ChainPackage {
            position: 0.0,
            item: package(mark),
            just_flipped: false,
            visual_id: 0,
        };
        let mut source = Conveyor::default();
        let mut destination = Conveyor::default();
        source.connect(step);
        destination.connect(step.map(|v| -v));
        source.add_loop(make(9704));
        source.add_travel(step, make(9703));
        source.data.travelling_packages[0].packages[0].visual_id = 71;
        destination.add_loop(make(9702));
        let before = saved_image(&source);
        let other = saved_image(&destination);
        let held = package(9705);
        let original = source.data.clone();
        let peer_original = destination.data.clone();
        let mut available = source.clone();
        available.data.looping_packages.clear();
        let (local, _) = connected_package_image(
            &saved_image(&available),
            &available,
            None,
            None,
            0.0,
            &held,
            2,
        )
        .unwrap();
        assert_eq!(local.looping_packages[0].item, held);
        assert_eq!(
            local.travelling_packages,
            available.data.travelling_packages
        );
        assert!(connected_package_image(&before, &source, None, None, 180.0, &held, 2).is_none());
        let (after, replacement) = connected_package_image(
            &before,
            &source,
            Some((&other, &destination)),
            Some(step),
            1.5,
            &held,
            2,
        )
        .unwrap();
        assert_eq!(source.data, original);
        assert_eq!(destination.data, peer_original);
        assert_eq!(after.looping_packages, original.looping_packages);
        assert_eq!(after.travelling_packages.len(), 1);
        let packages = &after.travelling_packages[0].packages;
        assert_eq!(packages.len(), 2);
        assert_eq!(packages[0], original.travelling_packages[0].packages[0]);
        assert_eq!(packages[1].item, held);
        let mut fields = fastnbt::from_bytes::<HashMap<String, Value>>(&before).unwrap();
        fields.extend(
            fastnbt::from_bytes::<HashMap<String, Value>>(&fastnbt::to_bytes(&after).unwrap())
                .unwrap(),
        );
        assert_eq!(
            fastnbt::from_bytes::<HashMap<String, Value>>(&replacement).unwrap(),
            fields
        );

        // Invalid direction, absent peer, stale receiver, stale source and
        // full receiver are all refusals without a source after-image.
        let mut stale_destination = destination.clone();
        stale_destination.data.looping_packages[0].position = 90.0;
        let mut stale_source = source.clone();
        stale_source.data.looping_packages[0].position = 90.0;
        for (source, destination, direction, position) in [
            (&source, Some((&other[..], &destination)), [-6, 0, 0], 1.5),
            (&source, None, step, 1.5),
            (&source, Some((&other[..], &stale_destination)), step, 1.5),
            (&stale_source, Some((&other[..], &destination)), step, 1.5),
            (&source, Some((&other[..], &destination)), step, f32::NAN),
            (&source, Some((&other[..], &destination)), step, 100.0),
        ] {
            assert!(
                connected_package_image(
                    &before,
                    source,
                    destination,
                    Some(direction),
                    position,
                    &held,
                    2,
                )
                .is_none()
            );
        }
        destination.add_loop(make(9701));
        assert!(
            connected_package_image(
                &before,
                &source,
                Some((&saved_image(&destination), &destination)),
                Some(step),
                1.5,
                &held,
                2,
            )
            .is_none()
        );
    }

    #[test]
    fn connected_pre_use_ray_never_extends_past_native_reach() {
        let from = Pos { x: 4, y: 150, z: 4 };
        let step = [6, 0, 0];
        let eye = [7.5, 151.62, 8.5];
        let end = [7.5, 149.7, 3.5];
        assert!(pick_strand(from, step, false, eye, end).is_some());
        let near = bounded_package_ray(eye, end, 4.5).unwrap();
        assert!(pick_strand(from, step, false, eye, near).is_some());
        let distant = bounded_package_ray(eye, end, 2.0).unwrap();
        assert!(pick_strand(from, step, false, eye, distant).is_none());
        assert!(bounded_package_ray(eye, end, 0.0).is_none());
        assert!(bounded_package_ray(eye, end, f64::NAN).is_none());
        assert!(bounded_package_ray(eye, [f64::INFINITY, 0.0, 0.0], 4.5).is_none());
        assert!(bounded_package_ray(eye, eye, 4.5).is_none());
    }

    #[test]
    fn stopped_loop_image_refuses_stale_item_position_or_saved_speed() {
        let mut old = Data::default();
        old.looping_packages.push(ChainPackage {
            position: 45.0,
            item: package(9901),
            just_flipped: false,
            visual_id: 0,
        });
        let mut fields =
            fastnbt::from_bytes::<HashMap<String, Value>>(&fastnbt::to_bytes(&old).unwrap())
                .unwrap();
        fields.insert("Speed".to_owned(), Value::Float(0.0));
        let before = fastnbt::to_bytes(&fields).unwrap();
        let second = package(9902);
        let mut changed = old.clone();
        changed.looping_packages[0].position = 46.0;
        assert!(paid_loop_image(&before, &changed, 90.0, &second).is_none());
        changed = old.clone();
        changed.looping_packages[0].item = package(9903);
        assert!(paid_loop_image(&before, &changed, 90.0, &second).is_none());
        fields.insert("Speed".to_owned(), Value::Float(1.0));
        assert!(
            paid_loop_image(&fastnbt::to_bytes(&fields).unwrap(), &old, 90.0, &second).is_none()
        );
        fields.insert("Speed".to_owned(), Value::Float(0.0));
        let mut incomplete = fields.clone();
        incomplete.remove("Connections");
        assert!(
            paid_loop_image(
                &fastnbt::to_bytes(&incomplete).unwrap(),
                &old,
                90.0,
                &second
            )
            .is_none()
        );
        let Some(Value::List(rows)) = fields.get_mut("LoopingPackages") else {
            panic!("expected serialized chain list");
        };
        let Value::Compound(row) = &mut rows[0] else {
            panic!("expected serialized chain row");
        };
        row.insert("UnknownSaved".to_owned(), Value::Int(1));
        assert!(
            paid_loop_image(&fastnbt::to_bytes(&fields).unwrap(), &old, 90.0, &second).is_none()
        );
    }
}
