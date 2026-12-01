//! Six disk slots, persistent settings and exact cartridge ownership.
//! Network transfer commits will use the atomic multi-entity host capability.
use crate::{
    Runtime, decorated, disk, indicator, player_storage,
    settings::{self, Compound, Settings},
    stack::Stack,
    transfer::{FILTER_SLOTS, Port, Upgrade},
};
use fastnbt::Value;
use moddedmc_api::{
    Player, Pos,
    content::World,
    interaction::{BlockUseResult, PlayerWillDestroy, UseBlock},
    inventory_menu::{Action, Control},
};

const KEY: &str = "refinedstorage_disk_interface";
const MODE: u64 = 1860;
const INPUTS: usize = 3;
const SLOTS: usize = 6;

pub struct Interface {
    pub disks: [Option<Stack>; SLOTS],
    pub policy: Port,
    pub extract: bool,
}

impl Default for Interface {
    fn default() -> Self {
        Self {
            disks: std::array::from_fn(|_| None),
            policy: Port::defaults(false),
            extract: false,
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
        Some(state)
    }

    fn encode(&self, root: &mut Compound) -> Option<()> {
        let mut raw = Compound::new();
        self.policy.encode(&mut raw)?;
        raw.insert("extract".into(), Value::Byte(i8::from(self.extract)));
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

    /// The released node completes already-empty/filtered inputs and full
    /// extraction targets without transferring resources. Until #541, stop
    /// at the first input that could require a cross-owner transfer.
    fn complete_ready(&mut self) -> bool {
        let Some(input) = self.disks[..INPUTS].iter().position(Option::is_some) else {
            return false;
        };
        let Some(disk) = self.disks[input].as_ref().and_then(disk::load_cartridge) else {
            return false;
        };
        let ready = if self.extract {
            !disk.tier.unlimited() && disk.remaining() == 0
        } else if disk.tier.fluid() {
            // The existing filter menu accepts item resources only.
            disk.fluids.is_empty() || self.policy.allowlist
        } else {
            !disk
                .items
                .iter()
                .any(|entry| self.policy.allows(&entry.sample))
        };
        if !ready {
            return false;
        }
        let Some(output) = (INPUTS..SLOTS).find(|&index| self.disks[index].is_none()) else {
            return false;
        };
        self.disks[output] = self.disks[input].take();
        true
    }
}

pub fn work(world: World<'_>, site: Pos) {
    settings::update::<Interface>(world, site, |state| {
        state.policy.enabled(world.has_neighbor_signal(site)) && state.complete_ready()
    });
}

pub fn use_block(
    api: Runtime,
    ctx: &mut UseBlock<'_>,
    player: &Player<'_>,
    held: Option<&Stack>,
) -> BlockUseResult {
    if let Some(item) = held {
        let is_disk = disk::Tier::from_item(&item.id).is_some();
        if !is_disk && Upgrade::from_item(&item.id).is_none() {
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
        slots[9 + index] = filter.as_ref().and_then(|item| item.with_count(1));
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
            state
                .policy
                .filters
                .set((ctx.tag - crate::REMOVE_FILTER) as usize, item.as_ref())
        });
    }
    if matches!(
        ctx.tag,
        MODE | crate::PORT_TOGGLE | crate::PORT_POWER | crate::PORT_FUZZY
    ) {
        return settings::update::<Interface>(ctx.world, site, |state| {
            match ctx.tag {
                MODE => state.extract = !state.extract,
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
        assert!(!state.complete_ready());
        assert!(state.policy.filters.set(0, Some(&diamond)));
        state.disks[3] = Some(blank.clone());
        assert!(state.complete_ready());
        assert!(state.disks[0].is_none());
        assert_eq!(state.disks[4].as_ref().unwrap().raw, filled.raw);
        assert!(state.complete_ready());
        assert!(state.disks[1].is_none());
        assert_eq!(state.disks[5].as_ref().unwrap().raw, blank.raw);
        state.disks[2] = Some(blank.clone());
        assert!(!state.complete_ready());
        assert_eq!(state.disks[2].as_ref().unwrap().raw, blank.raw);
        state.disks[4] = None;
        assert!(state.complete_ready());
        assert!(!state.complete_ready());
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
        assert!(state.complete_ready());
        state.disks[0] = Stack::of(disk::Tier::Creative.item());
        assert!(!state.complete_ready());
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
