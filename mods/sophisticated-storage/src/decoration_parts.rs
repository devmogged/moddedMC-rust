//! Release-pinned Decoration Table part planning, independent of slots and delivery.
//!
//! The caller still owns slot eligibility, the source stack and one atomic commit.
//! No preview, inventory mutation, item delivery or renderer lives here.

const MAIN_PARTS: u8 = 18;
const ACCENT_PARTS: u8 = 6;
pub(super) const ITEM_PARTS: u8 = 24;
pub(super) const NO_TINT: i32 = -1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DyePlan {
    pub(super) colors: [i32; 2],
    pub(super) parts: [u8; 3],
    pub(super) dye_items: [u8; 3],
    pub(super) remaining_credit: [u8; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    InvalidCredit,
    Unchanged,
    MissingSlots([bool; 3]),
    MissingDyes([u8; 3]),
}

// The release converts the channels to float before normalization and uses a
// stable descending fractional remainder order. In the all-zero RGB case
// Java's narrowing conversion yields zero and the equal remainders cycle RGB.
fn rgb_parts(color: i32, budget: u8) -> [u8; 3] {
    let bits = color as u32;
    let channels = [16, 8, 0].map(|shift| f32::from((bits >> shift) as u8) / 255.0);
    let sum = (channels[0] + channels[1]) + channels[2];
    let scaled = channels.map(|channel| f64::from((channel / sum) * f32::from(budget)));
    let mut assigned = scaled.map(|parts| parts as u8);
    let fraction = std::array::from_fn::<_, 3, _>(|i| scaled[i] - f64::from(assigned[i]));
    let mut order = [0, 1, 2];
    order.sort_by(|&left, &right| {
        fraction[right]
            .partial_cmp(&fraction[left])
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let leftover = budget - assigned.iter().sum::<u8>();
    for i in 0..usize::from(leftover) {
        assigned[order[i % order.len()]] += 1;
    }
    assigned
}

pub(super) fn plan(
    before: [i32; 2],
    selection: [i32; 2],
    supports: [bool; 2],
    credit: [u8; 3],
    stock: [u32; 3],
) -> Result<DyePlan, Refusal> {
    if credit.into_iter().any(|parts| parts >= ITEM_PARTS) {
        return Err(Refusal::InvalidCredit);
    }
    let mut colors = before;
    let mut parts = [0_u8; 3];
    for (slot, budget) in [MAIN_PARTS, ACCENT_PARTS].into_iter().enumerate() {
        let tint = selection[slot];
        if !supports[slot] || tint == NO_TINT || tint == before[slot] {
            continue;
        }
        colors[slot] = tint;
        for (total, add) in parts.iter_mut().zip(rgb_parts(tint, budget)) {
            *total += add;
        }
    }
    if colors == before {
        return Err(Refusal::Unchanged);
    }
    // The upstream menu requires each needed channel's physical slot to be
    // occupied independently of the credit ledger. Credit can waive the
    // debit, not this admission gate.
    settle(colors, parts, credit, stock, true)
}

/// The Sleeping Upgrade spends one whole 24-part tint, all on the main
/// channel. Use the same table slot and saved-credit rules as storage.
pub(super) fn single_main(
    before: i32,
    color: i32,
    credit: [u8; 3],
    stock: [u32; 3],
) -> Result<DyePlan, Refusal> {
    if color == NO_TINT || color == before {
        return Err(Refusal::Unchanged);
    }
    settle(
        [color, NO_TINT],
        rgb_parts(color, ITEM_PARTS),
        credit,
        stock,
        true,
    )
}

/// A programmed brush replaces both channels directly. An unset new color
/// clears an old color without a debit. Unlike the table, portable saved
/// parts can cover a charge without a physical dye stack present.
pub(super) fn paint_plan(
    before: [i32; 2],
    colors: [i32; 2],
    credit: [u8; 3],
    stock: [u32; 3],
) -> Result<DyePlan, Refusal> {
    if colors == before || colors == [NO_TINT; 2] {
        return Err(Refusal::Unchanged);
    }
    let mut parts = [0; 3];
    for (i, budget) in [MAIN_PARTS, ACCENT_PARTS].into_iter().enumerate() {
        if colors[i] != NO_TINT && colors[i] != before[i] {
            for (total, add) in parts.iter_mut().zip(rgb_parts(colors[i], budget)) {
                *total += add;
            }
        }
    }
    settle(colors, parts, credit, stock, false)
}

fn settle(
    colors: [i32; 2],
    parts: [u8; 3],
    credit: [u8; 3],
    stock: [u32; 3],
    require_slot: bool,
) -> Result<DyePlan, Refusal> {
    if credit.into_iter().any(|parts| parts >= ITEM_PARTS) {
        return Err(Refusal::InvalidCredit);
    }
    let absent = std::array::from_fn(|i| parts[i] > 0 && stock[i] == 0);
    if require_slot && absent.into_iter().any(|empty| empty) {
        return Err(Refusal::MissingSlots(absent));
    }
    let mut dye_items = [0; 3];
    let mut remaining_credit = credit;
    let mut missing = [0; 3];
    for channel in 0..3 {
        let cost = parts[channel];
        let short = cost.saturating_sub(credit[channel]);
        let debit = short.div_ceil(ITEM_PARTS);
        // Stock counts can be wide, but a single result only spends one tint.
        if stock[channel] < u32::from(debit) {
            missing[channel] = short - (stock[channel] as u8) * ITEM_PARTS;
            continue;
        }
        dye_items[channel] = debit;
        remaining_credit[channel] = credit[channel] + debit * ITEM_PARTS - cost;
    }
    if missing != [0; 3] {
        return Err(Refusal::MissingDyes(missing));
    }
    Ok(DyePlan {
        colors,
        parts,
        dye_items,
        remaining_credit,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_payment_has_no_table_slot_gate_and_clears_the_absent_tint() {
        let quoted = paint_plan([0, 0x00ff00], [0xff0000, NO_TINT], [18, 0, 0], [0; 3]).unwrap();
        assert_eq!(quoted.colors, [0xff0000, NO_TINT]);
        assert_eq!(quoted.dye_items, [0; 3]);
        assert_eq!(quoted.remaining_credit, [0; 3]);
        assert_eq!(
            paint_plan([0, 0x00ff00], [0xff0000, NO_TINT], [17, 0, 0], [0; 3]),
            Err(Refusal::MissingDyes([1, 0, 0]))
        );
    }

    #[test]
    fn normalized_channels_and_stable_equal_weights() {
        assert_eq!(rgb_parts(0xff0000, 18), [18, 0, 0]);
        assert_eq!(rgb_parts(0x030201, 18), [9, 6, 3]);
        assert_eq!(rgb_parts(0x7f7f01, 18), [9, 9, 0]);
        assert_eq!(rgb_parts(0x050505, 6), [2, 2, 2]);
        assert_eq!(rgb_parts(0x000000, 18), [6, 6, 6]);
        assert_eq!(rgb_parts(0x000000, 5), [2, 2, 1]);
    }

    #[test]
    fn pays_both_colors_and_retains_fractional_credit() {
        let before = [NO_TINT; 2];
        let selection = [0xff0000, 0x0000ff];
        let first = plan(before, selection, [true; 2], [0; 3], [1, 0, 1]).unwrap();
        assert_eq!(first.colors, selection);
        assert_eq!(first.parts, [18, 0, 6]);
        assert_eq!(first.dye_items, [1, 0, 1]);
        assert_eq!(first.remaining_credit, [6, 0, 18]);

        let reused = plan(
            before,
            [NO_TINT, 0xff0000],
            [true; 2],
            first.remaining_credit,
            [1, 0, 0],
        )
        .unwrap();
        assert_eq!(reused.dye_items, [0; 3]);
        assert_eq!(reused.remaining_credit, [0, 0, 18]);
    }

    #[test]
    fn release_palette_quote_matches_recovery_fixture() {
        let quote = plan(
            [NO_TINT; 2],
            [0xb02e26, 0x3c44aa],
            [true; 2],
            [7, 10, 0],
            [2, 1, 1],
        )
        .unwrap();
        assert_eq!(quote.parts, [13, 4, 7]);
        assert_eq!(quote.dye_items, [1, 0, 1]);
        assert_eq!(quote.remaining_credit, [18, 6, 17]);
    }

    #[test]
    fn shortage_and_unchanged_never_produce_a_plan() {
        assert_eq!(
            plan(
                [NO_TINT; 2],
                [0xff0000, 0x0000ff],
                [true; 2],
                [18, 0, 6],
                [1, 0, 0]
            ),
            Err(Refusal::MissingSlots([false, false, true]))
        );
        assert_eq!(
            plan(
                [0xff0000, 0x0000ff],
                [0xff0000, NO_TINT],
                [true; 2],
                [0; 3],
                [64; 3]
            ),
            Err(Refusal::Unchanged)
        );
        assert_eq!(
            plan(
                [NO_TINT; 2],
                [NO_TINT, 0x0000ff],
                [true, false],
                [0; 3],
                [64; 3]
            ),
            Err(Refusal::Unchanged)
        );
        assert_eq!(
            plan(
                [NO_TINT; 2],
                [0xff0000, NO_TINT],
                [true; 2],
                [24, 0, 0],
                [64; 3]
            ),
            Err(Refusal::InvalidCredit)
        );
    }

    #[test]
    fn part_conservation_across_rounding_boundaries() {
        for color in (0..=0x00ff_ffff).step_by(7919) {
            let selected = [color, color ^ 0x0055_aa33];
            for credit in [[0; 3], [23, 1, 11], [10, 23, 1]] {
                let plan = plan([NO_TINT; 2], selected, [true; 2], credit, [1; 3]).unwrap();
                assert_eq!(plan.parts.iter().sum::<u8>(), MAIN_PARTS + ACCENT_PARTS);
                for (i, old) in credit.into_iter().enumerate() {
                    assert_eq!(
                        old + plan.dye_items[i] * ITEM_PARTS,
                        plan.parts[i] + plan.remaining_credit[i]
                    );
                    assert!(plan.remaining_credit[i] < ITEM_PARTS);
                }
            }
        }
    }
}
