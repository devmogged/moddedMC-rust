//! The released local-only Town assets. Source templates stay in the owner's
//! licensed release JAR; never substitute an approximate building or empty loot.

use std::{collections::BTreeSet, sync::Arc};

use fastnbt::Value;
use moddedmc_api::resources::{self, RecipeCache};

use super::super::templates::{self, ROTATIONS, RawTemplate};

pub(super) const BARREL: &str = "alexscaves:gingerbarrel";
pub(super) const MARKER: &str = "minecraft:structure_block";

struct Released {
    name: &'static str,
    digest: &'static str,
    size: [i32; 3],
    markers: usize,
}

const RELEASE: [Released; 11] = [
    Released {
        name: "gingerbread_town_center",
        digest: "c4f7eb6ce57684ca6b5272d0b8ccf16d7b114bdc911d339fae0eab013600dcc2",
        size: [15, 20, 15],
        markers: 6,
    },
    Released {
        name: "gingerbread_house_0",
        digest: "d020f5f07f868c8d3449dd2f60406ad6103a6d2721957a932c310d7f289541f4",
        size: [3, 4, 3],
        markers: 1,
    },
    Released {
        name: "gingerbread_house_1",
        digest: "8a207858d4fea7609bca47417cf88071593fb6df82f139696c6afdbb2259fab1",
        size: [3, 4, 3],
        markers: 1,
    },
    Released {
        name: "gingerbread_house_2",
        digest: "bb43c7268d8a2fd0c7a1f5ba60ba9a484749b01e8585e771452dc227bb841fdc",
        size: [7, 6, 7],
        markers: 1,
    },
    Released {
        name: "gingerbread_house_3",
        digest: "40beaf8187d064bd53d6f4d6b854a5884feac56b19a0ecd1b07f13043a78d45e",
        size: [3, 4, 3],
        markers: 0,
    },
    Released {
        name: "gingerbread_house_4",
        digest: "76bb21139f9bfd2830f7ca78e4777ca0deb77a00839da62957ec1279b9cb3b28",
        size: [6, 3, 5],
        markers: 1,
    },
    Released {
        name: "gingerbread_house_5",
        digest: "fa0fab627bf458d4c6bf36613de9a574f70c74c36e16bc5b4e8ae437765ebc6a",
        size: [3, 4, 3],
        markers: 0,
    },
    Released {
        name: "gingerbread_house_6",
        digest: "5a078eb3bd12e5fe407ce9daf5ac2a802564e401d2b09144557f7e076c6247f6",
        size: [3, 6, 3],
        markers: 1,
    },
    Released {
        name: "gingerbread_house_7",
        digest: "a0a0ce6cbfa22a30b1811c8877a02e79ddd63346cd64dbe863c5c7d693bef2e4",
        size: [6, 6, 6],
        markers: 1,
    },
    Released {
        name: "gingerbread_house_8",
        digest: "26807c6025ed777af289e4aee297385df5343bf6b070244fc6717753bf82fddb",
        size: [3, 4, 3],
        markers: 0,
    },
    Released {
        name: "gingerbread_house_9",
        digest: "c060eaeba67a056a426fe0e09d658514a82abb6d6d5684c3118c26da33841f06",
        size: [1, 5, 3],
        markers: 0,
    },
];

pub(super) type Catalog = [Template; RELEASE.len()];

pub(super) struct Template {
    pub(super) raw: RawTemplate,
    pub(super) states: Vec<[u32; 4]>,
    pub(super) loot_at: BTreeSet<[i32; 3]>,
}

impl Template {
    fn validate(raw: RawTemplate, release: &Released, air: u32) -> Option<Self> {
        if raw.size != release.size || !raw.entities.is_empty() {
            return None;
        }
        let mut visited = BTreeSet::new();
        let mut markers = BTreeSet::new();
        let mut barrels = BTreeSet::new();
        for cell in &raw.blocks {
            if !cell
                .pos
                .into_iter()
                .zip(raw.size)
                .all(|(v, bound)| (0..bound).contains(&v))
                || !visited.insert(cell.pos)
            {
                return None;
            }
            match (
                raw.palette.get(cell.state)?.name.as_str(),
                cell.nbt.as_ref(),
            ) {
                (MARKER, Some(nbt))
                    if matches!(nbt.get("metadata"), Some(Value::String(s)) if s == "loot_chest")
                        && matches!(nbt.get("mode"), Some(Value::String(s)) if s == "DATA") =>
                {
                    let [x, y, z] = cell.pos;
                    markers.insert([x, y.checked_sub(1)?, z]);
                }
                (BARREL, Some(nbt)) if matches!(nbt.get("Items"), Some(Value::List(items)) if items.is_empty()) =>
                {
                    barrels.insert(cell.pos);
                }
                (MARKER | BARREL, _) | (_, Some(_)) => return None,
                (_, None) => {}
            }
        }
        if markers.len() != release.markers || markers != barrels {
            return None;
        }
        let states = raw
            .palette
            .iter()
            .map(|state| {
                if state.name == MARKER {
                    return Some([air; 4]);
                }
                let [Some(n), Some(e), Some(s), Some(w)] =
                    ROTATIONS.map(|rotation| templates::state_id(state, rotation))
                else {
                    return None;
                };
                Some([n, e, s, w])
            })
            .collect::<Option<_>>()?;
        Some(Self {
            raw,
            states,
            loot_at: markers,
        })
    }
}

pub(super) fn town() -> Option<Arc<Option<Catalog>>> {
    static CACHE: RecipeCache<Option<Catalog>> = RecipeCache::new();
    let (_, cached) = CACHE.current(resources::require().ok()?, |resources| {
        Some((|| {
            let air = crate::CONTENT.get()?.state("minecraft:air")?;
            RELEASE
                .iter()
                .map(|release| {
                    let path = format!("alexscaves:structure/{}.nbt", release.name);
                    let raw =
                        RawTemplate::decode(&resources.read(&path)?, release.digest, 128 * 1024)?;
                    Template::validate(raw, release, air)
                })
                .collect::<Option<Vec<_>>>()?
                .try_into()
                .ok()
        })())
    })?;
    Some(cached)
}
