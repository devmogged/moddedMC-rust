//! Authored Magnetic and Toxic cave ruin families from Alex's Caves 2.0.2.
//! The release's original local templates are loaded only when installed.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    resources::{self, RecipeCache},
    worldgen_configured_features::{Context, Region},
};

use super::templates::{
    ROTATIONS, RawTemplate, can_replace, rotated_cell, rotated_size, ruin_floor, state_id,
};

pub(super) const ID: &str = "alexscaves:underground_ruins";
const MARKER: &str = "minecraft:structure_block";
const MAX_TEMPLATE_BYTES: usize = 128 * 1024;

struct Family {
    name: &'static str,
    barrel: &'static str,
    loot: &'static str,
    digests: &'static [Option<&'static str>],
}

const FAMILIES: [Family; 2] = [
    Family {
        name: "magnetic_ruins",
        barrel: "alexscaves:metal_barrel",
        loot: "alexscaves:chests/magnetic_ruins",
        digests: &[
            Some("76c0faa13690e74e61fadf8527deb35211db760b43bd3a50446f29a8f1fc5864"),
            Some("d10cf6b99cd01076aa52d66cffe8e85a6187758b6479cd49f6ed9f978f5ae673"),
            Some("5e8779acf7099849bebe508c6a32c363114f9b17b65fee986616b9cfd676db0e"),
            Some("4e595960ce08fe07c91b59eb9c6491d93eeb34e5434d2a2bafe842dd63a59a08"),
            // The release lists this slot but has no template. Do not redraw.
            None,
            Some("57bf6eb9a17f21ee8b15c5ad923805105fcd51c1c90e8b832ef1301a42da131d"),
            Some("e271db9860dcfcec47524a190ed435102bed1f621cb89dd7d26995624abd87bf"),
            Some("857095788f922489e7d3b8fd5dbf93f45e5b8e04acb0d4f86ed3cf0ad14e4f27"),
            Some("fa3002c94d3a1d863625f5151bafd4b37fbac71050fa5cd1bc3692ae3c6ca0f4"),
            Some("f8dc21d96b1f6a32b662dc5830e8d48aea37af0413658b73db7ef5deb7ed1e04"),
        ],
    },
    Family {
        name: "toxic_ruins",
        barrel: "alexscaves:rusty_barrel",
        loot: "alexscaves:chests/toxic_ruins",
        digests: &[
            Some("ec9b3210ea074a99a0e1d7ecff549485480820e899ea9bfde9947be5a66b56c5"),
            Some("225a8f2c78cc1d0e0f07e06fad2247be9cabff66c6bcdc5631fc2892d11112cd"),
            Some("0f31bf0a48501afc2893462d36f330ef3304a1374894bec194d9a29d50d5242b"),
            Some("85cb43ba7de988560cd6d8b13def352df28bc29b56c2635aaeedf3be036daed1"),
            Some("386eaeebf8ad7e2c0bfc946080fb48a4cbaab4f79f7862205569f6acf3c04c0e"),
            Some("b7eba2b55657a7bdaa2744b56463d880cee539782875345196bbfbfadfabe04b"),
            Some("9742a525bf105ffc9a474cc49d724b88eed66e0420d842400467fa2cf13165ff"),
            Some("6424ceeb2ba5754f31327916bf9f9087ffda353d3b1203c6f2ad2aa33ae07d30"),
            Some("487b6e6976f5afbfdca96d8aee66e98d74e21cda4c8156b1d5789099926febb3"),
            Some("cdc766f741183a99bfc74c573168009a5899380a1951a68b7c427bcb6a2aec61"),
            Some("3eef8d497c67df7edd0e2eb5e035b2d0cb53fa75a404aef80a7b81683dd2f720"),
            Some("5ccd641bdddf104023178bc56ce12149363357a12cbb07c11a0c30e5473a9e7c"),
        ],
    },
];

#[derive(serde::Deserialize)]
struct Config {
    structures: Vec<String>,
    chest_loot: String,
    sink_by: i32,
}

impl Family {
    fn matches(&self, config: &Config) -> bool {
        self.loot == config.chest_loot
            && self.digests.len() == config.structures.len()
            && config
                .structures
                .iter()
                .enumerate()
                .all(|(slot, id)| *id == format!("alexscaves:{}_{slot}", self.name))
    }
}

struct Template {
    raw: RawTemplate,
    loot: Vec<[i32; 3]>,
}

impl Template {
    fn new(raw: RawTemplate, family: &Family) -> Option<Self> {
        if raw.palette.is_empty()
            || !raw.entities.is_empty()
            || raw.size.into_iter().any(|dim| !(1..=24).contains(&dim))
        {
            return None;
        }
        let mut positions = BTreeMap::new();
        let mut loot = Vec::new();
        for cell in &raw.blocks {
            let state = raw.palette.get(cell.state)?;
            if !cell
                .pos
                .into_iter()
                .zip(raw.size)
                .all(|(p, n)| (0..n).contains(&p))
                || positions.insert(cell.pos, cell).is_some()
            {
                return None;
            }
            if state.name == MARKER {
                let data = cell.nbt.as_ref()?;
                if !matches!(data.get("mode"), Some(Value::String(s)) if s == "DATA")
                    || !matches!(data.get("metadata"), Some(Value::String(s)) if s == "loot_chest")
                {
                    return None;
                }
                let [x, y, z] = cell.pos;
                loot.push([x, y.checked_sub(1)?, z]);
            }
        }
        let mut seen = BTreeSet::new();
        for &target in &loot {
            let cell = positions.get(&target)?;
            if !seen.insert(target)
                || raw.palette.get(cell.state)?.name != family.barrel
                || !matches!(
                    cell.nbt.as_ref()?.get("id"),
                    Some(Value::String(id)) if id == "alexscaves:metal_barrel"
                )
            {
                return None;
            }
        }
        Some(Self { raw, loot })
    }
}

type Catalog = Vec<Vec<Option<Template>>>;

fn catalog() -> Option<Arc<Catalog>> {
    static CACHE: RecipeCache<Catalog> = RecipeCache::new();
    let (_, catalog) = CACHE.current(resources::require().ok()?, |sources| {
        Some(
            FAMILIES
                .iter()
                .map(|family| {
                    family
                        .digests
                        .iter()
                        .enumerate()
                        .map(|(slot, digest)| {
                            let source = format!("alexscaves:structure/{}_{slot}.nbt", family.name);
                            Template::new(
                                RawTemplate::decode(
                                    &sources.read(&source)?,
                                    digest.as_ref()?,
                                    MAX_TEMPLATE_BYTES,
                                )?,
                                family,
                            )
                        })
                        .collect()
                })
                .collect(),
        )
    })?;
    Some(catalog)
}

pub(super) fn place(region: &mut Region<'_>, context: Context<'_>) -> bool {
    place_exact(region, context).unwrap_or(false)
}

fn place_exact(region: &mut Region<'_>, context: Context<'_>) -> Option<bool> {
    let config: Config = serde_json::from_str(context.config).ok()?;
    if !(-32..=32).contains(&config.sink_by) {
        return None;
    }
    let index = FAMILIES.iter().position(|family| family.matches(&config))?;
    let family = &FAMILIES[index];
    let center = ruin_floor(region, context.origin, context.bottom_y)?;
    let rot = ROTATIONS[usize::try_from(region.next_int(4)?).ok()?];
    let slot = usize::try_from(region.next_int(i32::try_from(family.digests.len()).ok()?)?).ok()?;
    let templates = catalog()?;
    let template = templates.get(index)?.get(slot)?.as_ref()?;
    let [width, _, depth] = rotated_size(template.raw.size, rot);
    let mut min = Pos {
        x: center.x - width / 2,
        z: center.z - depth / 2,
        ..center
    };
    // The base release scans the rotated footprint's low corner separately
    // from its center-floor candidate, then applies the specified sink.
    let mut descent = 0;
    while min.y > context.bottom_y && can_replace(region, min, descent) {
        min.y -= 1;
        descent += 1;
    }
    min.y = min.y.checked_sub(config.sink_by)?;
    let ids = template
        .raw
        .palette
        .iter()
        .map(|state| {
            if state.name == MARKER || state.name == "minecraft:structure_void" {
                Some(None)
            } else {
                state_id(state, rot).map(Some)
            }
        })
        .collect::<Option<Vec<_>>>()?;
    let mut cells = Vec::with_capacity(template.raw.blocks.len());
    for cell in &template.raw.blocks {
        let Some(next) = *ids.get(cell.state)? else {
            continue;
        };
        let [x, y, z] = rotated_cell(cell.pos, template.raw.size, rot);
        let at = Pos {
            x: min.x + x,
            y: min.y + y,
            z: min.z + z,
        };
        cells.push((at, region.read(at)?, next, cell));
    }
    let mut seeds = BTreeMap::new();
    for &target in &template.loot {
        seeds.insert(target, region.next_i64()?);
    }
    let mut placed = false;
    for (at, old, next, cell) in cells {
        if let Some(mut data) = cell.nbt.clone() {
            for key in ["id", "x", "y", "z"] {
                data.remove(key);
            }
            if let Some(&seed) = seeds.get(&cell.pos) {
                data.remove("Items");
                data.insert("LootTable".into(), Value::String(family.loot.to_owned()));
                data.insert("LootTableSeed".into(), Value::Long(seed));
            }
            if let Ok(data) = fastnbt::to_bytes(&data) {
                placed |= region.replace_with_block_entity(at, old, next, &data);
            }
        } else {
            placed |= region.replace(at, old, next);
        }
    }
    Some(placed)
}
