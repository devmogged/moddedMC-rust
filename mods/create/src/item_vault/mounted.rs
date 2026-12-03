//! Create 6.0.10 ItemVaultMountedStorage: physical members each own their slots.
//! Capture a connected group before removing it; transform only the controller
//! metadata on disassembly, never swap the actual per-member inventories.

use super::*;
use crate::contraption::{Blocks, StructureTransform};

pub(crate) fn attachments(world: World<'_>, pos: Pos) -> Option<impl Iterator<Item = Pos>> {
    let group = resolve(world, pos, crate::states()?)?;
    Some(group.members().filter(move |&member| member != pos))
}

fn local(pos: Pos, anchor: Pos) -> Pos {
    Pos {
        x: pos.x - anchor.x,
        y: pos.y - anchor.y,
        z: pos.z - anchor.z,
    }
}

pub(crate) fn capture(world: World<'_>, pos: Pos, anchor: Pos) -> Option<Tag> {
    let states = crate::states()?;
    let mut group = resolve(world, pos, states)?;
    let (_, mut tag, _) = snapshot(world, pos, states)?;
    let inv = Inventory::load(&tag)?;
    inv.save(&mut tag);
    for key in ["x", "y", "z"] {
        tag.remove(key);
    }
    group.origin = local(group.origin, anchor);
    metadata(&mut tag, local(pos, anchor), group);
    tag.remove("LastKnownPos");
    Some(tag)
}

struct Mounted<'a> {
    tags: HashMap<Pos, (&'a Tag, bool)>,
    groups: Vec<Group>,
}

impl<'a> Mounted<'a> {
    fn read(blocks: &'a Blocks) -> Option<Self> {
        let mut tags = HashMap::new();
        let mut groups = Vec::new();
        for block in &blocks.block_list {
            let entry = blocks.palette.get(block.palette_index())?;
            if entry.name != ID {
                continue;
            }
            let x_axis = match entry.properties.get("axis")?.as_str() {
                "x" => true,
                "z" => false,
                _ => return None,
            };
            let [x, y, z] = block.local_pos();
            let pos = Pos { x, y, z };
            let tag = block.nbt.as_ref()?;
            Inventory::load(tag)?;
            if tags.insert(pos, (tag, x_axis)).is_some() {
                return None;
            }
            if owner(tag, pos)? == pos {
                groups.push(shape(tag, pos, x_axis)?);
            }
        }
        let mut seen = HashSet::new();
        for group in &groups {
            for pos in group.members() {
                let (tag, axis) = tags.get(&pos)?;
                if *axis != group.x_axis || owner(tag, pos)? != group.origin || !seen.insert(pos) {
                    return None;
                }
            }
        }
        (seen.len() == tags.len()).then_some(Self { tags, groups })
    }
}

pub(crate) fn validate(blocks: &Blocks) -> Option<()> {
    Mounted::read(blocks).map(|_| ())
}

type Placements = HashMap<Pos, (u32, Vec<u8>)>;

pub(crate) fn placements(
    blocks: &Blocks,
    transform: StructureTransform,
    excluded: Option<Pos>,
) -> Option<Placements> {
    let Mounted { tags, groups } = Mounted::read(blocks)?;
    if groups.is_empty() {
        return Some(HashMap::new());
    }
    let content = *CONTENT.get()?;
    let turns = transform.quarter_turns();
    let tilted = transform.axis != 1 && turns != 0;
    let mut placements = HashMap::new();
    for group in groups {
        let mut next = group;
        if transform.axis == 1 && turns % 2 != 0 {
            next.x_axis = !next.x_axis;
        }
        let moved: Vec<_> = group
            .members()
            .map(|pos| (pos, transform.apply([pos.x, pos.y, pos.z])))
            .collect();
        next.origin = moved.iter().map(|(_, p)| *p).reduce(|a, b| Pos {
            x: a.x.min(b.x),
            y: a.y.min(b.y),
            z: a.z.min(b.z),
        })?;
        if !tilted
            && next.members().collect::<HashSet<_>>() != moved.iter().map(|(_, p)| *p).collect()
        {
            return None;
        }
        for (old, pos) in moved {
            if Some(pos) == excluded {
                return None;
            }
            // A sideways rotation invalidates multiblock connectivity in the release.
            // Keep the original horizontal axis; let stationary connectivity reform.
            let next = if tilted {
                Group::singleton(pos, group.x_axis)
            } else {
                next
            };
            let mut tag = tags[&old].0.clone();
            metadata(&mut tag, pos, next);
            let state = (Vault {
                x_axis: next.x_axis,
                large: next.width == 3,
            })
            .id(content)?;
            if placements
                .insert(pos, (state, fastnbt::to_bytes(&tag).ok()?))
                .is_some()
            {
                return None;
            }
        }
    }
    Some(placements)
}

/// Insert into the mounted member using exact item components. The contraption's
/// existing merge-first traversal calls this once for occupied and once for empty slots.
pub(crate) fn insert(tag: &mut Tag, item: &Value, max: i32, amount: i32, merge: bool) -> i32 {
    if max <= 0 || amount <= 0 {
        return amount;
    }
    let Some(mut inv) = Inventory::load(tag) else {
        return amount;
    };
    let mut remaining = amount;
    for slot in &mut inv.slots {
        let before = match slot {
            Some(stored) if merge && same_item(stored, item, true) => count(stored),
            None if !merge => 0,
            _ => continue,
        };
        let accepted = remaining.min((max - before).max(0));
        if accepted == 0 {
            continue;
        }
        *slot = Some(with_count(item, before + accepted));
        remaining -= accepted;
        if remaining == 0 {
            break;
        }
    }
    if remaining != amount {
        inv.save(tag);
    }
    remaining
}

pub(crate) fn unload_mail(tag: &mut Tag, accept: &mut impl FnMut(&Value) -> bool) {
    let Some(mut inv) = Inventory::load(tag) else {
        return;
    };
    let mut changed = false;
    for slot in &mut inv.slots {
        if slot.as_ref().is_some_and(&mut *accept) {
            *slot = None;
            changed = true;
        }
    }
    if changed {
        inv.save(tag);
    }
}

pub(crate) fn any_item(tag: &Tag, matches: impl Fn(&Value) -> bool) -> bool {
    Inventory::load(tag).is_some_and(|inv| inv.slots.iter().flatten().any(matches))
}

pub(crate) fn occupied_slots(tag: &Tag, emit: &mut dyn FnMut(usize)) {
    if let Some(inv) = Inventory::load(tag) {
        for (slot, item) in inv.slots.iter().enumerate() {
            if item.is_some() {
                emit(slot);
            }
        }
    }
}

pub(crate) fn take(
    tag: &mut Tag,
    slot: usize,
    limit: i32,
    simulate: bool,
    accepts: impl Fn(&Value) -> bool,
) -> Option<Value> {
    let mut inv = Inventory::load(tag)?;
    let entry = inv.slots.get_mut(slot)?;
    let item = entry.as_ref().filter(|item| accepts(item))?;
    let amount = limit.min(count(item));
    let taken = with_count(item, amount);
    if !simulate {
        *entry = (count(item) > amount).then(|| with_count(item, count(item) - amount));
        inv.save(tag);
    }
    Some(taken)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contraption::PaletteEntry;

    #[test]
    fn mounted_group_requires_all_members_and_preserves_physical_inventory() {
        let origin = Pos { x: 0, y: 0, z: 0 };
        let member = Pos { x: 1, y: 0, z: 0 };
        let group = Group {
            origin,
            x_axis: true,
            width: 1,
            length: 2,
        };
        let mut blocks = Blocks::default();
        let mut palette = HashMap::new();
        let entry = PaletteEntry::parse("create:item_vault[axis=x,large=false]");
        let mut controller_tag = Tag::new();
        metadata(&mut controller_tag, origin, group);
        blocks.push(origin, entry.clone(), &mut palette).nbt = Some(controller_tag);
        assert!(validate(&blocks).is_none());
        let mut member_tag = Tag::new();
        metadata(&mut member_tag, member, group);
        let iron = fastnbt::nbt!({"id":"minecraft:iron_ingot","count":63i32,"components":{"minecraft:custom_name":"A"}});
        assert_eq!(insert(&mut member_tag, &iron, 64, 63, false), 0);
        assert_eq!(insert(&mut member_tag, &iron, 64, 3, true), 2);
        let different = fastnbt::nbt!({"id":"minecraft:iron_ingot","count":1i32,"components":{"minecraft:custom_name":"B"}});
        assert_eq!(insert(&mut member_tag, &different, 64, 1, true), 1);
        assert_eq!(insert(&mut member_tag, &different, 64, 1, false), 0);
        assert!(any_item(&member_tag, |item| same_item(item, &iron, true)
            && count(item) == 64));
        blocks.push(member, entry, &mut palette).nbt = Some(member_tag);
        assert!(validate(&blocks).is_some());
        let mut copy = Blocks::default();
        copy.append_at(Pos { x: 0, y: 0, z: 0 }, Pos { x: 3, y: 0, z: 2 }, &blocks);
        assert!(validate(&copy).is_some());
    }
}
