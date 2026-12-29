//! The request row holds samples. Only the output row and upgrade accept real stacks.
use super::{AUTOCRAFTING_UPGRADE, BUCKET, Entry, FILTER_SLOTS, FLUID_LIMIT, Interface, Record};
use crate::{
    MENU_SLOTS, OPERATIONS, PORT_CLEAR, PORT_FUZZY, PORT_POWER, PORT_RESOURCE, REMOVE_FILTER, Role,
    Runtime, SESSIONS, Session, Stack, blocks, decorated, fluid_storage, matrix_menu,
    player_storage, security_manager, settings,
};
use moddedmc_api::{
    Player, Pos,
    content::{EntitySnapshot, World},
    interaction::{BlockUseResult, UseBlock},
    inventory_menu::{Access, Action, Control, ManagedChange},
};

const MORE: u64 = 2400;
const LESS: u64 = 2410;
const EXCHANGE: u64 = 2420;
const OUTPUT: usize = 27;
const UPGRADE: usize = OUTPUT + FILTER_SLOTS;

pub(crate) fn use_block(
    api: Runtime,
    ctx: &mut UseBlock<'_>,
    player: &Player<'_>,
    held: Option<&Stack>,
) -> BlockUseResult {
    if let Some(item) = held {
        if item.id != AUTOCRAFTING_UPGRADE {
            return BlockUseResult::TryEmptyHand;
        }
        let edit = settings::prepare::<Interface, _>(ctx.world, ctx.position, |state| {
            state.install(item).then_some(())
        });
        if edit.is_some_and(|(before, bytes, ())| {
            player_storage::debit_held(api, ctx, item, 1, ctx.position, &before, &bytes)
        }) {
            queue(ctx.world, ctx.position);
            ctx.action_bar("Autocrafting Upgrade installed");
        } else {
            ctx.action_bar("Upgrade slot full or inventory changed");
        }
    } else {
        let _ = crate::show(player, ctx.world, ctx.position, 0, crate::Opened::AtBlock);
    }
    BlockUseResult::Success
}

pub(crate) fn accepts(slot: u8, raw: &[u8]) -> bool {
    let slot = usize::from(slot);
    Stack::parse(raw).is_some_and(|s| {
        (OUTPUT..UPGRADE).contains(&slot)
            || (slot == UPGRADE && s.id == AUTOCRAFTING_UPGRADE && s.count == 1)
    })
}

pub(crate) fn route(raw: &[u8]) -> u64 {
    if accepts(UPGRADE as u8, raw) {
        1 << UPGRADE
    } else if accepts(OUTPUT as u8, raw) {
        ((1 << FILTER_SLOTS) - 1) << OUTPUT
    } else {
        0
    }
}

impl Interface {
    fn access(&self) -> Vec<Access> {
        let mut slots = vec![
            Access {
                take: false,
                insert: false
            };
            MENU_SLOTS
        ];
        for (i, entry) in self.stock.iter().enumerate() {
            if !matches!(entry, Some(Entry::Fluid(_))) {
                slots[OUTPUT + i] = Access {
                    take: true,
                    insert: true,
                };
            }
        }
        slots[UPGRADE] = Access {
            take: true,
            insert: self.upgrade.is_none(),
        };
        slots
    }

    fn render(&self, slots: &mut [Option<Vec<u8>>], controls: &mut Vec<Control>) -> Option<()> {
        for (i, request) in self.requested.iter().enumerate() {
            let hint = if self.fluid_edit {
                "Set fluid request with a filled bucket"
            } else {
                "Set request with a cursor stack"
            };
            slots[i] = Some(match request {
                None => icon("minecraft:light_gray_stained_glass_pane", hint, false)?,
                Some(Entry::Item(item)) => decorated(
                    item,
                    None,
                    &["Requested amount. Click empty-handed to clear.".into()],
                    true,
                )?,
                Some(Entry::Fluid(r)) => fluid_icon(r, "Request")?,
            });
            controls.push(Control {
                slot: i as u8,
                tag: REMOVE_FILTER + i as u64,
            });
            let fluid = matches!(request, Some(Entry::Fluid(_)));
            for (row, tag, id, name) in [
                (
                    9,
                    MORE,
                    "minecraft:lime_stained_glass_pane",
                    if fluid {
                        "+1 mB (shift +1 bucket)"
                    } else {
                        "+1 (shift +10)"
                    },
                ),
                (
                    18,
                    LESS,
                    "minecraft:red_stained_glass_pane",
                    if fluid {
                        "-1 mB (shift -1 bucket)"
                    } else {
                        "-1 (shift -10)"
                    },
                ),
                (
                    45,
                    EXCHANGE,
                    "minecraft:bucket",
                    "Exchange a bucket from your selected hotbar slot",
                ),
            ] {
                controls.push(Control {
                    slot: (row + i) as u8,
                    tag: tag + i as u64,
                });
                if (row == 45
                    && (self.fluid_edit || fluid || matches!(self.stock[i], Some(Entry::Fluid(_)))))
                    || (row != 45 && request.is_some())
                {
                    slots[row + i] = Some(icon(id, name, false)?);
                }
            }
            slots[OUTPUT + i] = match &self.stock[i] {
                None => None,
                Some(Entry::Item(item)) => Some(item.raw.clone()),
                Some(Entry::Fluid(r)) => Some(fluid_icon(r, "Available")?),
            };
        }
        slots[UPGRADE] = self.upgrade.as_ref().map(|s| s.raw.clone());
        slots[37] = Some(icon(
            "minecraft:arrow",
            "Autocrafting Upgrade goes on the left",
            false,
        )?);
        for (slot, tag, id, name, on) in [
            (
                39,
                PORT_POWER,
                self.redstone.icon(),
                self.redstone.name(),
                false,
            ),
            (
                40,
                PORT_FUZZY,
                "minecraft:comparator",
                if self.fuzzy {
                    "Fuzzy matching"
                } else {
                    "Exact matching"
                },
                self.fuzzy,
            ),
            (
                41,
                PORT_RESOURCE,
                if self.fluid_edit {
                    "minecraft:water_bucket"
                } else {
                    "minecraft:chest"
                },
                if self.fluid_edit {
                    "Request fluids"
                } else {
                    "Request items"
                },
                false,
            ),
            (
                44,
                PORT_CLEAR,
                "minecraft:barrier",
                "Clear all requests",
                false,
            ),
        ] {
            slots[slot] = Some(icon(id, name, on)?);
            controls.push(Control {
                slot: slot as u8,
                tag,
            });
        }
        Some(())
    }
}

fn icon(id: &str, label: &str, glint: bool) -> Option<Vec<u8>> {
    decorated(&Stack::of(id)?, Some(label), &[], glint)
}

fn fluid_icon(r: &Record, label: &str) -> Option<Vec<u8>> {
    icon(
        fluid_storage::bucket_item(&r.resource)
            .as_deref()
            .unwrap_or("minecraft:bucket"),
        &format!("{label} {} mB {}", r.amount, r.resource.id),
        false,
    )
}

pub(crate) fn render(
    nbt: &[u8],
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) -> Option<Vec<Access>> {
    let state = Interface::from_nbt(nbt)?;
    state.render(slots, controls)?;
    Some(state.access())
}

fn live(api: Runtime, world: World<'_>, session: &Session) -> Option<EntitySnapshot> {
    let before = world.entity_snapshot(session.site)?;
    (before.incarnation == session.incarnation
        && before.nbt == session.snapshot
        && blocks::same_view_state(api.content, session.state, before.state))
    .then_some(before)
}

/// A successful managed edit may have been serialized in a different compound
/// key order than the Host's next canonical snapshot. Keep the exact observed
/// bytes only when they still describe the complete committed image.
fn committed_snapshot(
    before: &EntitySnapshot,
    proposed: &[u8],
    observed: EntitySnapshot,
) -> Option<Vec<u8>> {
    if observed.state != before.state || observed.incarnation != before.incarnation {
        return None;
    }
    let proposed = fastnbt::from_bytes::<settings::Compound>(proposed).ok()?;
    let actual = fastnbt::from_bytes::<settings::Compound>(&observed.nbt).ok()?;
    (actual == proposed).then_some(observed.nbt)
}

pub(crate) fn changed(mut event: ManagedChange<'_>, api: Runtime, session: &Session) -> Option<()> {
    let world = event.change.world;
    let _guard = OPERATIONS.try_lock().ok()?;
    let uuid = format!("{:032x}", u128::from_be_bytes(event.change.player_uuid));
    if !security_manager::allowed_uuid(
        api,
        world,
        session.site,
        Some(&uuid),
        security_manager::Permission::Open,
    ) {
        return None;
    }
    queue(world, session.site);
    let before = live(api, world, session)?;
    let mut state = Interface::from_nbt(&before.nbt)?;
    state.apply_slots(event.change.slots().skip(OUTPUT))?;
    let bytes = state.replacement(&before.nbt)?;
    if event.commit_block_entity(session.site, &before, &bytes)
        && let Some(snapshot) = world
            .entity_snapshot(session.site)
            .and_then(|observed| committed_snapshot(&before, &bytes, observed))
        && let Ok(mut sessions) = SESSIONS.lock()
        && let Some(saved) = sessions.get_mut(&event.change.inventory)
        && saved.role == Role::Interface
        && saved.site == session.site
        && saved.dimension == session.dimension
        && saved.incarnation == session.incarnation
        && saved.state == session.state
        && saved.created == session.created
        && saved.owner_uuid == session.owner_uuid
        && saved.snapshot == before.nbt
    {
        saved.snapshot = snapshot;
    }
    Some(())
}

impl Interface {
    fn apply_slots<'a>(&mut self, mut slots: impl Iterator<Item = Option<&'a [u8]>>) -> Option<()> {
        for item in &mut self.stock {
            let proposed = slots.next()?;
            // A fluid's display bucket is never part of the player's inventory.
            if !matches!(item, Some(Entry::Fluid(_))) {
                *item = match proposed {
                    Some(bytes) => Some(Entry::Item(Stack::parse(bytes)?)),
                    None => None,
                };
            }
        }
        self.upgrade = match slots.next()? {
            Some(raw) if accepts(UPGRADE as u8, raw) => Some(Stack::parse(raw)?),
            Some(_) => return None,
            None => None,
        };
        Some(())
    }
}

/// A pure transfer plan (pipe, cart or portable inventory) cannot notify views.
pub(super) fn observe(world: World<'_>, site: Pos, before: &EntitySnapshot) {
    let Some(dim) = world.dimension_id() else {
        return;
    };
    if SESSIONS.lock().is_ok_and(|sessions| {
        sessions.values().any(|s| {
            s.role == Role::Interface
                && s.site == site
                && s.dimension == dim
                && s.incarnation == before.incarnation
                && s.snapshot != before.nbt
                && moddedmc_api::tick_count().saturating_sub(s.created) <= crate::SESSION_TTL
        })
    }) {
        matrix_menu::queue(dim, site);
    }
}

pub(crate) fn queue(world: World<'_>, site: Pos) {
    if let Some(dim) = world.dimension_id() {
        matrix_menu::queue(dim, site);
    }
}

pub(crate) fn refresh(api: Runtime, world: World<'_>, dimension: &str, site: Pos) {
    let Some(before) = world.entity_snapshot(site) else {
        return;
    };
    let ids: Vec<_> = {
        let Ok(sessions) = SESSIONS.lock() else {
            return;
        };
        sessions
            .iter()
            .filter(|(_, s)| {
                s.role == Role::Interface
                    && s.site == site
                    && s.dimension == dimension
                    && s.incarnation == before.incarnation
            })
            .map(|(id, _)| *id)
            .collect()
    };
    if ids.is_empty() {
        return;
    }
    let mut slots = vec![None; MENU_SLOTS];
    let Some(access) = render(&before.nbt, &mut slots, &mut Vec::new()) else {
        return;
    };
    for id in ids {
        if api
            .managed
            .mutate(world, api.matrix_kind, id, &access, &slots, || {
                world.entity_snapshot(site).is_some_and(|current| {
                    current.incarnation == before.incarnation && current.nbt == before.nbt
                })
            })
            && let Ok(mut sessions) = SESSIONS.lock()
            && let Some(session) = sessions.get_mut(&id)
        {
            session.snapshot.clone_from(&before.nbt);
        }
    }
}

fn request(api: Runtime, ctx: &Action<'_>, fluid: bool) -> Option<Option<Entry>> {
    let raw = api
        .cursor
        .get(&ctx.player, api.matrix_kind, ctx.inventory)?;
    if raw.is_empty() {
        return Some(None);
    }
    let item = Stack::parse(&raw)?;
    if fluid {
        Some(Some(Entry::Fluid(Record {
            resource: fluid_storage::from_bucket(&item)?,
            amount: BUCKET,
        })))
    } else {
        let amount = item.count.min(api.stacks.info(&raw)?.max_count);
        Some(Some(Entry::Item(Stack::parse(&item.with_count(amount)?)?)))
    }
}

fn exchange(
    api: Runtime,
    ctx: &Action<'_>,
    site: Pos,
    before: EntitySnapshot,
    mut state: Interface,
    index: usize,
) -> Option<bool> {
    ctx.player.with_entity_context(|_, player| {
        let slot = player.player_selected_slot().filter(|slot| *slot < 9)?;
        let held = Stack::parse(&player.player_inventory_stack(slot)?)?;
        let empty = Stack::of("minecraft:bucket")?;
        let cell = state.stock.get_mut(index)?;
        let result = if held.same_item(&empty) {
            let Entry::Fluid(fluid) = cell.as_mut()? else {
                return None;
            };
            let filled = Stack::of(&fluid_storage::bucket_item(&fluid.resource)?)?;
            fluid.amount = fluid.amount.checked_sub(BUCKET)?;
            if fluid.amount == 0 {
                *cell = None;
            }
            filled
        } else {
            let resource = fluid_storage::from_bucket(&held)?;
            match cell {
                None => {
                    *cell = Some(Entry::Fluid(Record {
                        resource,
                        amount: BUCKET,
                    }))
                }
                Some(Entry::Fluid(r))
                    if r.resource == resource && r.amount <= FLUID_LIMIT - BUCKET =>
                {
                    r.amount += BUCKET
                }
                _ => return None,
            }
            empty
        };
        let replacement = state.replacement(&before.nbt)?;
        let edit = fluid_storage::BucketCell {
            site,
            before,
            replacement,
        };
        Some(fluid_storage::swap_bucket(
            api,
            ctx.world,
            player,
            slot,
            &held,
            &result,
            &[edit],
            None,
        ))
    })?
}

pub(crate) fn action(api: Runtime, ctx: &Action<'_>, session: &Session) -> Option<()> {
    let before = live(api, ctx.world, session)?;
    let mut state = Interface::from_nbt(&before.nbt)?;
    let index = |base: u64| {
        usize::try_from(ctx.tag.checked_sub(base)?)
            .ok()
            .filter(|i| *i < FILTER_SLOTS)
    };
    match ctx.tag {
        PORT_POWER => state.redstone = state.redstone.next(),
        PORT_FUZZY => state.fuzzy = !state.fuzzy,
        PORT_RESOURCE => state.fluid_edit = !state.fluid_edit,
        PORT_CLEAR => state.requested = Default::default(),
        _ if let Some(i) = index(REMOVE_FILTER) => {
            state.requested[i] = request(api, ctx, state.fluid_edit)?
        }
        _ if let Some(i) = index(EXCHANGE) => {
            if exchange(api, ctx, session.site, before, state, i)? {
                queue(ctx.world, session.site);
            }
            return Some(());
        }
        _ => {
            let i = index(MORE).or_else(|| index(LESS))?;
            let entry = state.requested[i].as_ref()?;
            let (limit, step) = match entry {
                Entry::Item(s) => (u64::from(api.stacks.info(&s.raw)?.max_count), 10),
                Entry::Fluid(_) => (FLUID_LIMIT, BUCKET),
            };
            let step = if ctx.quick_move { step } else { 1 };
            let amount = if index(MORE).is_some() {
                (entry.amount() + step).min(limit)
            } else {
                entry.amount().saturating_sub(step)
            };
            state.requested[i] = if amount == 0 {
                None
            } else {
                Some(entry.with_amount(amount)?)
            };
        }
    }
    if ctx
        .world
        .compare_entity(session.site, &before, &state.replacement(&before.nbt)?)
    {
        queue(ctx.world, session.site);
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn committed_interface_view_keeps_only_exact_current_canonical_image() {
        // Two complete named-root NBT images with nested and outer keys in
        // different order. The unknown outer integer is still part of ownership.
        let root = |first: &[u8], second: &[u8]| {
            [b"\x0a\x00\x00".as_slice(), first, second, b"\x00"].concat()
        };
        let opaque = b"\x03\x00\x01z\x00\x00\x00\x09";
        let proposed_device =
            b"\x0a\x00\x01a\x03\x00\x01y\x00\x00\x00\x07\x03\x00\x01x\x00\x00\x00\x03\x00";
        let observed_device =
            b"\x0a\x00\x01a\x03\x00\x01x\x00\x00\x00\x03\x03\x00\x01y\x00\x00\x00\x07\x00";
        let proposed = root(opaque, proposed_device);
        let canonical = root(observed_device, opaque);
        let snapshot = |state, incarnation, nbt| EntitySnapshot {
            state,
            incarnation,
            nbt,
        };
        let prior_device =
            b"\x0a\x00\x01a\x03\x00\x01x\x00\x00\x00\x02\x03\x00\x01y\x00\x00\x00\x07\x00";
        let before = snapshot(42, 9, root(prior_device, opaque));
        assert_ne!(proposed, canonical);
        assert!(committed_snapshot(&before, &proposed, before.clone()).is_none());
        assert_eq!(
            committed_snapshot(&before, &proposed, snapshot(42, 9, canonical.clone())),
            Some(canonical.clone())
        );
        assert!(
            committed_snapshot(&before, &proposed, snapshot(43, 9, canonical.clone())).is_none()
        );
        assert!(
            committed_snapshot(&before, &proposed, snapshot(42, 10, canonical.clone())).is_none()
        );
        let changed_opaque = b"\x03\x00\x01z\x00\x00\x00\x08";
        assert!(
            committed_snapshot(
                &before,
                &proposed,
                snapshot(42, 9, root(observed_device, changed_opaque))
            )
            .is_none()
        );
        let changed_device =
            b"\x0a\x00\x01a\x03\x00\x01x\x00\x00\x00\x04\x03\x00\x01y\x00\x00\x00\x07\x00";
        assert!(
            committed_snapshot(
                &before,
                &proposed,
                snapshot(42, 9, root(changed_device, opaque))
            )
            .is_none()
        );
        assert!(committed_snapshot(&before, &proposed, snapshot(42, 9, vec![0])).is_none());
    }
}
