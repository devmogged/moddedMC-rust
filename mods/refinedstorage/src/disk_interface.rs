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
                    crate::transfer::has_unplanned_external(world, net),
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
