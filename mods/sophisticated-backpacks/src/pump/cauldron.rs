//! Entity-free handlers have no provider NBT to plan against. Only accept a
//! vanilla cauldron whose exact postimage can be journaled with the archive.
use super::{Fluid, Store, fluid_trial, tank};

const EMPTY: &str = "minecraft:cauldron";
// Match the host's millibucket levels, including the 334 mB top step.
const WATER: [(&str, u32); 4] = [
    (EMPTY, 0),
    ("minecraft:water_cauldron[level=1]", 333),
    ("minecraft:water_cauldron[level=2]", 666),
    ("minecraft:water_cauldron[level=3]", tank::BUCKET),
];
const LAVA: [(&str, u32); 2] = [(EMPTY, 0), ("minecraft:lava_cauldron", tank::BUCKET)];

pub(super) fn exchange(
    store: &mut Store,
    routes: &[u64],
    (selector, fluid): (&str, &Fluid),
    limit: u32,
    input: bool,
    quote: impl FnOnce(u32) -> u32,
    commit: impl FnOnce(&Store, &str) -> bool,
) -> bool {
    let levels = match fluid.id.as_str() {
        "minecraft:water" => &WATER[..],
        "minecraft:lava" => &LAVA[..],
        _ => return false,
    };
    let Some(&(_, before)) = levels.iter().find(|&&(state, _)| state == selector) else {
        return false;
    };
    if !fluid.components.is_empty() {
        return false;
    }
    let Some((mut trial, local)) = fluid_trial(store, routes, fluid, limit, input) else {
        return false;
    };
    if local == 0 {
        return false;
    }
    // Only simulate the handler. Never debit or refund it separately from the
    // backpack: a crash between either of those writes would lose fluid.
    let moved = quote(local);
    if moved == 0 || moved > local {
        return false;
    }
    let Some(&(next, _)) = levels.iter().find(|&&(_, after)| {
        if input {
            before.checked_sub(after) == Some(moved)
        } else {
            after.checked_sub(before) == Some(moved)
        }
    }) else {
        return false;
    };
    if moved != local {
        let Some((exact, accepted)) = fluid_trial(store, routes, fluid, moved, input) else {
            return false;
        };
        if accepted != moved {
            return false;
        }
        trial = exact;
    }
    if !commit(&trial, next) {
        return false;
    }
    *store = trial;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Bag;

    fn fixture(id: &str, amount: u32) -> (Store, Fluid) {
        let mut bag = Bag::new(4);
        bag.upgrades[0] = tank::bucket(tank::ID, 1);
        if amount != 0 {
            assert_eq!(tank::transfer_bag(&mut bag, id, amount, true), Some(amount));
        }
        let mut store = Store::default();
        store.bags.insert(1, bag);
        (
            store,
            Fluid {
                id: id.to_owned(),
                components: vec![],
            },
        )
    }

    fn amount(store: &Store) -> u32 {
        tank::Tank::decode(store.bags[&1].upgrades[0].as_ref().unwrap())
            .unwrap()
            .amount
    }

    #[test]
    fn rejected_exchange_keeps_both_directions_unchanged() {
        for input in [true, false] {
            let (mut store, water) = fixture("minecraft:water", if input { 0 } else { 1000 });
            let original = store.encode().unwrap();
            let mut commits = 0;
            let (before, after) = if input {
                (WATER[3].0, EMPTY)
            } else {
                (EMPTY, WATER[3].0)
            };
            assert!(!exchange(
                &mut store,
                &[1],
                (before, &water),
                1000,
                input,
                |n| n,
                |trial, next| {
                    commits += 1;
                    assert_eq!(next, after);
                    assert_eq!(amount(trial), if input { 1000 } else { 0 });
                    false
                },
            ));
            assert_eq!(commits, 1);
            assert_eq!(store.encode().unwrap(), original);
        }
    }

    #[test]
    fn exact_level_steps_conserve_fluid_after_archive_reload() {
        for (id, levels) in [
            ("minecraft:water", &WATER[..]),
            ("minecraft:lava", &LAVA[..]),
        ] {
            for &(selector, before) in levels {
                for &(replacement, after) in levels {
                    if before == after {
                        continue;
                    }
                    let (mut store, fluid) = fixture(id, 1000 - before);
                    let moved = before.abs_diff(after);
                    assert!(exchange(
                        &mut store,
                        &[1],
                        (selector, &fluid),
                        1000,
                        before > after,
                        |available| {
                            assert!(available >= moved);
                            moved
                        },
                        |trial, next| {
                            assert_eq!(next, replacement);
                            assert_eq!(amount(trial) + after, 1000);
                            true
                        },
                    ));
                    let reloaded = Store::decode(&store.encode().unwrap()).unwrap();
                    assert_eq!(amount(&reloaded) + after, 1000);
                }
            }
        }
    }

    #[test]
    fn unsupported_or_inexact_transfers_never_commit() {
        for (selector, id, components, quote) in [
            ("other:tank", "minecraft:water", vec![], 1000),
            ("minecraft:water[level=0]", "minecraft:water", vec![], 1000),
            (WATER[3].0, "minecraft:lava", vec![], 1000),
            (WATER[3].0, "minecraft:water", vec![1], 1000),
            (WATER[3].0, "minecraft:water", vec![], 333),
            (WATER[3].0, "minecraft:water", vec![], 0),
            (WATER[3].0, "minecraft:water", vec![], 1001),
            (LAVA[1].0, "minecraft:lava", vec![], 999),
        ] {
            let (mut store, mut fluid) = fixture(id, 0);
            fluid.components = components;
            assert!(!exchange(
                &mut store,
                &[1],
                (selector, &fluid),
                1000,
                true,
                |_| quote,
                |_, _| panic!("invalid exchange committed"),
            ));
            assert_eq!(amount(&store), 0);
        }
    }
}
