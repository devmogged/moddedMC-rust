//! The backpack store is the canonical linked-storage backend. Membership and
//! linker mutations in this module are confined to that single saved record.
//! Physical stack/block transitions need the host durable-transfer journal.
use super::*;
use std::collections::BTreeSet;

pub const LINKER: &str = "sophisticatedcore:ender_linker";
pub const LINK: u64 = 80;
pub const UNLINK: u64 = 81;
pub const CLEAR: u64 = 82;

pub fn control_icon(id: &str, name: &str) -> Stack {
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(id.into())),
        ("count", Value::Int(1)),
        (
            "components",
            Value::Compound(HashMap::from([(
                "minecraft:custom_name".into(),
                Value::String(name.into()),
            )])),
        ),
    ]))
    .ok()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Group {
    owner: [u8; 16],
    primary: u64,
    endpoints: BTreeSet<u64>,
    generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct View {
    pub group: u64,
    pub canonical: u64,
    pub generation: u64,
    pub carrier_tier: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Linker {
    Blank,
    Target(u64),
}

pub(super) fn target(raw: &[u8]) -> Option<u64> {
    match linker(raw)? {
        Linker::Target(id) => Some(id),
        Linker::Blank => None,
    }
}

impl Group {
    pub(super) fn primary(&self) -> u64 {
        self.primary
    }
}

fn linker(raw: &[u8]) -> Option<Linker> {
    if single_item_id(raw)?.as_str() != LINKER {
        return None;
    }
    let fields = stack_fields(raw)?;
    let Some(components) = fields.get("components") else {
        return Some(Linker::Blank);
    };
    let Value::Compound(components) = components else {
        return None;
    };
    if let Some(removed) = components.get("!minecraft:custom_data")
        && (components.contains_key("minecraft:custom_data")
            || !matches!(removed, Value::Compound(fields) if fields.is_empty()))
    {
        return None;
    }
    match components.get("minecraft:custom_data") {
        None => Some(Linker::Blank),
        Some(Value::Compound(data)) => match data.get("moddedmc:data") {
            None => Some(Linker::Blank),
            Some(Value::ByteArray(raw)) => {
                let bytes: Vec<_> = raw.iter().map(|v| *v as u8).collect();
                Some(Linker::Target(decode_id(&bytes)?))
            }
            _ => None,
        },
        _ => None,
    }
}

fn set_target(raw: &[u8], target: Option<u64>) -> Option<Vec<u8>> {
    linker(raw)?;
    let mut fields = stack_fields(raw)?;
    let Value::Compound(components) = fields
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    components.remove("!minecraft:custom_data");
    let Value::Compound(data) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    if let Some(id) = target {
        data.insert(
            "moddedmc:data".into(),
            Value::ByteArray(fastnbt::ByteArray::new(
                id.to_le_bytes().map(|v| v as i8).to_vec(),
            )),
        );
    } else {
        data.remove("moddedmc:data");
    }
    fastnbt::to_bytes(&fields).ok()
}

impl Store {
    pub fn group_view(&self, endpoint: u64, carrier_tier: u8) -> Option<View> {
        self.groups.iter().find_map(|(&id, group)| {
            group.endpoints.contains(&endpoint).then_some(View {
                group: id,
                canonical: group.primary,
                generation: group.generation,
                carrier_tier,
            })
        })
    }

    pub fn canonical(&self, endpoint: u64) -> u64 {
        self.group_view(endpoint, 0)
            .map_or(endpoint, |view| view.canonical)
    }

    pub(super) fn clone_linked_endpoint(&mut self, endpoint: u64, tier: u8) -> Option<u64> {
        let view = self.group_view(endpoint, tier)?;
        let generation = view.generation.checked_add(1)?;
        let id = self.reserve(tier)?;
        let group = self.groups.get_mut(&view.group)?;
        group.endpoints.insert(id);
        group.generation = generation;
        Some(id)
    }

    pub(super) fn rekey_endpoint(&mut self, old: u64, new: u64) -> Option<()> {
        if let Some(view) = self.group_view(old, 0) {
            let group = self.groups.get_mut(&view.group)?;
            group.generation = group.generation.checked_add(1)?;
            group.endpoints.remove(&old);
            group.endpoints.insert(new);
            if group.primary == old {
                group.primary = new;
            }
        }
        Some(())
    }

    pub fn valid_groups(&self) -> bool {
        let mut seen = BTreeSet::new();
        self.groups.iter().all(|(&id, group)| {
            id != 0
                && !self.bags.contains_key(&id)
                && group.generation > 0
                && group.endpoints.contains(&group.primary)
                && group.endpoints.iter().all(|endpoint| {
                    seen.insert(*endpoint)
                        && !self.nested(*endpoint)
                        && self.bags.get(endpoint).is_some_and(|bag| {
                            bag.valid()
                                && !bag.has_children()
                                && !bag.has_inception()
                                && (*endpoint == group.primary || empty_except(bag, None))
                        })
                })
        })
    }

    /// The linker is already inside a managed backpack slot. No external
    /// carrier or player slot is rewritten: the caller persists the entire
    /// Store once, then reopens the menu. A future journal adapter can call
    /// the same admission rules with physical-slot/block preimages instead.
    pub fn link_slot(
        &mut self,
        endpoint: u64,
        owner: [u8; 16],
        expected: &Stack,
    ) -> Result<(), &'static str> {
        let backing = self.canonical(endpoint);
        let bag = self.bags.get(&backing).ok_or("Missing backpack storage.")?;
        if !same_stack(&bag.items[0], expected) {
            return Err("Linker slot changed. Reopen the backpack.");
        }
        let raw = expected
            .as_deref()
            .ok_or("Put one Ender Linker in the first slot.")?;
        let replacement = self.enroll(endpoint, owner, raw, Some(0))?;
        // The secondary has its own empty physical record, not the canonical one.
        self.bags.get_mut(&backing).unwrap().items[0] = replacement;
        Ok(())
    }

    pub(super) fn enroll(
        &mut self,
        endpoint: u64,
        owner: [u8; 16],
        raw: &[u8],
        linker_slot: Option<usize>,
    ) -> Result<Stack, &'static str> {
        let backing = self.canonical(endpoint);
        let bag = self.bags.get(&backing).ok_or("Missing backpack storage.")?;
        if self.nested(endpoint) || bag.has_inception() || bag.has_children() {
            return Err("Linked storage with nested backpacks is not supported yet.");
        }
        let state = linker(raw).ok_or("Use one valid Ender Linker.")?;
        match (self.group_view(endpoint, 0), state) {
            (Some(view), Linker::Blank) => set_target(raw, Some(view.group))
                .map(Some)
                .ok_or("Invalid linker data."),
            (Some(_), Linker::Target(_)) => Err("Backpack is already linked."),
            (None, Linker::Blank) => {
                let id = self
                    .next_id()
                    .ok_or("Linked storage identity limit reached.")?;
                let replacement = set_target(raw, Some(id)).ok_or("Invalid linker data.")?;
                self.next = id;
                self.groups.insert(
                    id,
                    Group {
                        owner,
                        primary: endpoint,
                        endpoints: BTreeSet::from([endpoint]),
                        generation: 1,
                    },
                );
                Ok(Some(replacement))
            }
            (None, Linker::Target(id)) => {
                if !empty_except(bag, linker_slot) {
                    return Err("A secondary backpack must have no other contents or upgrades.");
                }
                let group = self
                    .groups
                    .get_mut(&id)
                    .ok_or("Linker target no longer exists.")?;
                let generation = group
                    .generation
                    .checked_add(1)
                    .ok_or("Group revision limit reached.")?;
                group.endpoints.insert(endpoint);
                group.generation = generation;
                Ok(None)
            }
        }
    }

    pub fn clear_linker(&mut self, endpoint: u64, expected: &Stack) -> Result<(), &'static str> {
        let backing = self.canonical(endpoint);
        let bag = self
            .bags
            .get_mut(&backing)
            .ok_or("Missing backpack storage.")?;
        if !same_stack(&bag.items[0], expected) {
            return Err("Linker slot changed. Reopen the backpack.");
        }
        let raw = expected
            .as_deref()
            .ok_or("Put a bound Ender Linker in the first slot.")?;
        if !matches!(linker(raw), Some(Linker::Target(_))) {
            return Err("Put a bound Ender Linker in the first slot.");
        }
        bag.items[0] = Some(set_target(raw, None).ok_or("Invalid linker data.")?);
        Ok(())
    }

    /// Explicit secondary detach retains canonical contents and restores its
    /// own empty bag. The source forbids ordinary primary unregister.
    pub fn unlink_secondary(&mut self, view: View, endpoint: u64) -> Result<(), &'static str> {
        if self.group_view(endpoint, view.carrier_tier) != Some(view) {
            return Err("Linked storage changed. Reopen the backpack.");
        }
        let group = self
            .groups
            .get_mut(&view.group)
            .ok_or("Group is missing.")?;
        if group.primary == endpoint {
            return Err("The primary backpack cannot be unlinked.");
        }
        let generation = group
            .generation
            .checked_add(1)
            .ok_or("Group revision limit reached.")?;
        group.endpoints.remove(&endpoint);
        group.generation = generation;
        Ok(())
    }

    pub fn matches_page(&self, ctx: Context, before: &[Stack]) -> bool {
        self.valid_context(ctx)
            && self
                .bags
                .get(&self.canonical(ctx.bag))
                .and_then(|bag| bag.page(ctx.page))
                .is_some_and(|current| {
                    current.len() == before.len()
                        && current.iter().zip(before).all(|(a, b)| same_stack(a, b))
                })
    }
}

fn empty_except(bag: &Bag, exception: Option<usize>) -> bool {
    bag.captured_mobs.is_empty()
        && bag
            .items
            .iter()
            .enumerate()
            .all(|(slot, stack)| Some(slot) == exception || stack.is_none())
        && bag.upgrades.iter().all(Option::is_none)
}
