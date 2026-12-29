//! Stack images proposed to a physical native inventory plan, not its preimage.
//! An omitted patch and an empty patch describe the same default stack. The
//! native saved-stack form makes the patch explicit; digital keys may omit it.
//! Ownership, accepted quantities and writes remain with the runtime caller.

use super::{Compound, Value};
use std::collections::HashMap;

/// Ensure a native component compound without overwriting meaningful data or
/// turning an invalid non-compound patch into a default one.
pub fn ensure_native_patch(fields: &mut Compound) -> Option<()> {
    let Value::Compound(_) = fields
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    Some(())
}

/// Use the concise digital identity only when the actual patch is empty.
pub fn omit_empty_patch(fields: &mut Compound) {
    if matches!(fields.get("components"), Some(Value::Compound(parts)) if parts.is_empty()) {
        fields.remove("components");
    }
}

/// Encode an offered postimage. Keep other fields intact and never use this
/// to rewrite the raw snapshot supplied by the inventory owner for comparison.
pub fn native_image(mut fields: Compound) -> Option<Vec<u8>> {
    ensure_native_patch(&mut fields)?;
    fastnbt::to_bytes(&fields).ok()
}

/// Decode an offered image before applying the same native boundary conversion.
pub fn native_image_from_bytes(raw: &[u8]) -> Option<Vec<u8>> {
    native_image(fastnbt::from_bytes(raw).ok()?)
}

/// Index already admitted item groups by their exact ID without losing the
/// original first-seen order. The owner's equality must never match different
/// IDs, and its constructor/merge must preserve that ID. Component
/// normalization, quantity arithmetic and admission remain with the owner.
pub struct ItemGroups<T> {
    by_id: HashMap<String, Vec<usize>>,
    ordered: Vec<T>,
}

impl<T> Default for ItemGroups<T> {
    fn default() -> Self {
        Self {
            by_id: HashMap::new(),
            ordered: Vec::new(),
        }
    }
}

impl<T> ItemGroups<T> {
    /// Compare only within the ID bucket, in the original first-seen order.
    /// Exactly one caller-owned constructor or merge runs for each sample.
    pub fn merge_or_insert<S>(
        &mut self,
        sample: S,
        id_of: impl Fn(&S) -> &str,
        same: impl Fn(&T, &S) -> bool,
        create: impl FnOnce(S) -> T,
        merge: impl FnOnce(&mut T, S),
    ) {
        let id = id_of(&sample);
        let found = self.by_id.get(id).and_then(|indices| {
            indices
                .iter()
                .copied()
                .find(|&index| same(&self.ordered[index], &sample))
        });
        if let Some(index) = found {
            merge(&mut self.ordered[index], sample);
            return;
        }
        let index = self.ordered.len();
        self.by_id.entry(id.to_owned()).or_default().push(index);
        self.ordered.push(create(sample));
    }

    /// The index never determines the result ordering. A physical sorter
    /// may use stable ties; a digital catalogue may order its own raw samples.
    pub fn into_groups(self) -> Vec<T> {
        self.ordered
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_plain_stack_survives_digital_and_physical_directions() {
        let offered = Compound::from([
            ("id".into(), Value::String("minecraft:cobblestone".into())),
            ("count".into(), Value::Int(17)),
        ]);
        let raw = native_image(offered.clone()).unwrap();
        let mut normalized: Compound = fastnbt::from_bytes(&raw).unwrap();
        assert_eq!(normalized["components"], Value::Compound(Compound::new()));
        omit_empty_patch(&mut normalized);
        assert_eq!(normalized, offered);
    }

    #[test]
    fn a_present_wrong_shape_is_not_treated_as_missing() {
        let mut invalid = Compound::from([("components".into(), Value::Byte(0))]);
        omit_empty_patch(&mut invalid);
        assert_eq!(invalid["components"], Value::Byte(0));
        let raw = fastnbt::to_bytes(&invalid).unwrap();
        assert!(native_image_from_bytes(&raw).is_none());
    }

    #[derive(Clone, Debug, PartialEq)]
    struct Stack {
        id: String,
        key: Compound,
        raw: Vec<u8>,
    }

    #[derive(Clone, Debug, PartialEq)]
    struct Request {
        sample: Stack,
        total: u64,
        last_modified: u64,
        registry_id: Option<u32>,
    }

    fn sample(id: &str, mark: i32, raw: u8) -> Stack {
        Stack {
            id: id.to_owned(),
            key: Compound::from([
                ("id".into(), Value::String(id.into())),
                (
                    "components".into(),
                    Value::Compound(Compound::from([("sample_mark".into(), Value::Int(mark))])),
                ),
            ]),
            raw: vec![raw],
        }
    }

    fn request(stack: Stack, count: u64) -> Request {
        Request {
            sample: stack,
            total: count,
            last_modified: 0,
            registry_id: None,
        }
    }

    fn sort_requests(requests: &mut [Request]) {
        requests.sort_by(|left, right| {
            left.sample
                .id
                .cmp(&right.sample.id)
                .then_with(|| left.sample.raw.cmp(&right.sample.raw))
        });
    }

    // The previous two network catalogues owned per-ID buckets, saturating
    // totals and an explicit stable raw-sample tie break.
    fn previous_network(stacks: Vec<(Stack, u64)>) -> Vec<Request> {
        let mut by_id: HashMap<String, Vec<Request>> = HashMap::new();
        for (stack, count) in stacks {
            let bucket = by_id.entry(stack.id.clone()).or_default();
            if let Some(entry) = bucket.iter_mut().find(|e| e.sample.key == stack.key) {
                entry.total = entry.total.saturating_add(count);
            } else {
                bucket.push(request(stack, count));
            }
        }
        let mut result: Vec<Request> = by_id.into_values().flatten().collect();
        sort_requests(&mut result);
        result
    }

    fn grouped_network(stacks: Vec<(Stack, u64)>) -> Vec<Request> {
        let mut groups = ItemGroups::<Request>::default();
        for entry in stacks {
            groups.merge_or_insert(
                entry,
                |(stack, _)| stack.id.as_str(),
                |group, (stack, _)| group.sample.key == stack.key,
                |(stack, count)| request(stack, count),
                |group, (_, count)| group.total = group.total.saturating_add(count),
            );
        }
        let mut result = groups.into_groups();
        sort_requests(&mut result);
        result
    }

    #[test]
    fn indexed_network_groups_keep_first_sample_saturation_and_stable_raw_ties() {
        let stacks = [
            (sample("demo:b", 7, 2), u64::MAX),
            (sample("demo:a", 7, 1), 0),
            (sample("demo:b", 8, 2), 3),
            (sample("demo:b", 7, 4), 1),
            (sample("demo:a", 9, 1), 4),
            (sample("demo:a", 7, 8), 6),
        ];
        for start in 0..stacks.len() {
            let mut ordered = stacks.to_vec();
            ordered.rotate_left(start);
            assert_eq!(
                grouped_network(ordered.clone()),
                previous_network(ordered.clone())
            );
            ordered.reverse();
            assert_eq!(grouped_network(ordered.clone()), previous_network(ordered));
        }
    }

    #[derive(Clone, Debug, PartialEq)]
    struct PhysicalGroup {
        id: String,
        template: Compound,
        total: u64,
    }

    fn previous_physical(samples: &[(String, Compound, u64)]) -> Vec<PhysicalGroup> {
        let mut groups: Vec<PhysicalGroup> = Vec::new();
        for (id, template, count) in samples {
            if let Some(group) = groups.iter_mut().find(|group| &group.template == template) {
                group.total += count;
            } else {
                groups.push(PhysicalGroup {
                    id: id.clone(),
                    template: template.clone(),
                    total: *count,
                });
            }
        }
        groups
    }

    fn grouped_physical(samples: &[(String, Compound, u64)]) -> Vec<PhysicalGroup> {
        let mut groups = ItemGroups::<PhysicalGroup>::default();
        for (id, template, count) in samples {
            groups.merge_or_insert(
                (id, template.clone(), *count),
                |(id, _, _)| id.as_str(),
                |group, (_, template, _)| group.template == *template,
                |(id, template, count)| PhysicalGroup {
                    id: id.clone(),
                    template,
                    total: count,
                },
                |group, (_, _, count)| group.total += count,
            );
        }
        groups.into_groups()
    }

    #[test]
    fn indexed_physical_groups_preserve_global_first_seen_order_and_full_templates() {
        let physical = |id: &str, mark, unknown, count| {
            let mut template = sample(id, mark, 0).key;
            template.insert("count".into(), Value::Int(1));
            template.insert("other_saved_field".into(), Value::Int(unknown));
            (id.to_owned(), template, count)
        };
        let samples = [
            physical("demo:z", 7, 1, 2),
            physical("demo:a", 7, 1, 1),
            physical("demo:z", 7, 2, 5),
            physical("demo:a", 7, 1, 2),
            physical("demo:z", 7, 1, 3),
            physical("demo:z", 8, 1, 3),
        ];
        for start in 0..samples.len() {
            let mut ordered = samples.to_vec();
            ordered.rotate_left(start);
            let mut previous = previous_physical(&ordered);
            let mut indexed = grouped_physical(&ordered);
            assert_eq!(indexed, previous);
            // Storage uses a stable sort of its evaluated key; equal keys
            // must retain the complete original group discovery order.
            previous.sort_by_key(|group| group.total);
            indexed.sort_by_key(|group| group.total);
            assert_eq!(indexed, previous);
        }
    }

    #[test]
    fn distinct_ids_do_not_invoke_the_expensive_component_comparator() {
        let comparisons = std::cell::Cell::new(0);
        let mut groups = ItemGroups::<String>::default();
        for index in 0..100 {
            groups.merge_or_insert(
                format!("demo:item_{index}"),
                String::as_str,
                |left, right| {
                    comparisons.set(comparisons.get() + 1);
                    left == right
                },
                |id| id,
                |_, _| unreachable!("all IDs are distinct"),
            );
        }
        assert_eq!(comparisons.get(), 0);
        assert_eq!(groups.into_groups().len(), 100);
    }
}
