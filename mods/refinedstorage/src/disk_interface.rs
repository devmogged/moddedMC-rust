//! Six disk slots, persistent settings and exact cartridge ownership.
//! Digital network transfers commit both owners through durable multi-entity CAS.
use crate::{
    Runtime, decorated, disk,
    fluid_storage::{self, Resource},
    indicator,
    network::Network,
    player_storage,
    settings::{self, Compound, Settings},
    stack::Stack,
    storage_policy::{self, Access, Target},
    transfer::{FILTER_SLOTS, Port, Upgrade},
};
use fastnbt::Value;
use moddedmc_api::{
    Player, Pos,
    content::{EntitySnapshot, World},
    interaction::{BlockUseResult, PlayerWillDestroy, UseBlock},
    inventory_menu::{Action, Control},
    multi_entity_cas::Participant,
};

const KEY: &str = "refinedstorage_disk_interface";
const MODE: u64 = 1860;
const FILTER_RESOURCE: u64 = 1861;
const INPUTS: usize = 3;
const SLOTS: usize = 6;

/// Released processResult: a failed input does not monopolize the ticker.
/// Success (including a full output tray) or partial transfer ends the tick.
enum InputResult<T = ()> {
    Ready,
    Blocked,
    Pending,
    Transfer(Stack, T),
}

pub struct Interface {
    pub disks: [Option<Stack>; SLOTS],
    pub policy: Port,
    pub extract: bool,
    pub fluid_filters: [Option<Resource>; FILTER_SLOTS],
    /// Vanilla menu actions do not expose the click button. A dedicated
    /// selector replaces the release's alternate (right-click) factory.
    pub(crate) fluid_edit: bool,
}

impl Default for Interface {
    fn default() -> Self {
        Self {
            disks: std::array::from_fn(|_| None),
            policy: Port::defaults(false),
            extract: false,
            fluid_filters: std::array::from_fn(|_| None),
            fluid_edit: false,
        }
    }
}

impl Settings for Interface {
    fn decode(root: &Compound) -> Option<Self> {
        let Some(raw) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(raw) = raw else {
            return None;
        };
        let mut state = Self {
            policy: Port::decode(raw, false)?,
            extract: match raw.get("extract")? {
                Value::Byte(0) => false,
                Value::Byte(1) => true,
                _ => return None,
            },
            ..Self::default()
        };
        if state
            .policy
            .upgrades
            .iter()
            .any(|item| item.id == crate::regulator::ID)
        {
            return None;
        }
        let Value::List(disks) = raw.get("disks")? else {
            return None;
        };
        if disks.len() != SLOTS {
            return None;
        }
        for (slot, entry) in state.disks.iter_mut().zip(disks) {
            let Value::Compound(entry) = entry else {
                return None;
            };
            if !entry.is_empty() {
                let stack = Stack::parse(&fastnbt::to_bytes(entry).ok()?)?;
                disk::load_cartridge(&stack)?;
                *slot = Some(stack);
            }
        }
        if let Some(raw) = raw.get("fluid_edit") {
            state.fluid_edit = match raw {
                Value::Byte(0) => false,
                Value::Byte(1) => true,
                _ => return None,
            };
        }
        if let Some(raw) = raw.get("fluid_filters") {
            let Value::List(entries) = raw else {
                return None;
            };
            if entries.len() != FILTER_SLOTS {
                return None;
            }
            for ((slot, item_filter), entry) in state
                .fluid_filters
                .iter_mut()
                .zip(state.policy.filters.iter())
                .zip(entries)
            {
                let Value::Compound(fields) = entry else {
                    return None;
                };
                if fields.is_empty() {
                    continue;
                }
                if item_filter.is_some() {
                    return None;
                }
                let mut records = fluid_storage::decode_records(&Value::List(vec![entry.clone()]))?;
                let record = records.pop()?;
                if record.amount != fluid_storage::BUCKET {
                    return None;
                }
                *slot = Some(record.resource);
            }
        }
        Some(state)
    }

    fn encode(&self, root: &mut Compound) -> Option<()> {
        let mut raw = Compound::new();
        self.policy.encode(&mut raw)?;
        raw.insert("extract".into(), Value::Byte(i8::from(self.extract)));
        raw.insert("fluid_edit".into(), Value::Byte(i8::from(self.fluid_edit)));
        let mut fluids = Vec::with_capacity(FILTER_SLOTS);
        for (fluid, item) in self.fluid_filters.iter().zip(self.policy.filters.iter()) {
            let entry = if let Some(resource) = fluid {
                if item.is_some() {
                    return None;
                }
                let Value::List(mut records) =
                    fluid_storage::encode_records(&[fluid_storage::Record {
                        resource: resource.clone(),
                        amount: fluid_storage::BUCKET,
                    }])
                else {
                    return None;
                };
                records.pop()?
            } else {
                Value::Compound(Compound::new())
            };
            fluids.push(entry);
        }
        raw.insert("fluid_filters".into(), Value::List(fluids));
        let mut disks = Vec::with_capacity(SLOTS);
        for slot in &self.disks {
            let entry = if let Some(stack) = slot {
                disk::load_cartridge(stack)?;
                fastnbt::from_bytes::<Compound>(&stack.raw).ok()?
            } else {
                Compound::new()
            };
            disks.push(Value::Compound(entry));
        }
        raw.insert("disks".into(), Value::List(disks));
        root.insert(KEY.into(), Value::Compound(raw));
        Some(())
    }
}

impl Interface {
    fn set_filter(&mut self, index: usize, item: Option<&Stack>) -> bool {
        let Some(slot) = self.fluid_filters.get_mut(index) else {
            return false;
        };
        if let Some(fluid) = item
            .filter(|_| self.fluid_edit)
            .and_then(fluid_storage::from_bucket)
        {
            let changed = slot.as_ref() != Some(&fluid);
            *slot = Some(fluid);
            return self.policy.filters.set(index, None) || changed;
        }
        let fluid_removed = slot.take().is_some();
        self.policy.filters.set(index, item) || fluid_removed
    }

    fn allows_fluid(&self, resource: &Resource) -> bool {
        let found = self.fluid_filters.iter().flatten().any(|filter| {
            if self.policy.fuzzy {
                filter.id == resource.id
            } else {
                filter == resource
            }
        });
        found == self.policy.allowlist
    }

    fn install(&mut self, item: &Stack) -> bool {
        if disk::load_cartridge(item).is_none() {
            return false;
        }
        let Some(slot) = self.disks[..INPUTS].iter_mut().find(|slot| slot.is_none()) else {
            return false;
        };
        *slot = Some(item.clone());
        true
    }

    /// Plan one successful input operation. A failed input may be skipped;
    /// a partial transfer or completion ends the current work cycle.
    fn prepare_work<T>(
        &mut self,
        mut classify: impl FnMut(&Stack, &disk::Disk, &Self) -> InputResult<T>,
    ) -> Option<Option<T>> {
        for input in 0..INPUTS {
            let Some(stack) = &self.disks[input] else {
                continue;
            };
            let disk = disk::load_cartridge(stack)?;
            match classify(stack, &disk, self) {
                InputResult::Blocked => continue,
                InputResult::Pending => return None,
                InputResult::Transfer(replacement, edit) => {
                    self.disks[input] = Some(replacement);
                    return Some(Some(edit));
                }
                InputResult::Ready => {
                    let output = (INPUTS..SLOTS).find(|&i| self.disks[i].is_none())?;
                    self.disks[output] = self.disks[input].take();
                    return Some(None);
                }
            }
        }
        None
    }

    #[cfg(test)]
    fn complete_ready(
        &mut self,
        classify: impl FnMut(&Stack, &disk::Disk, &Self) -> InputResult,
    ) -> bool {
        self.prepare_work(classify).is_some()
    }
}

fn cartridge_ready(disk: &disk::Disk, state: &Interface) -> bool {
    if state.extract {
        !disk.tier.unlimited() && disk.remaining() == 0
    } else {
        !disk
            .items
            .iter()
            .any(|entry| state.policy.allows(&entry.sample))
            && !disk
                .fluids
                .iter()
                .any(|entry| state.allows_fluid(&entry.resource))
    }
}

fn transfer_quota(disk: &disk::Disk, policy: &Port) -> u64 {
    if disk.tier.fluid() {
        if policy.rate() == 64 { 16_000 } else { 1_000 }
    } else {
        u64::from(policy.rate())
    }
}

/// Stage both sides of one resource transfer without writing either owner.
/// A target may accept less than the simulated cartridge quota. Rebuild the
/// cartridge from the original contents for that exact accepted amount.
/// The caller commits both complete preimages together (#541).
fn prepare_pair<T>(
    stack: &Stack,
    disk: &disk::Disk,
    extract: bool,
    wanted: u64,
    mut change: impl FnMut(&mut disk::Disk, u64, bool) -> u64,
    prepare_target: impl FnOnce(u64) -> Option<(T, u64)>,
) -> Option<(Stack, T, u64)> {
    let mut candidate = disk.clone();
    let possible = change(&mut candidate, wanted, extract);
    if possible == 0 || possible > wanted {
        return None;
    }
    let (edit, accepted) = prepare_target(possible)?;
    if accepted == 0 || accepted > possible {
        return None;
    }
    if accepted != possible {
        candidate = disk.clone();
        if change(&mut candidate, accepted, extract) != accepted {
            return None;
        }
    }
    Some((
        disk::replace_cartridge_contents(stack, &candidate)?,
        edit,
        accepted,
    ))
}

type PreparedPair = (Stack, (EntitySnapshot, Vec<u8>), u64);
type TargetEdit = (Pos, EntitySnapshot, Vec<u8>);

fn transfer_result(target: &Target, pair: PreparedPair) -> InputResult<TargetEdit> {
    let (stack, (before, bytes), _) = pair;
    InputResult::Transfer(stack, (target.site, before, bytes))
}

fn prepare_item_pair(
    world: World<'_>,
    stack: &Stack,
    disk: &disk::Disk,
    extract: bool,
    item: &Stack,
    wanted: u64,
    target: &Target,
) -> Option<PreparedPair> {
    prepare_pair(
        stack,
        disk,
        extract,
        wanted,
        |cell, amount, insert| {
            let amount = u32::try_from(amount).unwrap_or(u32::MAX);
            u64::from(if insert {
                cell.insert(item, amount)
            } else {
                cell.withdraw(item, amount)
            })
        },
        |amount| {
            let (before, bytes, moved) =
                target.prepare_move(world, item, u32::try_from(amount).ok()?, !extract)?;
            Some(((before, bytes), u64::from(moved.accepted)))
        },
    )
}

fn prepare_fluid_pair(
    world: World<'_>,
    stack: &Stack,
    disk: &disk::Disk,
    extract: bool,
    resource: &Resource,
    wanted: u64,
    target: &Target,
) -> Option<PreparedPair> {
    prepare_pair(
        stack,
        disk,
        extract,
        wanted,
        |cell, amount, insert| fluid_storage::change_disk(cell, resource, amount, insert),
        |amount| {
            let (before, bytes, (accepted, _)) =
                target.prepare_fluid_move(world, resource, amount, !extract)?;
            Some(((before, bytes), accepted))
        },
    )
}

/// Read-only transfer preparation. A rejected capacity/filter check does not
/// edit either owner. Unknown external sources are deliberately not treated
/// as empty. A positive plan carries the target's exact preimage and edit.
fn classify(
    world: World<'_>,
    stack: &Stack,
    disk: &disk::Disk,
    state: &Interface,
    targets: &[Target],
    external: bool,
) -> Option<InputResult<TargetEdit>> {
    if cartridge_ready(disk, state) {
        return Some(InputResult::Ready);
    }
    if external {
        return Some(InputResult::Pending);
    }
    let policy = &state.policy;
    let quota = transfer_quota(disk, policy);
    if state.extract {
        let mut available = false;
        for target in targets {
            if target.policy.access == Access::Insert {
                continue;
            }
            for entry in target
                .records(world)?
                .into_iter()
                .filter(|_| !disk.tier.fluid())
            {
                if !policy.allows(&entry.sample) {
                    continue;
                }
                available = true;
                if let Some(pair) = prepare_item_pair(
                    world,
                    stack,
                    disk,
                    true,
                    &entry.sample,
                    entry.count.min(quota),
                    target,
                ) {
                    return Some(transfer_result(target, pair));
                }
            }
            for entry in target
                .fluid_records(world)?
                .into_iter()
                .filter(|_| disk.tier.fluid())
            {
                if state.allows_fluid(&entry.resource) {
                    available = true;
                    if let Some(pair) = prepare_fluid_pair(
                        world,
                        stack,
                        disk,
                        true,
                        &entry.resource,
                        entry.amount.min(quota),
                        target,
                    ) {
                        return Some(transfer_result(target, pair));
                    }
                }
            }
        }
        return Some(if available {
            InputResult::Blocked
        } else {
            InputResult::Ready
        });
    }
    for target in targets {
        for entry in &disk.items {
            if policy.allows(&entry.sample)
                && let Some(pair) = prepare_item_pair(
                    world,
                    stack,
                    disk,
                    false,
                    &entry.sample,
                    entry.count.min(quota),
                    target,
                )
            {
                return Some(transfer_result(target, pair));
            }
        }
        for entry in &disk.fluids {
            if state.allows_fluid(&entry.resource)
                && let Some(pair) = prepare_fluid_pair(
                    world,
                    stack,
                    disk,
                    false,
                    &entry.resource,
                    entry.amount.min(quota),
                    target,
                )
            {
                return Some(transfer_result(target, pair));
            }
        }
    }
    Some(InputResult::Blocked)
}

pub fn work(api: Runtime, world: World<'_>, site: Pos, net: &Network) {
    let Some((before, replacement, edit)) =
        settings::prepare::<Interface, _>(world, site, |state| {
            if !state.policy.enabled(world.has_neighbor_signal(site)) {
                return None;
            }
            let targets = storage_policy::targets(api, world, net, !state.extract)?;
            state.prepare_work(|stack, disk, state| {
                classify(
                    world,
                    stack,
                    disk,
                    state,
                    &targets,
                    !net.external.is_empty(),
                )
                .unwrap_or(InputResult::Pending)
            })
        })
    else {
        return;
    };
    if let Some((target, target_before, target_bytes)) = edit {
        // Neither replacement is published if either participant changed.
        api.multi_entity_cas.compare(
            world,
            &[
                Participant {
                    position: site,
                    expected: &before,
                    replacement: &replacement,
                },
                Participant {
                    position: target,
                    expected: &target_before,
                    replacement: &target_bytes,
                },
            ],
        );
    } else {
        world.compare_entity(site, &before, &replacement);
    }
}

pub fn use_block(
    api: Runtime,
    ctx: &mut UseBlock<'_>,
    player: &Player<'_>,
    held: Option<&Stack>,
) -> BlockUseResult {
    if let Some(item) = held {
        let is_disk = disk::Tier::from_item(&item.id).is_some();
        if !is_disk
            && !matches!(
                Upgrade::from_item(&item.id),
                Some(Upgrade::Speed | Upgrade::Stack)
            )
        {
            return BlockUseResult::TryEmptyHand;
        }
        let prepared = settings::prepare::<Interface, _>(ctx.world, ctx.position, |state| {
            (if is_disk {
                state.install(item)
            } else {
                state.policy.install_item(item)
            })
            .then_some(())
        });
        if prepared.is_some_and(|(before, bytes, ())| {
            player_storage::debit_held(api, ctx, item, 1, ctx.position, &before, &bytes)
        }) {
            ctx.action_bar("Disk Interface item installed");
        } else {
            ctx.action_bar("Invalid item, full interface or inventory changed");
        }
        return BlockUseResult::Success;
    }
    let _ = crate::show(player, ctx.world, ctx.position, 0, crate::Opened::AtBlock);
    BlockUseResult::Success
}

pub fn render(
    world: World<'_>,
    site: Pos,
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) -> Option<String> {
    let state = settings::load::<Interface>(world, site)?;
    for (index, stack) in state.disks.iter().enumerate() {
        if let Some(stack) = stack {
            slots[index] = indicator(&stack.id);
            controls.push(Control {
                slot: index as u8,
                tag: crate::EJECT_DISK + index as u64,
            });
        }
    }
    for (index, filter) in state.policy.filters.iter().enumerate() {
        slots[9 + index] = if let Some(fluid) = &state.fluid_filters[index] {
            let label = format!("Fluid: {}", fluid.id);
            Stack::of(
                fluid_storage::bucket_item(fluid)
                    .as_deref()
                    .unwrap_or("minecraft:bucket"),
            )
            .and_then(|item| decorated(&item, Some(&label), &[], false))
        } else {
            filter.as_ref().and_then(|item| item.with_count(1))
        };
        controls.push(Control {
            slot: (9 + index) as u8,
            tag: crate::REMOVE_FILTER + index as u64,
        });
    }
    for (index, upgrade) in state.policy.upgrades.iter().enumerate() {
        slots[18 + index] = Some(upgrade.raw.clone());
        controls.push(Control {
            slot: (18 + index) as u8,
            tag: crate::REMOVE_UPGRADE + index as u64,
        });
    }
    for (slot, tag, icon, label) in [
        (
            45,
            crate::PORT_TOGGLE,
            if state.policy.allowlist {
                "minecraft:lime_dye"
            } else {
                "minecraft:red_dye"
            },
            if state.policy.allowlist {
                "Allowlist"
            } else {
                "Blocklist"
            },
        ),
        (
            47,
            FILTER_RESOURCE,
            "minecraft:bucket",
            if state.fluid_edit {
                "Ghost input: fluid alternative"
            } else {
                "Ghost input: item"
            },
        ),
        (
            49,
            crate::PORT_POWER,
            state.policy.redstone.icon(),
            state.policy.redstone.name(),
        ),
        (
            51,
            crate::PORT_FUZZY,
            "minecraft:gray_dye",
            if state.policy.fuzzy {
                "Fuzzy: On"
            } else {
                "Fuzzy: Off"
            },
        ),
        (
            53,
            MODE,
            "minecraft:hopper",
            if state.extract {
                "Extract from network"
            } else {
                "Insert into network"
            },
        ),
    ] {
        slots[slot] = Stack::of(icon).and_then(|item| decorated(&item, Some(label), &[], false));
        controls.push(Control {
            slot: slot as u8,
            tag,
        });
    }
    Some("Disk Interface".into())
}

pub fn menu_action(api: Runtime, ctx: &Action<'_>, site: Pos) -> bool {
    if (crate::REMOVE_FILTER..crate::REMOVE_FILTER + FILTER_SLOTS as u64).contains(&ctx.tag) {
        let Some(item) = crate::cursor_ghost(&api, ctx) else {
            return false;
        };
        return settings::update::<Interface>(ctx.world, site, |state| {
            state.set_filter((ctx.tag - crate::REMOVE_FILTER) as usize, item.as_ref())
        });
    }
    if matches!(
        ctx.tag,
        MODE | FILTER_RESOURCE | crate::PORT_TOGGLE | crate::PORT_POWER | crate::PORT_FUZZY
    ) {
        return settings::update::<Interface>(ctx.world, site, |state| {
            match ctx.tag {
                MODE => state.extract = !state.extract,
                FILTER_RESOURCE => state.fluid_edit = !state.fluid_edit,
                crate::PORT_TOGGLE => state.policy.allowlist = !state.policy.allowlist,
                crate::PORT_POWER => state.policy.redstone = state.policy.redstone.next(),
                _ => state.policy.fuzzy = !state.policy.fuzzy,
            }
            true
        });
    }
    let removed = settings::prepare::<Interface, _>(ctx.world, site, |state| {
        if (crate::EJECT_DISK..crate::EJECT_DISK + SLOTS as u64).contains(&ctx.tag) {
            state.disks[(ctx.tag - crate::EJECT_DISK) as usize].take()
        } else if (crate::REMOVE_UPGRADE..crate::REMOVE_UPGRADE + 4).contains(&ctx.tag) {
            let index = (ctx.tag - crate::REMOVE_UPGRADE) as usize;
            (index < state.policy.upgrades.len()).then(|| state.policy.upgrades.remove(index))
        } else {
            None
        }
    });
    let Some((before, bytes, item)) = removed else {
        return false;
    };
    if player_storage::receive(
        api,
        &ctx.player,
        ctx.world,
        site,
        &before,
        &bytes,
        &item.raw,
    ) {
        true
    } else {
        ctx.player
            .action_bar("Inventory full or Disk Interface changed");
        false
    }
}

/// The block's normal loot drops the block item. Return installed items separately.
pub fn drop_contents(api: Runtime, ctx: &PlayerWillDestroy<'_>) {
    let Some((before, bytes, items)) =
        settings::prepare::<Interface, _>(ctx.world, ctx.position, |state| {
            let mut items: Vec<_> = std::mem::take(&mut state.policy.upgrades)
                .into_iter()
                .map(|item| (None, item))
                .collect();
            items.extend(
                state
                    .disks
                    .iter_mut()
                    .enumerate()
                    .filter_map(|(slot, item)| item.take().map(|item| (Some(slot), item))),
            );
            (!items.is_empty()).then_some(items)
        })
    else {
        return;
    };
    if !ctx.world.compare_entity(ctx.position, &before, &bytes) {
        return;
    }
    for (slot, item) in items {
        if api
            .stacks
            .spawn(
                ctx.world,
                [
                    f64::from(ctx.position.x) + 0.5,
                    f64::from(ctx.position.y) + 0.5,
                    f64::from(ctx.position.z) + 0.5,
                ],
                [0.0, 0.05, 0.0],
                &item.raw,
            )
            .is_none()
        {
            let restored = settings::update::<Interface>(ctx.world, ctx.position, |state| {
                if let Some(slot) = slot {
                    if state.disks[slot].is_some() {
                        return false;
                    }
                    state.disks[slot] = Some(item.clone());
                    true
                } else {
                    state.policy.install_item(&item)
                }
            });
            if !restored {
                moddedmc_api::error("refinedstorage: Disk Interface item drop failed");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn readiness(_: &Stack, disk: &disk::Disk, state: &Interface) -> InputResult {
        if cartridge_ready(disk, state) {
            InputResult::Ready
        } else {
            InputResult::Pending
        }
    }

    #[test]
    fn ready_inputs_move_once_to_first_available_output_without_rewriting_stack() {
        let mut state = Interface::default();
        let mut cell = disk::Disk::empty(disk::Tier::OneK);
        let diamond = Stack::of("minecraft:diamond").unwrap();
        cell.insert(&diamond, 7);
        let filled = Stack::parse(&disk::cartridge_item(&cell).unwrap()).unwrap();
        let blank = Stack::of(disk::Tier::OneK.item()).unwrap();
        state.disks[0] = Some(filled.clone());
        state.disks[1] = Some(blank.clone());
        assert!(!state.complete_ready(readiness));
        assert!(state.policy.filters.set(0, Some(&diamond)));
        state.disks[3] = Some(blank.clone());
        assert!(state.complete_ready(readiness));
        assert!(state.disks[0].is_none());
        assert_eq!(state.disks[4].as_ref().unwrap().raw, filled.raw);
        assert!(state.complete_ready(readiness));
        assert!(state.disks[1].is_none());
        assert_eq!(state.disks[5].as_ref().unwrap().raw, blank.raw);
        state.disks[2] = Some(blank.clone());
        assert!(!state.complete_ready(readiness));
        assert_eq!(state.disks[2].as_ref().unwrap().raw, blank.raw);
        state.disks[4] = None;
        assert!(state.complete_ready(readiness));
        assert!(!state.complete_ready(readiness));
    }

    #[test]
    fn full_finite_extraction_target_is_ready_but_unlimited_is_not() {
        let mut state = Interface {
            extract: true,
            ..Default::default()
        };
        let mut full = disk::Disk::empty(disk::Tier::OneK);
        full.insert(&Stack::of("minecraft:diamond").unwrap(), 1000);
        // Use the actual release tier capacity rather than a nominal label.
        let remainder = full.remaining() as u32;
        full.insert(&Stack::of("minecraft:diamond").unwrap(), remainder);
        state.disks[0] = Some(Stack::parse(&disk::cartridge_item(&full).unwrap()).unwrap());
        assert!(state.complete_ready(readiness));
        state.disks[0] = Stack::of(disk::Tier::Creative.item());
        assert!(!state.complete_ready(readiness));
    }

    #[test]
    fn blocked_input_does_not_starve_ready_later_input() {
        let mut state = Interface::default();
        let mut cell = disk::Disk::empty(disk::Tier::OneK);
        cell.insert(&Stack::of("minecraft:diamond").unwrap(), 7);
        let filled = Stack::parse(&disk::cartridge_item(&cell).unwrap()).unwrap();
        let blank = Stack::of(disk::Tier::OneK.item()).unwrap();
        state.disks[0] = Some(filled.clone());
        state.disks[1] = Some(blank.clone());
        assert!(state.complete_ready(|_, disk, state| {
            if cartridge_ready(disk, state) {
                InputResult::Ready
            } else {
                InputResult::Blocked
            }
        }));
        assert_eq!(state.disks[0].as_ref().unwrap().raw, filled.raw);
        assert!(state.disks[1].is_none());
        assert_eq!(state.disks[3].as_ref().unwrap().raw, blank.raw);
    }

    #[test]
    fn transfer_stages_only_one_input_and_leaves_output_for_completion() {
        let mut state = Interface::default();
        let item = Stack::of("minecraft:diamond").unwrap();
        let mut disk = disk::Disk::empty(disk::Tier::OneK);
        disk.insert(&item, 7);
        let original = Stack::parse(&disk::cartridge_item(&disk).unwrap()).unwrap();
        state.disks[0] = Some(original.clone());
        state.disks[1] = Stack::of(disk::Tier::OneK.item());
        disk.withdraw(&item, 1);
        let replacement = disk::replace_cartridge_contents(&original, &disk).unwrap();
        let mut calls = 0;
        let result = state.prepare_work(|_, _, _| {
            calls += 1;
            InputResult::Transfer(replacement.clone(), 42)
        });
        assert_eq!(result, Some(Some(42)));
        assert_eq!(calls, 1);
        assert_eq!(
            disk::load_cartridge(state.disks[0].as_ref().unwrap())
                .unwrap()
                .used(),
            6
        );
        assert!(state.disks[1].is_some());
        assert!(state.disks[3].is_none());
        assert_eq!(disk::load_cartridge(&original).unwrap().used(), 7);
    }

    #[test]
    fn released_item_and_fluid_quotas_are_independent() {
        let item = disk::Disk::empty(disk::Tier::OneK);
        let fluid = disk::Disk::empty(disk::Tier::Fluid64);
        let mut policy = Port::defaults(false);
        assert_eq!(transfer_quota(&item, &policy), 1);
        assert_eq!(transfer_quota(&fluid, &policy), 1000);
        assert!(policy.install_item(&Stack::of(Upgrade::Stack.id()).unwrap()));
        assert_eq!(transfer_quota(&item, &policy), 64);
        assert_eq!(transfer_quota(&fluid, &policy), 16000);
    }

    #[test]
    fn staged_pair_uses_exact_accepted_quantity_and_preserves_cartridge_metadata() {
        let item = Stack::of("minecraft:diamond").unwrap();
        let mut cell = disk::Disk::empty(disk::Tier::OneK);
        cell.insert(&item, 80);
        let mut raw =
            fastnbt::from_bytes::<Compound>(&disk::cartridge_item(&cell).unwrap()).unwrap();
        let Value::Compound(components) = raw.get_mut("components").unwrap() else {
            panic!()
        };
        components.insert(
            "minecraft:custom_name".into(),
            Value::String("Named disk".into()),
        );
        let Value::Compound(custom) = components.get_mut("minecraft:custom_data").unwrap() else {
            panic!()
        };
        custom.insert("marker".into(), Value::Int(42));
        let original = Stack::parse(&fastnbt::to_bytes(&raw).unwrap()).unwrap();
        let (replacement, edit, accepted) = prepare_pair(
            &original,
            &cell,
            false,
            64,
            |disk, amount, insert| {
                assert!(!insert);
                u64::from(disk.withdraw(&item, amount as u32))
            },
            |amount| {
                assert_eq!(amount, 64);
                Some(("target preimage", 9))
            },
        )
        .unwrap();
        assert_eq!(edit, "target preimage");
        assert_eq!(accepted, 9);
        assert_eq!(disk::load_cartridge(&original).unwrap().used(), 80);
        assert_eq!(disk::load_cartridge(&replacement).unwrap().used(), 71);
        let Value::Compound(components) = replacement.key.get("components").unwrap() else {
            panic!()
        };
        assert_eq!(
            components.get("minecraft:custom_name"),
            Some(&Value::String("Named disk".into()))
        );
        let Value::Compound(custom) = components.get("minecraft:custom_data").unwrap() else {
            panic!()
        };
        assert_eq!(custom.get("marker"), Some(&Value::Int(42)));
        assert!(
            prepare_pair(
                &original,
                &cell,
                false,
                1,
                |disk, amount, _| u64::from(disk.withdraw(&item, amount as u32)),
                |_| Some(((), 2)),
            )
            .is_none()
        );
    }

    #[test]
    fn staged_fluid_pair_limits_extraction_to_capacity_and_actual_source_quantity() {
        let resource = Resource::vanilla("minecraft:water");
        let mut cell = disk::Disk::empty(disk::Tier::Fluid64);
        fluid_storage::change_disk(&mut cell, &resource, 63_500, true);
        let original = Stack::parse(&disk::cartridge_item(&cell).unwrap()).unwrap();
        let (replacement, (), accepted) = prepare_pair(
            &original,
            &cell,
            true,
            1000,
            |disk, amount, insert| fluid_storage::change_disk(disk, &resource, amount, insert),
            |amount| {
                assert_eq!(amount, 500);
                Some(((), 200))
            },
        )
        .unwrap();
        assert_eq!(accepted, 200);
        assert_eq!(disk::load_cartridge(&replacement).unwrap().used(), 63_700);
        assert_eq!(disk::load_cartridge(&original).unwrap().used(), 63_500);
    }

    #[test]
    fn fluid_and_item_ghosts_are_distinct_and_round_trip() {
        let mut state = Interface::default();
        let bucket = Stack::of("minecraft:water_bucket").unwrap();
        let water = Resource::vanilla("minecraft:water");
        let lava = Resource::vanilla("minecraft:lava");
        state.policy.allowlist = true;
        assert!(state.set_filter(2, Some(&bucket)));
        assert!(state.policy.allows(&bucket));
        assert!(!state.allows_fluid(&water));
        state.fluid_edit = true;
        assert!(state.set_filter(7, Some(&bucket)));
        assert!(state.allows_fluid(&water));
        assert!(!state.allows_fluid(&lava));
        let mut tagged = water.clone();
        tagged
            .components
            .insert("example:marker".into(), Value::Int(7));
        assert!(!state.allows_fluid(&tagged));
        state.policy.fuzzy = true;
        assert!(state.allows_fluid(&tagged));
        let mut root = Compound::new();
        state.encode(&mut root).unwrap();
        let mut copy = Interface::decode(&root).unwrap();
        assert!(copy.fluid_edit);
        assert_eq!(copy.fluid_filters[7], Some(water.clone()));
        assert!(copy.policy.allows(&bucket));
        assert!(copy.allows_fluid(&tagged));
        assert!(copy.set_filter(2, None));
        assert!(!copy.policy.allows(&bucket));
        assert!(copy.allows_fluid(&water));
        assert!(copy.set_filter(7, None));
        assert!(!copy.allows_fluid(&water));
    }

    #[test]
    fn exact_cartridges_and_settings_survive_save() {
        let mut state = Interface::default();
        let mut root = Stack::of(disk::Tier::OneK.item()).unwrap().key;
        root.insert("count".into(), Value::Int(1));
        root.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:custom_name".into(),
                Value::String("Keep me".into()),
            )])),
        );
        let named = Stack::parse(&fastnbt::to_bytes(&root).unwrap()).unwrap();
        for _ in 0..3 {
            assert!(state.install(&named));
        }
        assert!(!state.install(&named));
        assert!(state.disks[3..].iter().all(Option::is_none));
        assert!(
            state
                .policy
                .install_item(&Stack::of(Upgrade::Stack.id()).unwrap())
        );
        state.extract = true;
        state.policy.fuzzy = true;
        let mut nbt = Compound::new();
        state.encode(&mut nbt).unwrap();
        let saved = Interface::decode(&nbt).unwrap();
        assert_eq!(saved.disks[2].as_ref().unwrap().key, named.key);
        assert!(saved.extract && saved.policy.fuzzy);
        assert_eq!(saved.policy.rate(), 64);
    }
}
