//! Exercise a datapack biome added to the existing multi-noise source.
use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry, content,
    worldgen_biomes::{self, BiomeQuery, ClimateSampler, Selector, SurfaceQuery, SurfaceRule},
};
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

const FIXTURE_BIOME: &str = "abi_biomes:marker";
const ALTERNATE_BIOME: &str = "abi_biomes:alternate";
static SEED_REPORTED: AtomicBool = AtomicBool::new(false);
static ACTIVE_SELECTORS: AtomicUsize = AtomicUsize::new(0);
static OVERLAP_REPORTED: AtomicBool = AtomicBool::new(false);
const DIMS: &[&str] = &["abi_biomes:target"];

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        worldgen_biomes::require()?;
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let biomes =
            worldgen_biomes::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        // Register in reverse lexical order: a later valid selector must not
        // preempt the intended winner, and an invalid candidate must fall through.
        for (id, tag, biome) in [
            ("abi_biomes:z_alternate", 2, ALTERNATE_BIOME),
            ("abi_biomes:select", 1, FIXTURE_BIOME),
            ("abi_biomes:invalid", 0, FIXTURE_BIOME),
        ] {
            biomes.register_selector(
                registry,
                &Selector {
                    id,
                    dimensions: DIMS,
                    candidates: &[biome],
                    tag,
                },
                select,
            )?;
        }
        for (id, tag) in [
            ("abi_biomes:z_iron", 2),
            ("abi_biomes:b_gold", 1),
            ("abi_biomes:a_skip", 0),
        ] {
            biomes.register_surface(
                registry,
                &SurfaceRule {
                    id,
                    dimensions: DIMS,
                    biomes: &[FIXTURE_BIOME],
                    tag,
                },
                surface,
            )?;
        }
        Ok(())
    }
}

// The observation is deliberately independent of the selection result. No
// barrier, sleep, RNG draw, or terrain decision depends on timing.
struct ActiveSelector;

impl ActiveSelector {
    fn enter() -> Self {
        let previous = ACTIVE_SELECTORS.fetch_add(1, Ordering::AcqRel);
        let guard = Self;
        if previous != 0 && !OVERLAP_REPORTED.swap(true, Ordering::AcqRel) {
            eprintln!("native biome fixture: concurrent selector callbacks observed");
        }
        guard
    }
}

impl Drop for ActiveSelector {
    fn drop(&mut self) {
        ACTIVE_SELECTORS.fetch_sub(1, Ordering::AcqRel);
    }
}

fn select(sampler: &mut ClimateSampler<'_>, query: BiomeQuery<'_>) -> Option<u32> {
    if query.tag == 0 {
        return Some(1); // A candidate outside this selector's list must fall through.
    }
    if !(4..16).contains(&query.quart.x) || query.quart.y >= 0 {
        return None;
    }
    assert_eq!(query.dimension, DIMS[0]);
    assert!(!query.original_biome.is_empty());
    assert_ne!(query.original_biome, FIXTURE_BIOME);
    assert_ne!(query.original_biome, ALTERNATE_BIOME);
    if query.tag == 1 && !SEED_REPORTED.swap(true, Ordering::AcqRel) {
        eprintln!("native biome fixture: observed seed={}", query.seed);
    }
    if query.seed & 1 == 0 {
        return None;
    }
    // Only observe the fresh parallel target batch, at z=256..319 blocks.
    // Climate sampling below directly queries the noise router, not this callback.
    let _active =
        (query.tag == 1 && (64..80).contains(&query.quart.z)).then(ActiveSelector::enter);
    assert_eq!(sampler.sample(query.quart), Some(query.climate));
    assert!(
        sampler
            .sample(Pos {
                x: 17,
                ..query.quart
            })
            .is_some()
    );
    assert!(
        sampler
            .sample(Pos {
                x: i32::MAX,
                ..query.quart
            })
            .is_none()
    );
    Some(0)
}

fn surface(query: SurfaceQuery<'_>) -> Option<u32> {
    static GOLD: OnceLock<u32> = OnceLock::new();
    static IRON: OnceLock<u32> = OnceLock::new();
    if query.biome != FIXTURE_BIOME || query.tag == 0 {
        return None;
    }
    let (cell, block) = match query.tag {
        1 => (&GOLD, "minecraft:gold_block"),
        2 => (&IRON, "minecraft:iron_block"),
        _ => return None,
    };
    Some(*cell.get_or_init(|| content::require().unwrap().state(block).unwrap()))
}

moddedmc_api::export_mod!(Fixture, id = "abi_biomes");
