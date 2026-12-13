//! BlossomTreesModule runs after fairy rings and fallen logs at the surface.
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    worldgen_features::{Feature, Placement, Region, Source, Step},
};

use super::{Family, HOST, Host, Random, Terrain, plan};
use crate::world_generation::{self, Biomes, JavaRandom};

const TAG: u64 = 0x626c_6f73_7300_0000;
const STEP: Step = Step::TopLayerModification;

pub(super) struct Blossom {
    tree: usize,
    id: String,
    dimension: String,
    biomes: Biomes,
    rarity: i32,
    preceding: i64,
}

pub(super) fn load(trees: &[Family]) -> Vec<Blossom> {
    let config = world_generation::read("blossom-trees.json");
    let previous = ["fairy-rings.json", "fallen-logs.json"].map(|file| {
        let module = world_generation::read(file);
        if module["enabled"] == false {
            Vec::new()
        } else {
            world_generation::dimensions(&module["dimensions"], "minecraft:overworld")
        }
    });
    let mut features: Vec<Blossom> = Vec::new();
    for (tree, family) in trees.iter().enumerate() {
        let Some(color) = family.path.strip_suffix("_blossom") else {
            continue;
        };
        let (rarity, tag) = match color {
            "blue" => (200, "#c:is_snowy"),
            "lavender" => (100, "#c:is_swamp"),
            "orange" => (100, "#minecraft:is_savanna"),
            "yellow" => (200, "#c:is_plains"),
            "red" => (30, "#minecraft:is_badlands"),
            _ => continue,
        };
        let cfg = &config[color];
        let rarity = cfg["rarity"]
            .as_i64()
            .and_then(|v| i32::try_from(v).ok())
            .unwrap_or(rarity);
        if rarity <= 0 || cfg["enabled"] == false {
            continue;
        }
        for (index, dimension) in
            world_generation::dimensions(&cfg["dimensions"], "minecraft:overworld")
                .into_iter()
                .enumerate()
        {
            let Some(biomes) = Biomes::load(&cfg["biomeConfig"], &[tag], false) else {
                continue;
            };
            // Zeta uses object identity to break weight ties. Keep release
            // registration order stable across processes and chunk replays.
            let preceding = previous
                .iter()
                .filter(|dims| dims.contains(&dimension))
                .count()
                + features.iter().filter(|f| f.dimension == dimension).count();
            features.push(Blossom {
                tree,
                id: world_generation::feature_id(&format!("quark:{}", family.path), index),
                dimension,
                biomes,
                rarity,
                preceding: preceding as i64,
            });
        }
    }
    features
}

pub(super) fn register(host: &Host, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for (index, flower) in host.natural.iter().enumerate() {
        host.features.register(
            reg,
            &Feature {
                id: &flower.id,
                dimensions: &[&flower.dimension],
                biomes: &[],
                tag: TAG + index as u64,
                order: 2,
                radius: 14,
                step: STEP,
                column_biome: false,
                below_base_surface: false,
            },
            world_generation::sources,
            world_generation::generate,
        )?;
    }
    Ok(())
}

fn lookup(tag: u64) -> Option<&'static Blossom> {
    HOST.get()?
        .natural
        .get(usize::try_from(tag.checked_sub(TAG)?).ok()?)
}

pub(crate) fn handles(tag: u64) -> bool {
    lookup(tag).is_some()
}

fn candidate(src: Source, blossom: &Blossom) -> Option<(Pos, JavaRandom)> {
    let mut rng = world_generation::decoration_random(src, STEP, blossom.preceding);
    let pos = Pos {
        x: src.chunk_x * 16 + rng.next_int(16),
        y: src.bottom_y,
        z: src.chunk_z * 16 + rng.next_int(16),
    };
    (rng.next_int(blossom.rarity) == 0).then_some((pos, rng))
}

pub(crate) fn source(src: Source) -> Option<Pos> {
    Some(candidate(src, lookup(src.tag)?)?.0)
}

fn origin(
    region: &Region<'_>,
    placement: Placement,
    tree: &Family,
    terrain: &Terrain,
) -> Option<Pos> {
    let anchor = placement.anchor;
    let y = region.motion_blocking_height(anchor.x, anchor.z)?;
    let mut pos = Pos { y, ..anchor };
    if (placement.chunk_x, placement.chunk_z)
        != (placement.source.chunk_x, placement.source.chunk_z)
    {
        // The source chunk can already contain this tree. Locate its foot
        // before replaying the crossing branches in the fresh center chunk.
        let states = tree.states()?;
        for _ in 0..=28 {
            let below = pos.offset(0, -1, 0);
            let id = region.read(below)?;
            if !states.log.contains(&id) && !states.leaves.iter().any(|pair| pair.contains(&id)) {
                break;
            }
            pos = below;
        }
    }
    let at = region.read(pos)?;
    let state = terrain.sampling.terrain_state(at)?;
    (state.replaceable
        || terrain.replaceable.contains(&state.default_state)
        || tree.states()?.log.contains(&at))
    .then_some(pos)
}

pub(crate) fn generate(region: &mut Region<'_>, placement: Placement) {
    let src = placement.source;
    let Some(host) = HOST.get() else { return };
    let Some(blossom) = lookup(src.tag) else {
        return;
    };
    let tree = &host.trees[blossom.tree];
    let Some(terrain) = Terrain::get(host) else {
        return;
    };
    let Some(root) = origin(region, placement, tree, terrain) else {
        return;
    };
    let Some(biome) = region.noise_biome_at(root) else {
        return;
    };
    if !blossom.biomes.matches(host.tags, &biome) {
        return;
    }
    let Some((_, rng)) = candidate(src, blossom) else {
        return;
    };
    let Some(changes) = plan::tree(
        tree,
        terrain,
        root,
        (src.bottom_y, src.top_y),
        |p| region.read(p),
        &mut Random::Decoration(rng),
    ) else {
        return;
    };
    for change in changes {
        let pos = change.position;
        if pos.x >> 4 == placement.chunk_x
            && pos.z >> 4 == placement.chunk_z
            && let Some(old) = region.read(pos)
        {
            region.replace(pos, old, change.state);
        }
    }
}
