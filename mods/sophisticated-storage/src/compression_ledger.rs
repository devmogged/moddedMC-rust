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
    valid(chain)?;
    let mut output = Vec::with_capacity(chain.len());
    let mut cumulative = 0u64;
    for rung in chain {
        cumulative = (cumulative * u64::from(rung.ratio) + u64::from(rung.count)).min(MAX_COUNT);
        output.push(u32::try_from(cumulative).ok()?);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn r(count: u32, capacity: u32, ratio: u32) -> Rung {
        Rung {
            count,
            capacity,
            ratio,
        }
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
