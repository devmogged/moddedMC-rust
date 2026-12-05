//! Server-authoritative ChainPackageInteractionHandler and removal packet.
use super::*;
use crate::collider::Collider;
use moddedmc_api::{
    content::CollisionBox, interaction::PreUseRay, player_transactions::BlockEntityEdit,
};

#[derive(Clone, Copy)]
struct Target {
    owner: Pos,
    group: Option<usize>,
    index: usize,
    hit: f64,
}

fn hit_package(anchor: [f64; 3], eye: [f64; 3], end: [f64; 3]) -> Option<f64> {
    // The release targets the unswayed box position, nine pixels below the
    // chain. Its selection AABB expands by 0.45 around a half-block column.
    let center = [anchor[0], anchor[1] - 9. / 16., anchor[2]];
    Collider::from_shape(CollisionBox {
        min: [-0.45, -0.70, -0.45],
        max: [0.45, 0.70, 0.45],
    })
    .translate(center)
    .clip(eye, end)
}

fn pick(kinetics: &Kinetics, eye: [f64; 3], end: [f64; 3]) -> Option<Target> {
    if !eye.iter().chain(&end).all(|n| n.is_finite()) {
        return None;
    }
    let mut best: Option<Target> = None;
    // The existing visual tick indexes only conveyors with live packages. Do
    // not walk every kinetic block on ordinary vanilla use gestures.
    for owner in kinetics.chain_package_visuals.owners() {
        // A package can travel no farther than the maximum 32-block link.
        if [owner.x, owner.y, owner.z]
            .into_iter()
            .zip(eye)
            .any(|(a, b)| (f64::from(a) - b).abs() > 40.)
        {
            continue;
        }
        let Some(conveyor) = kinetics.get(owner).and_then(|be| be.conveyor.as_ref()) else {
            continue;
        };
        let mut inspect = |group, step, packages: &[ChainPackage]| {
            for (index, package) in packages.iter().enumerate() {
                if !package.position.is_finite() {
                    continue;
                }
                let anchor = package_position(owner, package.position, step, conveyor.reversed).0;
                if let Some(hit) = hit_package(anchor, eye, end)
                    && best.is_none_or(|target| hit < target.hit)
                {
                    best = Some(Target {
                        owner,
                        group,
                        index,
                        hit,
                    });
                }
            }
        };
        inspect(None, None, &conveyor.data.looping_packages);
        for (group, travel) in conveyor.data.travelling_packages.iter().enumerate() {
            let Some(step) = decode(&travel.target).filter(|step| conveyor.connected(*step)) else {
                continue;
            };
            if kinetics
                .get(offset(owner, step))
                .and_then(|be| be.conveyor.as_ref())
                .is_some_and(|peer| peer.connected(step.map(|n| -n)))
            {
                inspect(Some(group), Some(step), &travel.packages);
            }
        }
    }
    best
}

fn items(data: &Data, group: Option<usize>) -> Option<&[ChainPackage]> {
    match group {
        None => Some(&data.looping_packages),
        Some(group) => Some(&data.travelling_packages.get(group)?.packages),
    }
}

fn remove(data: &mut Data, target: Target) {
    match target.group {
        None => {
            data.looping_packages.remove(target.index);
        }
        Some(group) => {
            data.travelling_packages[group]
                .packages
                .remove(target.index);
        }
    }
}

/// Compare ownership rather than interpolated positions; the live package
/// may have advanced along the strand since the last persisted position.
pub(super) fn same_items(a: &Data, b: &Data) -> bool {
    let equal = |a: &[ChainPackage], b: &[ChainPackage]| {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.item == b.item)
    };
    a.connections == b.connections
        && equal(&a.looping_packages, &b.looping_packages)
        && a.travelling_packages.len() == b.travelling_packages.len()
        && a.travelling_packages
            .iter()
            .zip(&b.travelling_packages)
            .all(|(a, b)| a.target == b.target && equal(&a.packages, &b.packages))
}

pub(crate) fn pre_use_ray(ctx: &PreUseRay<'_>) -> bool {
    if !ctx.may_build {
        return false;
    }
    if targeting::pre_use_ray(ctx) {
        return true;
    }
    crate::with_world(ctx.world, |kinetics| {
        let Some(target) = pick(kinetics, ctx.eye, ctx.end) else {
            return false;
        };
        // InputEvents gives chain connection, riding, and port selection
        // priority over removing a package. Preserve their existing handlers.
        let held = fastnbt::from_bytes::<Value>(ctx.stack_nbt).ok();
        if held
            .as_ref()
            .and_then(item_id)
            .is_some_and(|id| matches!(id, crate::WRENCH | CHAIN | crate::logistics_port::FROG))
        {
            return false;
        }
        let main = ctx
            .player
            .player_selected_slot()
            .and_then(|slot| ctx.player.player_inventory_item(slot));
        let off = ctx.player.player_inventory_item(40);
        if (main.as_deref().is_some_and(|id| {
            package::is_package(id) || riding::rideable(id) || id == crate::logistics_port::FROG
        }) || off.as_deref().is_some_and(riding::rideable))
            && targeting::has_chain_target(kinetics, ctx.eye, ctx.end)
        {
            return false;
        }
        // A hit consumes the use even if the exact transfer cannot commit.
        // Never let a held item fall through and activate behind the package.
        let _ = transfer(ctx, kinetics, target);
        true
    })
}

fn transfer(ctx: &PreUseRay<'_>, kinetics: &mut Kinetics, target: Target) -> Option<()> {
    let pos = target.owner;
    let snapshot = ctx.world.entity_snapshot(pos)?;
    if crate::states()?.kind(snapshot.state) != Some(Kind::ChainConveyor) {
        return None;
    }
    let be = kinetics.get(pos)?;
    let conveyor = be.conveyor.as_ref()?;
    let saved = fastnbt::from_bytes::<Data>(&snapshot.nbt).ok()?;
    if !same_items(&conveyor.data, &saved) {
        return None;
    }
    let package = items(&conveyor.data, target.group)?.get(target.index)?;
    if !package_valid(&package.item) {
        return None;
    }
    let stack = fastnbt::to_bytes(&package.item).ok()?;
    let selected = ctx.player.player_selected_slot().filter(|slot| *slot < 9)?;
    let mut after = conveyor.data.clone();
    remove(&mut after, target);
    // Journaled cell transfers require the complete saved block entity,
    // including its host identity and coordinates. Replace only the chain
    // fields, preserving the other kinetic and host metadata exactly.
    let mut fields = fastnbt::from_bytes::<HashMap<String, Value>>(&snapshot.nbt).ok()?;
    let chain = fastnbt::to_bytes(&after).ok()?;
    fields.extend(fastnbt::from_bytes::<HashMap<String, Value>>(&chain).ok()?);
    let replacement = fastnbt::to_bytes(&fields).ok()?;
    let block = BlockEntityEdit {
        position: pos,
        expected: &snapshot,
        replacement: &replacement,
    };
    let committed = if ctx.player.player_inventory_stack(selected).is_none() {
        // Create sets the selected main-hand slot directly when it is empty.
        player_transactions::require().ok()?.compare(
            ctx.world,
            ctx.player,
            &[SlotEdit {
                slot: selected,
                expected: &[],
                replacement: &stack,
            }],
            Some(block),
        )
    } else {
        // Otherwise use vanilla inventory insertion and drop the exact remainder
        // at the player, in the same durable source-debit decision.
        player_transactions::require_durable_block_overflow_give()
            .ok()?
            .give_block(ctx.world, ctx.player, &stack, block)
    };
    if !committed {
        return None;
    }
    // The live kinetic cache and the saved cell now have the same owner image.
    kinetics.get_mut(pos)?.conveyor.as_mut()?.data = after;
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_box_bounds_select_below_chain_and_respect_clipped_ray() {
        let anchor = [3., 5., 7.];
        assert!(hit_package(anchor, [3., 4., 9.], [3., 4., 6.]).is_some());
        assert!(hit_package(anchor, [3., 4., 9.], [3., 4., 8.]).is_none());
        assert!(hit_package(anchor, [3.46, 4., 9.], [3.46, 4., 6.]).is_none());
    }
}
