//! Opaque logical cubes using the reserved dry leaf carrier pool.
//! The client predicate is wire-state-wide, so any conflicting logical state vetoes it.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use pumpkin_data::{Block, BlockStateId};

use super::BlockAssets;

#[derive(Default)]
struct Catalog {
    votes: BTreeMap<u16, bool>,
}

impl Catalog {
    fn record(&mut self, wire: u16, opaque: bool) {
        self.votes
            .entry(wire)
            .and_modify(|all| *all &= opaque)
            .or_insert(opaque);
    }

    fn finish(self) -> BTreeSet<u16> {
        self.votes
            .into_iter()
            .filter_map(|(wire, all)| all.then_some(wire))
            .collect()
    }
}

#[derive(Clone, Copy)]
struct Predicates {
    solid_render: bool,
    can_occlude: bool,
    opacity: u8,
    transparent: bool,
    custom_shape: bool,
}

impl Predicates {
    const fn qualifies(self) -> bool {
        self.solid_render
            && self.can_occlude
            && self.opacity == 15
            && !self.transparent
            && !self.custom_shape
    }
}

fn reserved_wire(reserved: &HashSet<BlockStateId>, carrier: BlockStateId, remapped: bool) -> bool {
    remapped && reserved.contains(&carrier)
}

pub(super) fn collect(blocks: &[BlockAssets]) -> BTreeSet<u16> {
    let reserved: HashSet<BlockStateId> = crate::content::reserve_dry_leaves()
        .map(|(carrier, _)| carrier)
        .collect();
    let mut catalog = Catalog::default();
    // The registration code supplies BlockAssets for every installed block. Do not use
    // the shape/model catalogs here: they intentionally skip some logical states.
    // If a registration cannot be accounted for, fail closed for this optional hint.
    for assets in blocks {
        let Some(block) = Block::from_name(&assets.id) else {
            return BTreeSet::new();
        };
        if block.states.len() != assets.states.len() {
            return BTreeSet::new();
        }
        for (state, visual) in block.states.iter().zip(&assets.states) {
            let Some(entry) = pumpkin_data::content::state(state.id.as_u32()) else {
                return BTreeSet::new();
            };
            let carrier = entry.carrier;
            if !reserved_wire(&reserved, carrier, carrier.vanilla_view() != carrier) {
                continue;
            }
            let predicates = Predicates {
                solid_render: entry.state.is_solid_render(),
                can_occlude: entry.state.can_occlude(),
                opacity: entry.state.opacity,
                transparent: visual.glass_render.is_some()
                    || pumpkin_data::content::fluid_at_state(state.id).is_some(),
                custom_shape: !entry.shape.is_empty() || entry.outline_shape.is_some(),
            };
            catalog.record(carrier.as_u16(), predicates.qualifies());
        }
    }
    catalog.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unanimous_occupied_wire_states_are_emitted() {
        let mut catalog = Catalog::default();
        catalog.record(1, true);
        catalog.record(1, true);
        catalog.record(2, false);
        catalog.record(2, true);
        catalog.record(3, true);
        catalog.record(3, false);
        catalog.record(3, true);
        catalog.record(4, false);
        assert_eq!(catalog.finish(), BTreeSet::from([1]));
        assert!(Catalog::default().finish().is_empty());
    }

    #[test]
    fn all_effective_predicates_and_nontransparent_default_geometry_are_required() {
        let base = Predicates {
            solid_render: true,
            can_occlude: true,
            opacity: 15,
            transparent: false,
            custom_shape: false,
        };
        assert!(base.qualifies());
        for disallowed in [
            Predicates {
                solid_render: false,
                ..base
            },
            Predicates {
                can_occlude: false,
                ..base
            },
            Predicates {
                opacity: 14,
                ..base
            },
            Predicates { opacity: 0, ..base },
            Predicates {
                transparent: true,
                ..base
            },
            Predicates {
                custom_shape: true,
                ..base
            },
        ] {
            assert!(!disallowed.qualifies());
        }
    }

    #[test]
    fn ordinary_leaf_replacements_are_not_reserved_wire_states() {
        let pairs: Vec<_> = crate::content::reserve_dry_leaves().collect();
        assert!(!pairs.is_empty());
        let reserved: HashSet<_> = pairs.iter().map(|&(wire, _)| wire).collect();
        assert!(
            pairs
                .iter()
                .all(|&(_, ordinary)| !reserved.contains(&ordinary))
        );
        for (wire, ordinary) in pairs {
            assert!(!wire.is_waterlogged());
            assert!(reserved_wire(&reserved, wire, true));
            assert!(!reserved_wire(&reserved, wire, false));
            assert!(!reserved_wire(&reserved, ordinary, true));
        }
    }
}
