//! A Compression wrapper remembers its first physical inventory slot. Freeing
//! one wrapper never relocates a neighbor or moves the ordinary stacks left behind.
use super::{BANK_SIZE, Compound, PHYSICAL_MODE, Value, is_upgrade, valid_width, width};
use std::ops::Range;

use super::floor::PARTS;
const MAX_UPGRADES: usize = 10;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Part {
    pub owner: usize,
    pub start: usize,
    pub len: usize,
}

impl Part {
    pub(super) fn range(self) -> Range<usize> {
        self.start..self.start + self.len
    }
}

#[derive(Default)]
pub(super) struct Layout(pub Vec<Part>);

impl Layout {
    pub(super) fn load(
        data: &Compound,
        slots: &[Option<Compound>],
        primary: usize,
        ordinary_workstations: bool,
    ) -> Option<Self> {
        let mut parts = match data.get(PHYSICAL_MODE) {
            Some(Value::Byte(1)) if !data.contains_key(PARTS) => {
                let mut owners = slots.iter().enumerate().filter_map(|(owner, item)| {
                    item.as_ref().is_some_and(is_upgrade).then_some(owner)
                });
                let owner = owners.next()?;
                let len = width(data)?;
                if owners.next().is_some() || owner >= MAX_UPGRADES || len > primary {
                    return None;
                }
                vec![Part {
                    owner,
                    start: 0,
                    len,
                }]
            }
            Some(Value::Byte(2)) if !data.contains_key(BANK_SIZE) => {
                super::floor::paid_ranges(data, slots, primary, ordinary_workstations)?
                    .into_iter()
                    .map(|(owner, range)| Part {
                        owner,
                        start: range.start,
                        len: range.len(),
                    })
                    .collect()
            }
            _ => return None,
        };
        parts.sort_unstable_by_key(|part| part.start);
        Some(Self(parts))
    }

    pub(super) fn first_space(&self, owner: usize, len: usize, capacity: usize) -> Option<Part> {
        valid_width(len)?;
        if owner >= MAX_UPGRADES || self.0.iter().any(|p| p.owner == owner) {
            return None;
        }
        let mut start: usize = 0;
        for existing in &self.0 {
            if start < existing.start {
                let len = existing.start.min(capacity).checked_sub(start)?.min(len);
                return (len != 0).then_some(Part { owner, start, len });
            }
            start = existing.range().end;
        }
        let len = capacity.checked_sub(start)?.min(len);
        (len != 0).then_some(Part { owner, start, len })
    }

    pub(super) fn within(self, capacity: usize) -> Self {
        Self(
            self.0
                .into_iter()
                .filter_map(|mut part| {
                    part.len = part.len.min(capacity.checked_sub(part.start)?);
                    (part.len != 0).then_some(part)
                })
                .collect(),
        )
    }

    pub(super) fn mask(&self, range: Range<usize>) -> u64 {
        range.enumerate().fold(0, |mask, (local, slot)| {
            mask | (u64::from(self.0.iter().any(|p| p.range().contains(&slot))) << local)
        })
    }

    pub(super) fn save(&self, data: &mut Compound) {
        // A previously joined chest can now be a single. Only the live paired
        // caller may stamp this layout as belonging to a validated primary.
        data.remove(super::DOUBLE);
        data.remove(super::PAIRED_CAPACITY);
        data.remove(BANK_SIZE);
        data.remove(PARTS);
        if self.0.is_empty() {
            data.remove(PHYSICAL_MODE);
        } else if let [part] = self.0.as_slice()
            && part.start == 0
        {
            // The common single-bank save remains readable by earlier packages.
            data.insert(PHYSICAL_MODE.into(), Value::Byte(1));
            data.insert(BANK_SIZE.into(), Value::Byte(part.len as i8));
        } else {
            // Older code recognizes this as physical mode but does not accept
            // the version, rather than exposing a second virtual bank as cargo.
            data.insert(PHYSICAL_MODE.into(), Value::Byte(2));
            data.insert(
                PARTS.into(),
                Value::List(
                    self.0
                        .iter()
                        .map(|p| {
                            Value::Compound(Compound::from([
                                ("Upgrade".into(), Value::Int(p.owner as i32)),
                                ("FirstSlot".into(), Value::Int(p.start as i32)),
                                ("Size".into(), Value::Int(p.len as i32)),
                            ]))
                        })
                        .collect(),
                ),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removal_preserves_neighbor_and_first_free_range_is_reused() {
        let upgrade = || {
            Some(Compound::from([
                (
                    "id".into(),
                    Value::String(super::super::STORAGE_UPGRADE.into()),
                ),
                ("count".into(), Value::Int(1)),
            ]))
        };
        let mut layout = Layout::default();
        let a = layout.first_space(2, 5, 18).unwrap();
        layout.0.push(a);
        let b = layout.first_space(0, 3, 18).unwrap();
        layout.0.push(b);
        assert_eq!((a.start, b.start), (0, 5));
        let mut data = Compound::new();
        crate::stack_upgrades::write_slots(&mut data, vec![upgrade(), None, upgrade()]);
        layout.save(&mut data);
        assert_eq!(
            Layout::load(&data, &[upgrade(), None, upgrade()], 18, false)
                .unwrap()
                .0,
            vec![a, b]
        );
        assert!(Layout::load(&data, &[upgrade(), None, upgrade()], 7, false).is_none());
        assert!(Layout::load(&data, &[upgrade(), None, None], 18, false).is_none());
        layout.0.remove(0);
        crate::stack_upgrades::write_slots(&mut data, vec![upgrade(), None, None]);
        layout.save(&mut data);
        assert_eq!(
            Layout::load(&data, &[upgrade(), None, None], 18, false)
                .unwrap()
                .mask(2..10),
            0b111000
        );
        assert_eq!(layout.first_space(1, 4, 18).unwrap().start, 0);
        assert_eq!(
            layout.first_space(1, 6, 18),
            Some(Part {
                owner: 1,
                start: 0,
                len: 5
            })
        );
        assert_eq!(
            layout.first_space(1, 9, 15),
            Some(Part {
                owner: 1,
                start: 0,
                len: 5
            })
        );
        layout.0 = vec![a];
        layout.save(&mut data);
        assert_eq!(data.get(PHYSICAL_MODE), Some(&Value::Byte(1)));
        assert!(!data.contains_key(PARTS));
    }
}
