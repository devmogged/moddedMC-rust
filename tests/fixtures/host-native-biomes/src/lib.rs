//! Exercise a datapack biome added to the existing multi-noise source.
use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry, content,
    worldgen_biomes::{self, BiomeQuery, ClimateSampler, Selector, SurfaceQuery, SurfaceRule},
};
use std::sync::OnceLock;

const FIXTURE_BIOME: &str = "abi_biomes:marker";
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
        for (id, tag) in [("abi_biomes:invalid", 0), ("abi_biomes:select", 1)] {
            biomes.register_selector(
                registry,
                &Selector {
                    id,
                    dimensions: DIMS,
                    candidates: &[FIXTURE_BIOME],
                    tag,
                },
                select,
            )?;
        }
        biomes.register_surface(
            registry,
            &SurfaceRule {
                id: "abi_biomes:surface",
                dimensions: DIMS,
                biomes: &[FIXTURE_BIOME],
                tag: 0,
            },
            surface,
        )
    }
}

fn select(sampler: &mut ClimateSampler<'_>, query: BiomeQuery<'_>) -> Option<u32> {
    if query.tag == 0 {
        return Some(1); // A candidate outside this selector's list must fall through.
    }
    if !(4..16).contains(&query.quart.x) || query.quart.y >= 0 || query.seed & 1 == 0 {
        return None;
    }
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
    if query.biome != FIXTURE_BIOME {
        return None;
    }
    Some(*GOLD.get_or_init(|| {
        content::require()
            .unwrap()
            .state("minecraft:gold_block")
            .unwrap()
    }))
}

moddedmc_api::export_mod!(Fixture, id = "abi_biomes");
