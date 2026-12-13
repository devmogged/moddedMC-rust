//! Quark's LootrIntegration pairs each material with two private containers.
//! Lootr owns the destinations so conversion, claims and saves use a single owner.
use crate::variants::Variant;
use moddedmc_api::{
    effects::{ParticleOption, SOUND_BLOCKS},
    interaction::{BlockUseResult, UseBlock},
};
use std::sync::OnceLock;

const CHESTS: &[(&str, &str, &str, &str)] = include!("quark_chests.rs.in");

// Registration order is independent of Quark. Use the same default-on module
// flags it uses for variant_chests, including the three optional wood families.
fn enabled(file: &str) -> bool {
    moddedmc_api::data_dir()
        .parent()
        .and_then(|dir| std::fs::read(dir.join("quark").join(file)).ok())
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|config| config.get("enabled")?.as_bool())
        .unwrap_or(true)
}

pub(super) fn variants() -> &'static [Variant] {
    static ENABLED: OnceLock<Vec<Variant>> = OnceLock::new();
    ENABLED.get_or_init(|| {
        if moddedmc_api::resources::require()
            .ok()
            .and_then(|api| api.packaged_mod_present("quark"))
            != Some(true)
            || !enabled("variant-chests.json")
        {
            return Vec::new();
        }
        let ancient = enabled("ancient-wood.json");
        let azalea = enabled("azalea-wood.json");
        let blossom = enabled("blossom-trees.json");
        CHESTS
            .iter()
            .filter_map(|&(name, source, id, title)| {
                match name {
                    "ancient" if !ancient => return None,
                    "azalea" if !azalea => return None,
                    "blossom" if !blossom => return None,
                    _ => {}
                }
                let (physical, entity) = if source.starts_with("quark:trapped_") {
                    (
                        "minecraft:trapped_chest",
                        "quark:lootr_variant_trapped_chest",
                    )
                } else {
                    ("minecraft:chest", "quark:lootr_variant_chest")
                };
                Some(Variant {
                    id,
                    source,
                    title,
                    physical,
                    entity,
                })
            })
            .collect()
    })
}

pub(super) fn material(variant: Variant) -> Option<&'static str> {
    match variant
        .source
        .strip_prefix("quark:")?
        .trim_start_matches("trapped_")
    {
        "prismarine_chest" => Some("minecraft:prismarine"),
        "purpur_chest" => Some("minecraft:purpur_block"),
        "nether_brick_chest" => Some("minecraft:nether_bricks"),
        _ => None,
    }
}

/// LootrVariantChestBlock.Item replaces the shell in Creative without giving
/// the same private inventory a new identity.
pub(super) fn reskin(
    runtime: crate::Runtime,
    context: &UseBlock<'_>,
    kind: Variant,
) -> Option<BlockUseResult> {
    if variants().is_empty() {
        return None;
    }
    #[derive(serde::Deserialize)]
    struct Held {
        id: String,
    }
    let held: Held = fastnbt::from_bytes(&context.stack.read()?).ok()?;
    let target = variants()
        .iter()
        .find(|v| v.id == held.id && v.id != kind.id)?;
    let family = if target.trapped() {
        "lootr:trapped_chests"
    } else {
        "lootr:chests"
    };
    let api = runtime.api;
    if !api.tags.contains("block", family, kind.id) {
        return None;
    }
    let world = context.world;
    let pos = context.position;
    let replace = || {
        let destination = crate::variants::matching_state(api.content, context.state, *target)?;
        let snapshot = world.entity_snapshot(pos)?;
        if snapshot.state != context.state {
            return None;
        }
        let mut data: std::collections::HashMap<String, fastnbt::Value> =
            fastnbt::from_bytes(&snapshot.nbt).ok()?;
        data.insert("id".into(), fastnbt::Value::String(target.entity.into()));
        let bytes = fastnbt::to_bytes(&data).ok()?;
        world
            .compare_replace_entity(pos, &snapshot, destination, Some(&bytes))
            .then_some(())
    };
    if replace().is_none() {
        return Some(BlockUseResult::Fail);
    }
    let center = [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5);
    api.effects
        .play_block_break_sound(world, center, context.state, SOUND_BLOCKS, 1.0, 0.8);
    api.effects.particles_with_options(
        world,
        "minecraft:block",
        center,
        [0.25; 3],
        0.1,
        64,
        ParticleOption::Block(context.state),
        None,
    );
    Some(BlockUseResult::Success)
}
