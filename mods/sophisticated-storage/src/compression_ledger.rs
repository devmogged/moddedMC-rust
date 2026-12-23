//! Physical counts for one contiguous compression chain, coarse to fine.
//!
//! These methods quote an edit without touching the saved inventory. The
//! caller binds the chain and both images to the backing inventory CAS.
const MAX_COUNT: u64 = i32::MAX as u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rung {
    pub(crate) count: u32,
    pub(crate) capacity: u32,
    /// Number of items at this rung represented by one item in the previous rung.
    /// Exactly one for the first rung, 2 or more thereafter.
    pub(crate) ratio: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Quote {
    pub(crate) moved: u32,
    pub(crate) counts: Vec<u32>,
}

pub(crate) fn projected(chain: &[Rung]) -> Option<Vec<u32>> {
    cumulative(chain, |rung| rung.count)
}

/// CompressionInventoryPart gives each finer rung its own capacity plus every
/// coarser capacity in the finer units. Fullness must use this number, not the
/// item count of a physical pile or the narrowed network projection.
pub(crate) fn projected_capacity(chain: &[Rung]) -> Option<Vec<u32>> {
    cumulative(chain, |rung| rung.capacity)
}

fn cumulative(chain: &[Rung], read: impl Fn(&Rung) -> u32) -> Option<Vec<u32>> {
    valid(chain)?;
    let mut output = Vec::with_capacity(chain.len());
    let mut total = 0u64;
    for rung in chain {
        total = (total * u64::from(rung.ratio) + u64::from(read(rung))).min(MAX_COUNT);
        output.push(u32::try_from(total).ok()?);
    }
    Some(output)
}

pub(crate) fn extract(chain: &[Rung], slot: usize, amount: u32) -> Option<Quote> {
    let qty = amount.min(*projected(chain)?.get(slot)?);
    if qty == 0 {
        return None;
    }
    let mut counts: Vec<_> = chain.iter().map(|rung| rung.count).collect();
    let mut needed = qty;
    for at in (0..=slot).rev() {
        if counts[at] >= needed {
            counts[at] -= needed;
            return Some(Quote { moved: qty, counts });
        }
        if at == 0 {
            return None;
        }
        let missing = needed - counts[at];
        let ratio = chain[at].ratio;
        needed = missing.div_ceil(ratio);
        // The lower remainder is less than ratio even at the signed count limit.
        let remainder = u64::from(needed) * u64::from(ratio) - u64::from(missing);
        counts[at] = u32::try_from(remainder).ok()?;
        if counts[at] > chain[at].capacity.max(chain[at].count) {
            return None;
        }
    }
    None
}

pub(crate) fn insert(chain: &[Rung], slot: usize, amount: u32) -> Option<Quote> {
    valid(chain)?;
    chain.get(slot)?;
    if amount == 0 || u64::from(amount) > MAX_COUNT {
        return None;
    }
    let mut counts: Vec<_> = chain.iter().map(|rung| rung.count).collect();
    let refused = carry(chain, &mut counts, slot, u64::from(amount))?;
    let moved = amount.checked_sub(u32::try_from(refused).ok()?)?;
    (moved > 0).then_some(Quote { moved, counts })
}

/// Compact existing physical quantities toward the coarsest available rung
/// without offering or withdrawing any items.
pub(crate) fn repack(chain: &[Rung]) -> Option<Vec<u32>> {
    valid(chain)?;
    let mut chain = chain.to_vec();
    let mut counts = chain.iter().map(|rung| rung.count).collect::<Vec<_>>();
    for slot in (1..chain.len()).rev() {
        if carry(&chain, &mut counts, slot, 0)? != 0 {
            return None;
        }
        for (rung, &count) in chain.iter_mut().zip(&counts) {
            rung.count = count;
        }
    }
    Some(counts)
}

fn carry(chain: &[Rung], counts: &mut [u32], at: usize, incoming: u64) -> Option<u64> {
    let rung = chain[at];
    let mut total = incoming.checked_add(u64::from(rung.count))?;
    let ratio = u64::from(rung.ratio);
    if at > 0 && total >= ratio {
        let offered = total / ratio;
        let refused = carry(chain, counts, at - 1, offered)?;
        total -= (offered - refused) * ratio;
    }
    // Existing over-limit legacy stock stays accessible; it never raises the base limit.
    let accepted = total.min(u64::from(rung.capacity.max(rung.count)));
    counts[at] = u32::try_from(accepted).ok()?;
    Some(total - accepted)
}

fn valid(chain: &[Rung]) -> Option<()> {
    if !(1..=9).contains(&chain.len())
        || chain.first()?.ratio != 1
        || chain.iter().skip(1).any(|rung| rung.ratio < 2)
        || chain.iter().any(|rung| {
            rung.capacity == 0
                || [rung.count, rung.capacity, rung.ratio]
                    .into_iter()
                    .any(|value| u64::from(value) > MAX_COUNT)
        })
    {
        return None;
    }
    Some(())
}

/// Validate the installed fixed slot order using each slot's effective identity
/// (physical stack, or its saved memory filter when empty). A hole still
/// consumes a rung. Items beyond the final decompression are incompatible.
#[cfg(test)]
pub(crate) fn incompatible_slots<T: Clone + PartialEq>(
    slots: &[Option<T>],
    mut decompress: impl FnMut(&T) -> Option<T>,
) -> Vec<usize> {
    let Some(start) = slots.iter().position(Option::is_some) else {
        return Vec::new();
    };
    let mut expected = slots[start].clone();
    let mut rejects = Vec::new();
    for (index, slot) in slots.iter().enumerate().skip(start) {
        if let Some(present) = slot
            && expected.as_ref() != Some(present)
        {
            rejects.push(index);
        }
        expected = expected.as_ref().and_then(&mut decompress);
    }
    rejects
}
#[derive(Clone, Copy)]
pub(crate) enum Direction {
    Insert,
    Extract,
}

/// Build and apply a physical bank postimage to a private Inventory draft. The
/// caller must prove recipe-chain identity first and commit using the owning
/// block/entity snapshot; this function never publishes to the world.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_physical_quote(
    inventory: &mut crate::inventory::Inventory,
    bank: std::ops::Range<usize>,
    templates: &[Vec<u8>],
    expected: &[Option<Vec<u8>>],
    limits_and_ratios: &[(u32, u32)],
    selected: usize,
    transfer: &[u8],
    direction: Direction,
) -> Option<Vec<u8>> {
    use crate::inventory::decode_stack;
    use fastnbt::Value;

    if bank.len() != templates.len()
        || templates.len() != expected.len()
        || expected.len() != limits_and_ratios.len()
        || !inventory.matches_page(bank.clone(), expected.iter().map(Option::as_deref))
    {
        return None;
    }
    let templates: Vec<_> = templates
        .iter()
        .map(|bytes| {
            let stack = decode_stack(bytes)?;
            (stack.get("count") == Some(&Value::Int(1))).then_some(stack)
        })
        .collect::<Option<_>>()?;
    if templates
        .iter()
        .enumerate()
        .any(|(i, stack)| templates[..i].contains(stack))
    {
        return None;
    }

    let mut incoming = decode_stack(transfer)?;
    let Value::Int(amount) = incoming.insert("count".into(), Value::Int(1))? else {
        return None;
    };
    let amount = u32::try_from(amount).ok()?;
    if &incoming != templates.get(selected)? {
        return None;
    }
    let bank_shape: Vec<_> = expected
        .iter()
        .zip(&templates)
        .zip(limits_and_ratios)
        .map(|((saved, template), &(capacity, ratio))| {
            let count = if let Some(saved) = saved {
                let mut saved = decode_stack(saved)?;
                let Value::Int(count) = saved.insert("count".into(), Value::Int(1))? else {
                    return None;
                };
                if &saved != template || count <= 0 {
                    return None;
                }
                u32::try_from(count).ok()?
            } else {
                0
            };
            Some(Rung {
                count,
                capacity,
                ratio,
            })
        })
        .collect::<Option<_>>()?;
    let quote = match direction {
        Direction::Insert => insert(&bank_shape, selected, amount)?,
        Direction::Extract => extract(&bank_shape, selected, amount)?,
    };
    if !preserves_mass(&bank_shape, selected, &quote, direction) {
        return None;
    }
    let replacement = templates
        .into_iter()
        .zip(quote.counts)
        .map(|(mut stack, count)| {
            if count == 0 {
                return Some(None);
            }
            stack.insert("count".into(), Value::Int(i32::try_from(count).ok()?));
            Some(Some(fastnbt::to_bytes(&stack).ok()?))
        })
        .collect::<Option<Vec<_>>>()?;
    incoming.insert("count".into(), Value::Int(i32::try_from(quote.moved).ok()?));
    let paid = fastnbt::to_bytes(&incoming).ok()?;
    inventory.replace_exact_page(
        bank,
        expected.iter().map(Option::as_deref),
        replacement.iter().map(Option::as_deref),
    )?;
    Some(paid)
}
fn preserves_mass(chain: &[Rung], selected: usize, quote: &Quote, direction: Direction) -> bool {
    let verify = || {
        if chain.len() != quote.counts.len() || selected >= chain.len() || quote.moved == 0 {
            return None;
        }
        let weight = chain[selected + 1..]
            .iter()
            .try_fold(1u128, |weight, rung| {
                weight.checked_mul(u128::from(rung.ratio))
            })?;
        let moved = weight.checked_mul(u128::from(quote.moved))?;
        let (before, after) = chain.iter().zip(&quote.counts).try_fold(
            (0u128, 0u128),
            |(before, after), (rung, &after_count)| {
                let ratio = u128::from(rung.ratio);
                Some((
                    before
                        .checked_mul(ratio)?
                        .checked_add(u128::from(rung.count))?,
                    after
                        .checked_mul(ratio)?
                        .checked_add(u128::from(after_count))?,
                ))
            },
        )?;
        Some(match direction {
            Direction::Insert => before.checked_add(moved)? == after,
            Direction::Extract => after.checked_add(moved)? == before,
        })
    };
    verify() == Some(true)
}
#[cfg(test)]
mod tests {
    #[test]
    fn a_full_fine_pile_is_not_a_full_projected_denomination() {
        let chain = [
            Rung {
                count: 7,
                capacity: 64,
                ratio: 1,
            },
            Rung {
                count: 64,
                capacity: 64,
                ratio: 4,
            },
        ];
        assert_eq!(projected(&chain), Some(vec![7, 92]));
        assert_eq!(projected_capacity(&chain), Some(vec![64, 320]));
    }

    use super::*;

    fn r(count: u32, capacity: u32, ratio: u32) -> Rung {
        Rung {
            count,
            capacity,
            ratio,
        }
    }

    #[test]
    fn admission_advances_across_holes_without_matching_the_wrong_rung() {
        let next = |id: &&str| match *id {
            "blue_ice" => Some("packed_ice"),
            "packed_ice" => Some("ice"),
            _ => None,
        };
        assert!(
            incompatible_slots(&[None, Some("blue_ice"), None, Some("ice"), None], next).is_empty()
        );
        assert_eq!(
            incompatible_slots(
                &[Some("blue_ice"), None, Some("packed_ice"), Some("ice")],
                next
            ),
            vec![2, 3]
        );
    }
    #[test]
    fn physical_edit_requires_exact_preimage_and_only_pays_the_requested_form() {
        use crate::inventory::{Compound, Inventory, decode_stack};
        use fastnbt::Value;
        let stack = |id: &str| {
            fastnbt::to_bytes(&Compound::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(1)),
            ]))
            .unwrap()
        };
        let templates = [
            stack("minecraft:blue_ice"),
            stack("minecraft:packed_ice"),
            stack("minecraft:ice"),
        ];
        let mut inventory =
            Inventory::read(&fastnbt::to_bytes(&Compound::new()).unwrap(), 4).unwrap();
        inventory
            .replace_page(
                0..4,
                [
                    Some(templates[0].as_slice()),
                    None,
                    None,
                    Some(stack("minecraft:diamond").as_slice()),
                ]
                .into_iter(),
            )
            .unwrap();
        let expected = inventory.page_stacks(0..3).unwrap();
        let limits = [(64, 1), (64, 9), (64, 9)];
        let paid = apply_physical_quote(
            &mut inventory,
            0..3,
            &templates,
            &expected,
            &limits,
            2,
            &templates[2],
            Direction::Extract,
        )
        .unwrap();
        assert_eq!(decode_stack(&paid), decode_stack(&templates[2]));
        assert_eq!(inventory.preview(1).unwrap().0, 8);
        assert_eq!(inventory.preview(2).unwrap().0, 8);
        assert_eq!(inventory.preview(3).unwrap().0, 1);
        assert!(
            apply_physical_quote(
                &mut inventory,
                0..3,
                &templates,
                &expected,
                &limits,
                2,
                &templates[2],
                Direction::Extract
            )
            .is_none()
        );
        let reduced = inventory.page_stacks(0..3).unwrap();
        assert!(
            apply_physical_quote(
                &mut inventory,
                0..3,
                &templates,
                &reduced,
                &limits,
                2,
                &templates[0],
                Direction::Insert
            )
            .is_none()
        );
        assert!(
            apply_physical_quote(
                &mut inventory,
                0..3,
                &templates,
                &reduced,
                &limits,
                2,
                &templates[2],
                Direction::Insert
            )
            .is_some()
        );
        assert_eq!(
            inventory
                .page_stacks(0..1)
                .unwrap()
                .iter()
                .map(|x| x.as_deref().and_then(decode_stack))
                .collect::<Vec<_>>(),
            vec![decode_stack(&templates[0])]
        );
        assert!(inventory.preview(1).is_none());
        assert!(inventory.preview(2).is_none());
    }
    #[test]
    fn capacity_change_compacts_existing_stock_without_creating_supply() {
        let expanded = [r(64, 128, 1), r(18, 128, 9), r(19, 128, 9)];
        let counts = repack(&expanded).unwrap();
        assert_eq!(counts, [66, 2, 1]);
        let compacted = [
            r(counts[0], 128, 1),
            r(counts[1], 128, 9),
            r(counts[2], 128, 9),
        ];
        assert_eq!(
            projected(&expanded).unwrap().last(),
            projected(&compacted).unwrap().last()
        );

        let still_full = [r(64, 64, 1), r(64, 64, 9), r(63, 64, 9)];
        assert_eq!(repack(&still_full).unwrap(), [64, 64, 63]);
    }

    #[test]
    fn mass_witness_rejects_one_extra_coarse_or_fine_item() {
        let chain = [r(1, 64, 1), r(0, 64, 9), r(0, 64, 9)];
        let good = extract(&chain, 2, 1).unwrap();
        assert!(preserves_mass(&chain, 2, &good, Direction::Extract));
        let mut fabricated = good;
        fabricated.counts[0] += 1;
        assert!(!preserves_mass(&chain, 2, &fabricated, Direction::Extract));
        fabricated.counts[0] -= 1;
        fabricated.counts[2] += 1;
        assert!(!preserves_mass(&chain, 2, &fabricated, Direction::Extract));
    }
    #[test]
    fn projections_are_overlapping_not_independent_inventories() {
        let chain = [r(1, 64, 1), r(2, 64, 9), r(3, 64, 4)];
        assert_eq!(projected(&chain), Some(vec![1, 11, 47]));
        let q = extract(&chain, 2, 12).unwrap();
        assert_eq!(
            q,
            Quote {
                moved: 12,
                counts: vec![0, 8, 3]
            }
        );
        // A quote never changes the caller's physical preimage.
        assert_eq!(projected(&chain), Some(vec![1, 11, 47]));
    }

    #[test]
    fn carry_uses_coarser_capacity_then_returns_remainder() {
        let chain = [r(1, 2, 1), r(0, 4, 9)];
        assert_eq!(
            insert(&chain, 1, 17),
            Some(Quote {
                moved: 13,
                counts: vec![2, 4]
            })
        );
        assert_eq!(insert(&[r(2, 2, 1), r(4, 4, 9)], 1, 1), None);
    }

    #[test]
    fn bounds_refuse_malformed_chains_and_unplaceable_change() {
        assert_eq!(projected(&[r(1, 1, 2)]), None);
        assert_eq!(projected(&[r(1, 1, 1), r(1, 1, 1)]), None);
        assert_eq!(extract(&[r(1, 1, 1), r(0, 2, 9)], 1, 1), None);
        assert_eq!(
            projected(&[r(i32::MAX as u32, 64, 1), r(0, 64, 9)]),
            Some(vec![i32::MAX as u32; 2])
        );
    }
}
