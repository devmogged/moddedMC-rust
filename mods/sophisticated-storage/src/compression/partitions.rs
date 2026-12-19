//! A Compression wrapper remembers its first physical inventory slot. Freeing
//! one wrapper never relocates a neighbor or moves the ordinary stacks left behind.
use super::{BANK_SIZE, Compound, PHYSICAL_MODE, Value, is_upgrade, valid_width, width};
use std::ops::Range;

const PARTS: &str = "sophisticatedstorage:compression_parts";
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
    ) -> Option<Self> {
        let mut owners = slots
            .iter()
            .enumerate()
            .filter_map(|(i, stack)| stack.as_ref().is_some_and(is_upgrade).then_some(i))
            .collect::<Vec<_>>();
        let mut parts = match data.get(PHYSICAL_MODE) {
            Some(Value::Byte(1)) if owners.len() == 1 && !data.contains_key(PARTS) => vec![Part {
                owner: owners[0],
                start: 0,
                len: width(data)?,
            }],
            Some(Value::Byte(2)) if !data.contains_key(BANK_SIZE) => {
                let Value::List(entries) = data.get(PARTS)? else {
                    return None;
                };
                if entries.is_empty()
                    || entries.len() != owners.len()
                    || entries.len() > MAX_UPGRADES
                {
                    return None;
                }
                entries
                    .iter()
                    .map(|v| {
                        let Value::Compound(row) = v else { return None };
                        let number = |key| match row.get(key)? {
                            Value::Int(n) => usize::try_from(*n).ok(),
                            _ => None,
                        };
                        Some(Part {
                            owner: number("Upgrade")?,
                            start: number("FirstSlot")?,
                            len: valid_width(number("Size")?)?,
                        })
                    })
                    .collect::<Option<Vec<_>>>()?
            }
            _ => return None,
        };
        parts.sort_unstable_by_key(|p| p.start);
        let mut end = 0;
        for part in &parts {
            if part.start < end || part.owner >= MAX_UPGRADES {
                return None;
            }
            end = part.start.checked_add(part.len)?;
            if end > primary {
                return None;
            }
            let index = owners.iter().position(|owner| *owner == part.owner)?;
            owners.swap_remove(index);
        }
        owners.is_empty().then_some(Self(parts))
    }

    pub(super) fn first_space(&self, owner: usize, len: usize, capacity: usize) -> Option<Part> {
        valid_width(len)?;
        if owner >= MAX_UPGRADES || self.0.iter().any(|p| p.owner == owner) {
            return None;
        }
        let mut start: usize = 0;
        for existing in &self.0 {
            if start.checked_add(len)? <= existing.start {
                break;
            }
            start = existing.range().end;
        }
        (start.checked_add(len)? <= capacity).then_some(Part { owner, start, len })
    }

    pub(super) fn mask(&self, range: Range<usize>) -> u64 {
        range.enumerate().fold(0, |mask, (local, slot)| {
            mask | (u64::from(self.0.iter().any(|p| p.range().contains(&slot))) << local)
        })
    }

    pub(super) fn save(&self, data: &mut Compound) {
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
        layout.save(&mut data);
        assert_eq!(
            Layout::load(&data, &[upgrade(), None, upgrade()], 18)
                .unwrap()
                .0,
            vec![a, b]
        );
        assert!(Layout::load(&data, &[upgrade(), None, upgrade()], 7).is_none());
        assert!(Layout::load(&data, &[upgrade(), None, None], 18).is_none());
        layout.0.remove(0);
        layout.save(&mut data);
        assert_eq!(
            Layout::load(&data, &[upgrade(), None, None], 18)
                .unwrap()
                .mask(2..10),
            0b111000
        );
        assert_eq!(layout.first_space(1, 4, 18).unwrap().start, 0);
        assert_eq!(layout.first_space(1, 6, 18).unwrap().start, 8);
        assert!(layout.first_space(1, 9, 15).is_none());
        layout.0 = vec![a];
        layout.save(&mut data);
        assert_eq!(data.get(PHYSICAL_MODE), Some(&Value::Byte(1)));
        assert!(!data.contains_key(PARTS));
    }
}
