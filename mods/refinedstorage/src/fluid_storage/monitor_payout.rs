use super::{
    BUCKET, BucketCell, BucketQuote, BucketTargets, Endpoint, Entity, External, ItemSnapshotCell,
    LinkedFluidProvider, NetworkBucketPayment, Participant, PhysicalBucketProvider,
    PhysicalMeasure, Player, Pos, RegisteredBucketPayer, Resource, Role, Runtime, SlotEdit, Stack,
    World, as_provider_fluid, blocks, bucket_item, containers, player_transactions, storage_policy,
};

/// A front strike has no inventory menu. Never replay a refused payment as
/// a second withdrawal or disguise a known, unsupported native payer as a recipe.
pub(crate) enum MonitorPayout {
    Paid,
    Unavailable,
    Refused,
}

pub(crate) fn monitor_withdraw(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    player: &Player<'_>,
    resource: &Resource,
) -> MonitorPayout {
    let Some(filled) = bucket_item(resource).as_deref().and_then(Stack::of) else {
        return MonitorPayout::Unavailable;
    };
    let Ok(net) = crate::graph(api, world, site) else {
        return MonitorPayout::Refused;
    };
    let Some(targets) = BucketTargets::network(api, world, &net, false) else {
        return MonitorPayout::Refused;
    };
    let actor = player.name();
    let Some(BucketQuote {
        mut cells,
        physical,
        ..
    }) = targets
        .prepare_amount(world, resource, BUCKET as u32, false, Some(actor))
        .filter(|quote| u64::from(quote.accepted) == BUCKET)
    else {
        return MonitorPayout::Unavailable;
    };
    player
        .with_entity_context(|_, entity| {
            let snap = player_transactions::require_archive_transfers()
                .ok()?
                .snapshot(entity)?;
            // Source 3.2.1 matches any carried BUCKET item, in inventory order (including offhand);
            // the fallback stored item is specifically the plain bucket resource.
            let carried = snap.slots.iter().enumerate().find_map(|(i, raw)| {
                let s = Stack::parse(raw)?;
                (s.id == "minecraft:bucket").then_some((i, s))
            });
            let paid_from_inventory = carried.is_some();
            let mut native_payment = None;
            let mut after = snap.slots.clone();
            if let Some((i, s)) = carried {
                after[i] = if s.count == 1 {
                    Vec::new()
                } else {
                    s.with_count(s.count - 1)?
                };
            } else {
                let plain = Stack::of("minecraft:bucket")?;
                // The same owner-planned payment admits an inventory destination
                // or a drop. Only the live Host player image chooses which.
                let mixed_network = matches!(physical, PhysicalMeasure::One(_, amount) if (1..BUCKET as u32).contains(&amount))
                    && (2..=3).contains(&cells.len())
                    && resource.components.is_empty()
                    && matches!(resource.id.as_str(), "minecraft:water" | "minecraft:lava")
                    && containers::require_player_registered_bucket_provider().is_ok();
                // The full-inventory case needs a physical overflow settlement
                // when the entire water measure is foreign. Keep the existing
                // free-destination, owned and mixed paths unchanged.
                let whole_registered_network = matches!(physical, PhysicalMeasure::One(_, amount) if amount == BUCKET as u32)
                    && cells.len() == 1
                    && cells
                        .first()
                        .is_some_and(|cell| blocks::kind(api.content, cell.before.state).is_none())
                    && after[..36].iter().all(|slot| !slot.is_empty())
                    && resource.components.is_empty()
                    && resource.id == "minecraft:water"
                    && containers::require_player_registered_bucket_provider().is_ok();
                let registered_network = mixed_network || whole_registered_network;
                let payment = if registered_network {
                    PhysicalBucketProvider::MonitorRegistered
                } else {
                    PhysicalBucketProvider::Monitor
                };
                match targets.pay_empty_bucket(api, world, &plain, actor, &mut cells, payment) {
                    Some(NetworkBucketPayment::Cells) => {}
                    Some(NetworkBucketPayment::Native {
                        endpoint,
                        state,
                        slot,
                        expected,
                    }) => {
                        native_payment = Some((endpoint, state, slot, expected));
                    }
                    Some(NetworkBucketPayment::Registered(payer)) if registered_network => {
                        let PhysicalMeasure::One(endpoint, amount) = physical else {
                            return Some(MonitorPayout::Refused);
                        };
                        return Some(if settle_monitor_provider(
                            api,
                            world,
                            (site, net.controller),
                            entity,
                            MonitorProviderQuote {
                                endpoint,
                                amount,
                                resource,
                                cells: &cells,
                                payer: MonitorProviderPayer::Registered(payer),
                            },
                        )
                        .unwrap_or(false) {
                            MonitorPayout::Paid
                        } else {
                            MonitorPayout::Refused
                        });
                    }
                    Some(NetworkBucketPayment::Registered(_)) => {
                        return Some(MonitorPayout::Refused);
                    }
                    None => {
                        return Some(if mixed_network {
                            MonitorPayout::Refused
                        } else {
                            MonitorPayout::Unavailable
                        });
                    }
                }
                // Existing V21 still owns the registered payer path above.
                // The selected native or owned blank only enters the new
                // mixed-fluid settlement when both route pieces were measured.
                if mixed_network
                    && containers::require_player_network_bucket_provider().is_ok()
                    && let PhysicalMeasure::One(endpoint, amount) = physical
                {
                    let native = native_payment.as_ref().map(
                        |(endpoint, state, slot, expected)| MonitorNativeBucket {
                            endpoint: *endpoint,
                            state: *state,
                            slot: *slot,
                            expected,
                        },
                    );
                    let paid = settle_monitor_provider(
                        api,
                        world,
                        (site, net.controller),
                        entity,
                        MonitorProviderQuote {
                            endpoint,
                            amount,
                            resource,
                            cells: &cells,
                            payer: MonitorProviderPayer::Network(native),
                        },
                    )
                    .unwrap_or(false);
                    return Some(if paid {
                        MonitorPayout::Paid
                    } else {
                        MonitorPayout::Refused
                    });
                }
            }
            let dest = after[..36].iter().position(Vec::is_empty);
            use moddedmc_api::containers::{self, LinkedItemEnd, PlayerBucket};
            if (native_payment.is_some() || cells.len() > 1)
                && cells
                    .iter()
                    .all(|cell| crate::blocks::kind(api.content, cell.before.state).is_some())
                && let Ok(settlement) = containers::require_player_bucket()
            {
                let source = native_payment
                    .as_ref()
                    .map(|(endpoint, state, slot, expected)| LinkedItemEnd::Native {
                        position: endpoint.pos,
                        state: *state,
                        slot: *slot,
                        face: endpoint.face,
                        expected,
                    });
                let participants = cells
                    .iter()
                    .map(|cell| Participant {
                        position: cell.site,
                        expected: &cell.before,
                        replacement: &cell.replacement,
                    })
                    .collect::<Vec<_>>();
                let paid = settlement.fill(
                    world,
                    entity,
                    PlayerBucket {
                        source,
                        cells: &participants,
                        fluid: &resource.id,
                        carried: paid_from_inventory,
                    },
                );
                return Some(if paid {
                    MonitorPayout::Paid
                } else {
                    MonitorPayout::Refused
                });
            }
            if native_payment.is_none()
                && paid_from_inventory
                && dest.is_none()
                && cells.len() > 1
                && let PhysicalMeasure::One(endpoint, amount) = physical
            {
                let paid = settle_monitor_provider(
                    api,
                    world,
                    (site, net.controller),
                    entity,
                    MonitorProviderQuote {
                        endpoint,
                        amount,
                        resource,
                        cells: &cells,
                        payer: MonitorProviderPayer::Carried,
                    },
                )
                .unwrap_or(false);
                return Some(if paid {
                    MonitorPayout::Paid
                } else {
                    MonitorPayout::Refused
                });
            }
            if native_payment.is_some() || (dest.is_none() && cells.len() > 1) {
                // No speculative payment when a needed settlement or physical payer is absent.
                return Some(MonitorPayout::Refused);
            }
            if let Some(i) = dest {
                after[i].clone_from(&filled.raw);
            }
            let slots = snap
                .slots
                .iter()
                .zip(&after)
                .enumerate()
                .filter(|(_, (a, b))| a != b)
                .map(|(i, (expected, replacement))| SlotEdit {
                    slot: i as u32,
                    expected,
                    replacement,
                })
                .collect::<Vec<_>>();
            let ok = if dest.is_some() {
                let participants = cells
                    .iter()
                    .map(|c| Participant {
                        position: c.site,
                        expected: &c.before,
                        replacement: &c.replacement,
                    })
                    .collect::<Vec<_>>();
                api.multi_entity_player
                    .compare_player(world, entity, &slots, &participants, None)
            } else if let [cell] = cells.as_slice() {
                // No block placement/removal occurs: use the existing paid content
                // exchange, not a player block-replacement permission on the bank.
                let source = player_transactions::BlockEntityEdit {
                    position: cell.site,
                    expected: &cell.before,
                    replacement: &cell.replacement,
                };
                if let [slot] = slots.as_slice() {
                    api.player_transactions.compare_block_drop(
                        world,
                        entity,
                        SlotEdit {
                            slot: slot.slot,
                            expected: slot.expected,
                            replacement: slot.replacement,
                        },
                        source,
                        &filled.raw,
                    )
                } else if slots.is_empty() {
                    api.block_overflow_give
                        .give_block(world, entity, &filled.raw, source)
                } else {
                    false
                }
            } else {
                // Multi-record output needs an atomic content-cell and player drop
                // operation. Never pay a partial source or echo the output on refusal.
                false
            };
            Some(if ok {
                MonitorPayout::Paid
            } else {
                MonitorPayout::Refused
            })
        })
        .flatten()
        .unwrap_or(MonitorPayout::Refused)
}

struct MonitorNativeBucket<'a> {
    endpoint: Endpoint,
    state: u32,
    slot: u32,
    expected: &'a [u8],
}

enum MonitorProviderPayer<'a> {
    Carried,
    Registered(RegisteredBucketPayer),
    Network(Option<MonitorNativeBucket<'a>>),
}

struct MonitorProviderQuote<'a> {
    endpoint: Endpoint,
    amount: u32,
    resource: &'a Resource,
    cells: &'a [BucketCell],
    payer: MonitorProviderPayer<'a>,
}

fn settle_monitor_provider(
    api: Runtime,
    world: World<'_>,
    (monitor, controller): (Pos, Pos),
    player: Entity<'_>,
    plan: MonitorProviderQuote<'_>,
) -> Option<bool> {
    let MonitorProviderQuote {
        endpoint,
        amount,
        resource,
        cells,
        payer,
    } = plan;
    let provider = cells.iter().find(|cell| cell.site == endpoint.pos)?;
    let station = crate::network::neighbor(endpoint.pos, endpoint.face)?;
    let external = world.entity_snapshot(station)?;
    let node = blocks::node(api.content, external.state)?;
    let policy = External::decode(&fastnbt::from_bytes(&external.nbt).ok()?)?;
    if node.role != Role::External
        || node.face != (endpoint.face ^ 1)
        || !policy.permits_fluid(resource, false)
        || policy.redstone != storage_policy::Redstone::Ignore
    {
        return None;
    }
    let guards = [
        (monitor, world.entity_snapshot(monitor)?),
        (controller, world.entity_snapshot(controller)?),
        (station, external),
    ];
    let guards = guards.each_ref().map(|(position, expected)| Participant {
        position: *position,
        expected,
        replacement: &expected.nbt,
    });
    let item_contact = match &payer {
        MonitorProviderPayer::Registered(payer) => Some(payer.endpoint),
        MonitorProviderPayer::Network(Some(payer)) => Some(payer.endpoint),
        MonitorProviderPayer::Carried | MonitorProviderPayer::Network(None) => None,
    };
    let item_guard = if let Some(contact) = item_contact {
        let attached = crate::network::neighbor(contact.pos, contact.face)?;
        let guard = cells.iter().find(|cell| cell.site == attached)?;
        let policy = External::decode(&fastnbt::from_bytes(&guard.before.nbt).ok()?)?;
        if attached == station || policy.redstone != storage_policy::Redstone::Ignore {
            return None;
        }
        Some(guard)
    } else {
        None
    };
    let mut owned = Vec::new();
    for cell in cells.iter().filter(|cell| {
        cell.site != endpoint.pos && item_guard.is_none_or(|guard| guard.site != cell.site)
    }) {
        // Every changed consumer cell is owned. The Host independently
        // re-plans each admitted foreign provider from its exact saved image.
        blocks::kind(api.content, cell.before.state)?;
        owned.push(Participant {
            position: cell.site,
            expected: &cell.before,
            replacement: &cell.replacement,
        });
    }
    let fluid = as_provider_fluid(resource)?;
    let provider = LinkedFluidProvider {
        target: (endpoint.pos, endpoint.face, &provider.before),
        fluid: &fluid,
        amount,
        insert: false,
    };
    let owned_amount = (BUCKET as u32).checked_sub(amount)?;
    let item_guard = item_guard.map(|guard| Participant {
        position: guard.site,
        expected: &guard.before,
        replacement: &guard.before.nbt,
    });
    let paid = match payer {
        MonitorProviderPayer::Carried => containers::require_player_bucket_provider().ok()?.fill(
            world,
            player,
            containers::PlayerBucketProviderPayment {
                provider,
                local_guards: &guards,
                cells: &owned,
                owned_amount,
            },
        ),
        MonitorProviderPayer::Registered(payer) => {
            let [monitor, controller, exterior] = guards;
            containers::require_player_registered_bucket_provider()
                .ok()?
                .fill(
                    world,
                    player,
                    containers::PlayerRegisteredBucketProviderPayment {
                        provider,
                        payer: ItemSnapshotCell {
                            world,
                            position: payer.endpoint.pos,
                            face: payer.endpoint.face,
                            before: &payer.before,
                        },
                        slot: payer.slot,
                        guards: &[monitor, controller, exterior, item_guard?],
                        cells: &owned,
                        owned_amount,
                    },
                )
        }
        MonitorProviderPayer::Network(native) => {
            let mut witnesses = Vec::from(guards);
            if let Some(item_guard) = item_guard {
                witnesses.push(item_guard);
            }
            containers::require_player_network_bucket_provider()
                .ok()?
                .fill(
                    world,
                    player,
                    containers::PlayerNetworkBucketProviderPayment {
                        provider,
                        native: native.map(|payer| containers::LinkedItemEnd::Native {
                            position: payer.endpoint.pos,
                            state: payer.state,
                            slot: payer.slot,
                            face: payer.endpoint.face,
                            expected: payer.expected,
                        }),
                        guards: &witnesses,
                        cells: &owned,
                        owned_amount,
                    },
                )
        }
    };
    Some(paid)
}
