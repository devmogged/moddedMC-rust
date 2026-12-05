//! Server-side picking of the released ChainConveyorOBB. Only the live,
//! mutually connected strands in front of the player's vanilla outline hit
//! are selectable; no client-supplied conveyor coordinates are trusted.
use super::*;
use crate::collider::Collider;
use moddedmc_api::{
    content::CollisionBox,
    interaction::{ItemUse, ItemUsePhase, ItemUseResult, PreUseRay},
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
    for from in kinetics.positions(|k| k == Kind::ChainConveyor) {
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
        .positions(|k| k == Kind::ChainConveyor)
        .into_iter()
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

/// Route both block-targeted and air-targeted gestures through the native
/// clipped ray. A background block must not steal an interaction with the
/// strand in front of it. Actual Frogport endpoint clicks keep their existing
/// two-endpoint block selection; package/riding gestures use the picked loop.
pub(super) fn pre_use_ray(ctx: &PreUseRay<'_>) -> bool {
    if !ctx.may_build {
        return false;
    }
    let player = ctx.player;
    let Some(selected) = player.player_selected_slot().filter(|slot| *slot < 9) else {
        return false;
    };
    let main = player.player_inventory_item(selected);
    let off = player.player_inventory_item(40);
    // Create's handler prioritizes a rideable in either hand, then the
    // main-hand Frogport or package. A chain connection remains a block use.
    let rideable = main.as_deref().is_some_and(riding::rideable)
        || off.as_deref().is_some_and(riding::rideable);
    let frog = !rideable && main.as_deref() == Some(crate::logistics_port::FROG);
    let package = !rideable && main.as_deref().is_some_and(package::is_package);
    if !rideable && !frog && !package {
        return false;
    }
    let Some(creative) = moddedmc_api::mobs::require()
        .ok()
        .and_then(|mobs| mobs.game_mode(player))
        .map(|mode| mode == 1)
    else {
        return false;
    };
    let (strand, loop_target) = crate::with_world(ctx.world, |kinetics| {
        (
            pick(kinetics, ctx.eye, ctx.end),
            (!(rideable && ctx.sneaking))
                .then(|| pick_loop(kinetics, ctx.eye, ctx.end))
                .flatten(),
        )
    });
    let message = |text: &str| {
        if let Some(p) = player.as_player() {
            p.action_bar(text);
        }
    };
    if let Some((from, angle, reversed, hit)) = loop_target
        && strand.is_none_or(|target| hit <= target.hit)
    {
        if frog && ctx.block.is_some_and(|(pos, _)| pos == from) {
            return false;
        }
        if rideable {
            crate::with_world(ctx.world, |kinetics| {
                riding::embark(kinetics, player.id(), from, None, angle, reversed);
            });
            message("Riding chain conveyor; sneak to dismount");
        } else if frog {
            if select_loop(ctx.world, player.id(), from, angle).is_some() {
                message("Conveyor target selected; place Frogport nearby");
            }
        } else {
            let _ = insert_from_ray(ctx, selected, from, None, angle, creative);
        }
        return true;
    }
    let Some(target) = strand else {
        return false;
    };
    let to = offset(target.from, target.step);
    if rideable && !ctx.sneaking {
        crate::with_world(ctx.world, |kinetics| {
            riding::embark(
                kinetics,
                player.id(),
                target.from,
                Some(target.step),
                target.position,
                target.reversed,
            );
        });
        message("Riding chain conveyor; sneak to dismount");
    } else if frog {
        if select_strand(ctx.world, player.id(), target).is_some() {
            message("Straight chain point selected; place Frogport within reach");
        }
    } else if rideable {
        let Some(states) = crate::states() else {
            return true;
        };
        let dropped = crate::with_world(ctx.world, |kinetics| {
            let mut level = WorldLevel {
                world: ctx.world,
                states,
            };
            let dropped = kinetics.disconnect_conveyors(&mut level, target.from, to)?;
            crate::flush(ctx.world, kinetics);
            Some(dropped)
        });
        if let Some(dropped) = dropped {
            for (pos, package) in dropped {
                drop_packages(ctx.world, pos, [package]);
            }
            if !creative
                && let Some(interaction) = crate::INTERACTION.get()
                && let Ok(bytes) = fastnbt::to_bytes(
                    &fastnbt::nbt!({"id":CHAIN,"count":chain_cost(target.step) as i32}),
                )
            {
                let _ = interaction.give(player, &bytes);
            }
            message("Chain Conveyors disconnected");
        }
    } else {
        let _ = insert_from_ray(
            ctx,
            selected,
            target.from,
            Some(target.step),
            target.position,
            creative,
        );
    }
    true
}

fn select_strand(world: World<'_>, player: i32, target: Target) -> Option<()> {
    let now = moddedmc_api::tick_count();
    let selection = |pos| {
        Some(Selection {
            pos,
            incarnation: world.entity_snapshot(pos)?.incarnation,
            expires: now.saturating_add(1200),
        })
    };
    let first = selection(target.from)?;
    let second = selection(offset(target.from, target.step))?;
    let mut selections = PORT_SELECTIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    selections.retain(|_, s| s.first.expires > now);
    selections.insert(
        (world.id(), player),
        PortSelection {
            first,
            angle: target.position,
            second: Some(second),
            direct: Some(target.reversed),
        },
    );
    Some(())
}

/// An air-use packet can clip an endpoint just like a block-use packet. The
/// ray hook defers that hit to preserve the endpoint block handler, but air
/// use has no block callback. Recover the exposed loop selection here using
/// the same server-clipped endpoint supplied by the host.
pub(crate) fn use_item(ctx: &mut ItemUse<'_>) -> Option<ItemUseResult> {
    if ctx.phase != ItemUsePhase::Start || !ctx.main_hand || ctx.item != crate::logistics_port::FROG
    {
        return None;
    }
    let player = ctx.player.filter(|p| p.may_build())?;
    let mut eye = player.view()?.position;
    eye[1] += player.eye_height()?;
    let (from, angle, _, _) =
        crate::with_world(ctx.world, |kinetics| pick_loop(kinetics, eye, ctx.hit))?;
    select_loop(ctx.world, player.id(), from, angle)?;
    ctx.action_bar("Conveyor target selected; place Frogport nearby");
    Some(ItemUseResult::Handled)
}

/// The pre-use ray runs before a staged hand callback. Commit the exact hand
/// debit and saved conveyor cell together, then publish the live cache change.
/// Failed comparisons consume the gesture without activating the background.
fn insert_from_ray(
    ctx: &PreUseRay<'_>,
    slot: u32,
    from: Pos,
    step: Option<Offset>,
    position: f32,
    creative: bool,
) -> Option<()> {
    let before = ctx.player.player_inventory_stack(slot)?;
    if ctx.main_hand && before != ctx.stack_nbt {
        return None;
    }
    let item = fastnbt::from_bytes::<Value>(&before).ok()?;
    if !package_valid(&item) {
        return None;
    }
    crate::with_world(ctx.world, |kinetics| {
        if let Some(step) = step
            && !kinetics
                .get(offset(from, step))
                .and_then(|be| be.conveyor.as_ref())
                .is_some_and(|c| c.connected(step.map(|v| -v)) && c.can_accept())
        {
            return None;
        }
        let conveyor = kinetics.get(from)?.conveyor.as_ref()?;
        if !conveyor.can_accept() || step.is_some_and(|step| !conveyor.connected(step)) {
            return None;
        }
        let snapshot = ctx.world.entity_snapshot(from)?;
        if crate::states()?.kind(snapshot.state) != Some(Kind::ChainConveyor) {
            return None;
        }
        let saved = fastnbt::from_bytes::<Data>(&snapshot.nbt).ok()?;
        if !pickup::same_items(&conveyor.data, &saved) {
            return None;
        }
        let mut after = (**conveyor).clone();
        let package = ChainPackage {
            position,
            item,
            just_flipped: false,
            visual_id: 0,
        };
        if let Some(step) = step {
            after.add_travel(step, package);
        } else {
            after.add_loop(package);
        }
        if creative {
            let be = kinetics.get_mut(from)?;
            be.conveyor.as_mut()?.data = after.data;
            be.dirty = true;
            crate::flush(ctx.world, kinetics);
            return Some(());
        }
        let mut fields = fastnbt::from_bytes::<HashMap<String, Value>>(&snapshot.nbt).ok()?;
        let chain = fastnbt::to_bytes(&after.data).ok()?;
        fields.extend(fastnbt::from_bytes::<HashMap<String, Value>>(&chain).ok()?);
        let replacement = fastnbt::to_bytes(&fields).ok()?;
        let committed = player_transactions::require().ok()?.compare(
            ctx.world,
            ctx.player,
            &[SlotEdit {
                slot,
                expected: &before,
                replacement: &[],
            }],
            Some(player_transactions::BlockEntityEdit {
                position: from,
                expected: &snapshot,
                replacement: &replacement,
            }),
        );
        if !committed {
            return None;
        }
        kinetics.get_mut(from)?.conveyor.as_mut()?.data = after.data;
        Some(())
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nearest_strand_uses_release_dots_and_rejects_misses() {
        let pos = Pos { x: 0, y: 0, z: 0 };
        let hit = pick_strand(pos, [6, 0, 0], false, [3., 0.375, 3.], [3., 0.375, 0.]).unwrap();
        assert!((hit.position - 1.97712).abs() < 0.01);
        assert!(pick_strand(pos, [6, 0, 0], false, [3., 2., 3.], [3., 2., 0.]).is_none());
        assert!(pick_strand(pos, [6, 0, 0], true, [3., 0.375, 3.], [3., 0.375, 0.5]).is_none());
    }
}
