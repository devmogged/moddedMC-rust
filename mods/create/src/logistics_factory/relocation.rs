//! Relocate a panel into a vacant slot on an existing matching gauge.
//! All loaded reciprocal references must be valid before publishing a move.
use super::*;
use moddedmc_api::entities::Entity;

struct Edit {
    pos: Pos,
    before: EntitySnapshot,
    fields: Compound,
}

fn edit<'a>(world: World<'_>, edits: &'a mut Vec<Edit>, pos: Pos) -> Option<&'a mut Edit> {
    if let Some(index) = edits.iter().position(|edit| edit.pos == pos) {
        return edits.get_mut(index);
    }
    let before = world.entity_snapshot(pos)?;
    let fields = fastnbt::from_bytes(&before.nbt).ok()?;
    edits.push(Edit {
        pos,
        before,
        fields,
    });
    edits.last_mut()
}

fn replace_position(
    positions: &mut [PanelPosition],
    old: &PanelPosition,
    new: &PanelPosition,
) -> bool {
    if positions.iter().filter(|pos| *pos == old).count() != 1 || positions.contains(new) {
        return false;
    }
    for pos in positions {
        if pos == old {
            *pos = new.clone();
        }
    }
    true
}

fn replace_connection(links: &mut [Connection], old: &PanelPosition, new: &PanelPosition) -> bool {
    if links.iter().filter(|link| &link.position == old).count() != 1
        || links.iter().any(|link| &link.position == new)
    {
        return false;
    }
    for link in links {
        if &link.position == old {
            link.position = new.clone();
        }
    }
    true
}

fn within_link_range(a: Pos, b: Pos) -> bool {
    let delta = [
        i64::from(a.x) - i64::from(b.x),
        i64::from(a.y) - i64::from(b.y),
        i64::from(a.z) - i64::from(b.z),
    ];
    delta.iter().all(|d| d.abs() < 24) && delta.iter().map(|d| d * d).sum::<i64>() < 24 * 24
}

fn plan(
    world: World<'_>,
    player: Entity<'_>,
    session: &Session,
    dest: Pos,
    dest_slot: usize,
) -> Option<Vec<Edit>> {
    let (before, fields, panel) = session_valid(world, player, session)?;
    let p = player.as_player()?.position();
    let distance = [
        p.x.floor() - f64::from(session.pos.x),
        p.y.floor() - f64::from(session.pos.y),
        p.z.floor() - f64::from(session.pos.z),
    ]
    .iter()
    .map(|d| d * d)
    .sum::<f64>();
    if distance >= 256. {
        return None;
    }
    let source_state = state(before.state)?;
    if boolean(&fields, "Restocker")
        || packager::is_packager(read(world, shift(session.pos, source_state.outward() ^ 1)))
    {
        return None;
    }
    let (dest_before, dest_state, dest_fields) = snapshot(world, dest)?;
    if dest_before.state != before.state
        || !same_surface(session.pos, source_state, dest, dest_state)
        || dest_fields.contains_key(SLOTS[dest_slot])
        || boolean(&dest_fields, "Restocker")
        || packager::is_packager(read(world, shift(dest, dest_state.outward() ^ 1)))
    {
        return None;
    }
    // Reject a destination that would overwrite an inaccessible panel block.
    for slot in 0..4 {
        if let Some(panel) = slot_fields(&dest_fields, slot)
            && !stock::frequency(&panel)
                .is_some_and(|freq| network::may_interact(world, freq, player))
        {
            return None;
        }
    }
    let old = PanelPosition::new(session.pos, session.slot);
    let new = PanelPosition::new(dest, dest_slot);
    let incoming = list::<Connection>(&panel, "TargetedBy")?;
    let outgoing = list::<PanelPosition>(&panel, "Targeting")?;
    let supports = list::<Connection>(&panel, "TargetedByLinks")?;
    let mut edits = vec![Edit {
        pos: session.pos,
        before,
        fields,
    }];
    if dest != session.pos {
        edits.push(Edit {
            pos: dest,
            before: dest_before,
            fields: dest_fields,
        });
    }
    for link in incoming {
        let (pos, slot) = link.position.location()?;
        if link.position == old || !within_link_range(pos, dest) {
            return None;
        }
        let edit = edit(world, &mut edits, pos)?;
        state(edit.before.state)?;
        let mut peer = slot_fields(&edit.fields, slot)?;
        let mut links = list::<PanelPosition>(&peer, "Targeting")?;
        if !replace_position(&mut links, &old, &new) || !put_list(&mut peer, "Targeting", &links) {
            return None;
        }
        put(&mut edit.fields, slot, peer);
    }
    for target in outgoing {
        let (pos, slot) = target.location()?;
        if target == old || !within_link_range(pos, dest) {
            return None;
        }
        let edit = edit(world, &mut edits, pos)?;
        state(edit.before.state)?;
        let mut peer = slot_fields(&edit.fields, slot)?;
        let mut links = list::<Connection>(&peer, "TargetedBy")?;
        if !replace_connection(&mut links, &old, &new) || !put_list(&mut peer, "TargetedBy", &links)
        {
            return None;
        }
        put(&mut edit.fields, slot, peer);
    }
    for support in supports {
        let (pos, _) = support.position.location()?;
        if !within_link_range(pos, dest) {
            return None;
        }
        let edit = edit(world, &mut edits, pos)?;
        support_state(edit.before.state)?;
        let mut links = list::<PanelPosition>(&edit.fields, "LinkedGauges")?;
        if !replace_position(&mut links, &old, &new)
            || !put_list(&mut edit.fields, "LinkedGauges", &links)
        {
            return None;
        }
    }
    edits[0].fields.remove(SLOTS[session.slot]);
    edits[0].fields.remove("Freq");
    put(&mut edit(world, &mut edits, dest)?.fields, dest_slot, panel);
    Some(edits)
}

pub(super) fn move_panel(
    world: World<'_>,
    player: Entity<'_>,
    session: &Session,
    dest: Pos,
    dest_slot: usize,
) -> bool {
    let Some(mut edits) = plan(world, player, session, dest, dest_slot) else {
        return false;
    };
    // Commit the source last: the other writes are guarded and can be reverted
    // on failure. This is not a durable multi-block crash transaction.
    edits.rotate_left(1);
    let Some(encoded) = edits
        .iter()
        .map(|e| {
            fastnbt::to_bytes(&e.fields)
                .ok()
                .filter(|b| b.len() <= 60_000)
        })
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let source = edits.last().expect("source edit");
    let remove_source = !SLOTS.iter().any(|slot| source.fields.contains_key(*slot));
    let replacement = if remove_source {
        let Some(s) = state(source.before.state) else {
            return false;
        };
        let Some(id) = CONTENT.get().and_then(|c| {
            c.state(if s.wet {
                "minecraft:water"
            } else {
                "minecraft:air"
            })
        }) else {
            return false;
        };
        Some(id)
    } else {
        None
    };
    for (i, (edit, bytes)) in edits.iter().zip(&encoded).enumerate() {
        let ok = if i + 1 == edits.len()
            && let Some(id) = replacement
        {
            world.compare_replace_entity(edit.pos, &edit.before, id, None)
        } else {
            world.compare_entity(edit.pos, &edit.before, bytes)
        };
        if !ok {
            for (prior, published) in edits[..i].iter().zip(&encoded[..i]).rev() {
                let after = EntitySnapshot {
                    state: prior.before.state,
                    incarnation: prior.before.incarnation,
                    nbt: published.clone(),
                };
                let _ = world.compare_entity(prior.pos, &after, &prior.before.nbt);
            }
            return false;
        }
    }
    for edit in edits {
        if support_state(edit.before.state).is_some()
            && let Some(panels) = support_panels(world, edit.pos)
        {
            index_support(world, edit.pos, panels);
        }
    }
    if let Some(effects) = crate::EFFECTS.get() {
        effects.play_sound(
            world,
            [
                f64::from(dest.x) + 0.5,
                f64::from(dest.y) + 0.5,
                f64::from(dest.z) + 0.5,
            ],
            "minecraft:block.copper.break",
            moddedmc_api::effects::SOUND_BLOCKS,
            1.,
            1.,
        );
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reciprocal_rewrite_preserves_order_amount_and_bend() {
        let old = PanelPosition::new(Pos { x: 1, y: 2, z: 3 }, 2);
        let new = PanelPosition::new(Pos { x: 2, y: 2, z: 3 }, 0);
        let other = PanelPosition::new(Pos { x: 3, y: 2, z: 3 }, 1);
        let mut positions = vec![other.clone(), old.clone()];
        assert!(replace_position(&mut positions, &old, &new));
        assert_eq!(positions, vec![other.clone(), new.clone()]);
        assert!(!replace_position(&mut positions, &old, &new));
        let mut links = vec![Connection {
            position: old.clone(),
            amount: 7,
            arrow_bending: 3,
        }];
        assert!(replace_connection(&mut links, &old, &new));
        assert_eq!(
            links[0],
            Connection {
                position: new,
                amount: 7,
                arrow_bending: 3
            }
        );
    }
}
