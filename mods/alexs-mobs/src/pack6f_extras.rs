//! Additional items from Alex's Mobs 1.22.9.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World},
    effects,
    entities::Entity,
    equipment,
    interaction::{UseItem, UseResult},
    items::{self, Item},
    mobs, world_points,
};

pub const GLOVE: &str = "alexsmobs:falconry_glove";
pub const WORM: &str = "alexsmobs:mysterious_worm";
pub const ENDOLOCATOR: &str = "alexsmobs:endolocator";
pub(super) const CARVER: &str = "alexsmobs:dimensional_carver";
pub(super) const SHATTERED: &str = "alexsmobs:shattered_dimensional_carver";
const SHIELD: &str = "alexsmobs:shield_of_the_deep";

fn shield_defaults() -> Result<Vec<u8>, RegistrationError> {
    let mut components: super::MobNbt = durable(400, "uncommon").into_iter().collect();
    components.insert(
        "minecraft:repairable".into(),
        Value::Compound(super::MobNbt::from([(
            "items".into(),
            Value::String("#alexsmobs:serrated_shark_tooth_repair".into()),
        )])),
    );
    fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), Value::String("minecraft:shield".into())),
        ("components".into(), Value::Compound(components)),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let equipment = equipment::require()?;
    world_points::require()?.require_loaded_block_matching()?;
    moddedmc_api::worldgen_lookup::require_structures()?;
    equipment.require_blocking_hurt()?;
    equipment.require_blocking_use_duration()?;
    effects::require()?.require_effect_flags()?;
    Ok(())
}

fn shield_bleeds(distance_squared: f64, already_bleeding: bool) -> bool {
    distance_squared <= 16. && !already_bleeding
}

fn shield_air(air: i32) -> i32 {
    air.saturating_add(150).min(300)
}

// ServerEvents.java:740?757. The native hurt hook identifies the active hand
// and applies extra wear through the same durability path as normal blocking.
fn shield_hurt(
    _: World<'_>,
    _: &str,
    defender: Entity<'_>,
    attacker: Option<Entity<'_>>,
    _: bool,
    _: &str,
    _: f32,
) -> i32 {
    let (Some(attacker), Ok(mobs), Ok(effects)) = (attacker, mobs::require(), effects::require())
    else {
        return 0;
    };
    if mobs.health(attacker).is_none() {
        return 0;
    }
    let bleed = attacker.view().zip(defender.view()).is_some_and(|(a, d)| {
        let distance_squared = a
            .position
            .into_iter()
            .zip(d.position)
            .map(|(a, d)| (a - d).powi(2))
            .sum();
        shield_bleeds(
            distance_squared,
            effects.has_effect(attacker, super::frilled_shark::BLEED) != Some(false),
        ) && attacker.add_effect(super::frilled_shark::BLEED, 60, 2, false, true)
    });
    let air = defender.water_contact().is_some_and(|(body, _, _)| body)
        && defender
            .air_supply()
            .is_some_and(|air| defender.set_air_supply(shield_air(air)));
    i32::from(bleed || air)
}

fn register_shield(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: SHIELD,
                display_name: "Shield Of The Deep",
                carrier: "minecraft:shield",
                model: "minecraft:item/shield",
            },
            &shield_defaults()?,
        )?;
    let equipment = equipment::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    equipment.blocking_use_duration(reg, SHIELD, 72000)?;
    equipment.on_blocking_hurt(reg, SHIELD, shield_hurt)
}

fn durable(max: i32, rarity: &str) -> [(String, Value); 4] {
    [
        ("minecraft:max_stack_size".into(), Value::Int(1)),
        ("minecraft:max_damage".into(), Value::Int(max)),
        ("minecraft:damage".into(), Value::Int(0)),
        ("minecraft:rarity".into(), Value::String(rarity.into())),
    ]
}

fn register_carvers(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    for (id, display_name, max, rarity) in [
        (CARVER, "Dimensional Carver", 20, "epic"),
        (SHATTERED, "Shattered Dimensional Carver", 4, "rare"),
    ] {
        items::require_defaults().map_err(missing)?.add_item(
            reg,
            &Item {
                id,
                display_name,
                carrier: "minecraft:paper",
                model: "minecraft:item/ender_eye",
            },
            &defaults(durable(max, rarity))?,
        )?;
    }
    let items = items::require().map_err(missing)?;
    let hide = items.require_hide_from_creative().is_ok();
    for index in 0..=10 {
        // Render-only pieces keep their models and registration but are not
        // ordinary Creative items on hosts with explicit catalog exclusion.
        let id = format!("alexsmobs:dimensional_carver_shard_{index}");
        items.add_item(
            reg,
            &Item {
                id: &id,
                display_name: "Dimensional Carver Shard",
                carrier: "minecraft:paper",
                model: "minecraft:item/amethyst_shard",
            },
        )?;
        if hide {
            items.hide_from_creative(reg, &id)?;
        }
    }
    Ok(())
}

fn defaults(
    components: impl IntoIterator<Item = (String, Value)>,
) -> Result<Vec<u8>, RegistrationError> {
    fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        (
            "components".into(),
            Value::Compound(components.into_iter().collect()),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    super::enderiophage_rocket::register(reg)?;
    register_carvers(reg)?;
    register_shield(reg)?;
    let missing = |_| RegistrationError::InvalidDefinition;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: GLOVE,
            display_name: "Falconry Glove",
            carrier: "minecraft:paper",
            model: "minecraft:item/leather",
        },
        &defaults([("minecraft:max_stack_size".into(), Value::Int(1))])?,
    )?;
    // The original hand/inventory models still need their separate renderer.
    let items = items::require().map_err(missing)?;
    let hide = items.require_hide_from_creative().is_ok();
    for id in [
        "alexsmobs:falconry_glove_inventory",
        "alexsmobs:falconry_glove_hand",
    ] {
        items.add_item(
            reg,
            &Item {
                id,
                display_name: "This is not a Falconry Glove",
                carrier: "minecraft:paper",
                model: "minecraft:item/leather",
            },
        )?;
        if hide {
            items.hide_from_creative(reg, id)?;
        }
    }
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: WORM,
            display_name: "Mysterious Worm",
            carrier: "minecraft:paper",
            model: "minecraft:item/fermented_spider_eye",
        },
        &defaults([("minecraft:rarity".into(), Value::String("rare".into()))])?,
    )?;
    moddedmc_api::stacks::require_ground_entities()
        .map_err(missing)?
        .on_item_tick(
            reg,
            WORM,
            super::void_worm::SUMMON_BELOW_Y,
            super::void_worm::summon_from_item,
        )?;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: ENDOLOCATOR,
            display_name: "Endolocator",
            carrier: "minecraft:paper",
            model: "minecraft:item/ender_eye",
        },
        &defaults([
            ("minecraft:max_stack_size".into(), Value::Int(1)),
            ("minecraft:max_damage".into(), Value::Int(25)),
            ("minecraft:damage".into(), Value::Int(0)),
        ])?,
    )?;
    Ok(())
}

// AMPointOfInterestRegistry includes all four facings, with and without eyes.
// The host indexes vanilla POIs only, so query loaded block palettes instead.
fn nearest_frame(world: World<'_>, origin: Pos) -> Option<Option<Pos>> {
    let points = world_points::require().ok()?;
    let content = content::require().ok()?;
    let mut states = Vec::with_capacity(8);
    for facing in ["north", "east", "south", "west"] {
        for eye in [false, true] {
            states.push(content.state(&format!(
                "minecraft:end_portal_frame[facing={facing},eye={eye}]"
            ))?);
        }
    }
    search_frames(origin, |mut center, radius| {
        // Keep edge queries inside the host coordinate limit. Moving the
        // center inward still covers every legal cell in the original tile.
        center.x = center.x.clamp(-30_000_000, 30_000_000);
        center.z = center.z.clamp(-30_000_000, 30_000_000);
        points.match_loaded_blocks(world, center, radius, &states, 4096)
    })
}

fn frame_offsets(axis: &[i32]) -> impl Iterator<Item = (i32, i32, i32)> {
    axis.iter().flat_map(move |&x| {
        axis.iter()
            .flat_map(move |&y| axis.iter().map(move |&z| (x, y, z)))
    })
}

// Relative to the nearest centre on this body-centred cubic grid, each
// coordinate has magnitude <= 28 (axial neighbours are 56 away) and their
// sum of magnitudes is <= 42 (compare the diagonal neighbour at +/-28 on
// each axis). The farthest corner is (28, 14, 0), inside radius 32.
fn search_frames(
    origin: Pos,
    mut query: impl FnMut(Pos, u32) -> Option<Vec<world_points::LoadedBlockMatch>>,
) -> Option<Option<Pos>> {
    static CENTERS: std::sync::LazyLock<Vec<(i32, i32, i32)>> = std::sync::LazyLock::new(|| {
        let mut centers = frame_offsets(&[0, -56, 56, -112, 112])
            .chain(frame_offsets(&[-28, 28, -84, 84, -140, 140]))
            .collect::<Vec<_>>();
        centers.sort_unstable_by_key(|&(x, y, z)| x * x + y * y + z * z);
        centers
    });
    let mut best = None;
    let mut limit = 128 * 128;
    // ItemEcholocator keeps the first equally close POI. ChunkPos.rangeClosed
    // advances X before Z, then PoiManager visits sections from bottom to top.
    let section = |p: Pos| (p.z >> 4, p.x >> 4, p.y >> 4);
    let mut scan = |center, radius, limit: &mut i32| {
        for hit in query(center, radius)? {
            let p = hit.pos;
            let distance =
                (p.x - origin.x).pow(2) + (p.y - origin.y).pow(2) + (p.z - origin.z).pow(2);
            if distance < *limit
                || (distance == *limit && best.is_none_or(|q| section(p) < section(q)))
            {
                best = Some(p);
                *limit = distance;
            }
        }
        Some(())
    };
    for &(x, y, z) in CENTERS.iter() {
        // No further sphere can contain a frame as close as the current best.
        if f64::from(x * x + y * y + z * z) > (f64::from(limit).sqrt() + 32.).powi(2) {
            break;
        }
        let center = origin.offset(x, y, z);
        if scan(center, 32, &mut limit).is_some() {
            if center == origin && limit <= 32 * 32 {
                break;
            }
        } else {
            // Dense builds can exceed 4096 matches. Cover the cell with
            // ten-block cubes, skipping those too far away. Radius 9 covers
            // each cube and contains at most 3071 blocks.
            let near = |v: i32| (v.abs() - 5).max(0).pow(2);
            for (dx, dy, dz) in frame_offsets(&[-5, 5, -15, 15, -25, 25]) {
                if dx.abs() + dy.abs() + dz.abs() <= 42 + 3 * 5
                    && near(x + dx) + near(y + dy) + near(z + dz) <= limit
                {
                    scan(center.offset(dx, dy, dz), 9, &mut limit)?;
                }
            }
        }
    }
    Some(best)
}

pub fn use_endolocator(ctx: &mut UseItem<'_>) -> UseResult {
    ctx.cooldown(5);
    let Some(view) = ctx.player.and_then(|player| player.view()) else {
        return UseResult::Fail;
    };
    let origin = Pos::from_coords(view.position);
    let Some(frame) = nearest_frame(ctx.world, origin) else {
        return UseResult::Fail;
    };
    let Some(target) = frame.or_else(|| stronghold(ctx.world, origin)) else {
        return UseResult::Success;
    };
    let Some(before) = ctx.stack.read() else {
        return UseResult::Fail;
    };
    super::cachalot_echo::launch_locator_echo(ctx, target, &before)
}

fn stronghold(world: World<'_>, origin: Pos) -> Option<Pos> {
    use moddedmc_api::worldgen_lookup::{self, Lookup};
    let structures = worldgen_lookup::require_structures().ok()?;
    let cx = origin.x.div_euclid(16);
    let cz = origin.z.div_euclid(16);
    let mut candidates = Vec::new();
    let target = "minecraft:stronghold";
    for (placement, spacing) in structures.placements(world, target).unwrap_or_default() {
        if spacing != 0 {
            continue;
        }
        if let Lookup::Found(chunks) = structures.ring_chunks(world, placement) {
            for chunk in chunks {
                let dx = i64::from(chunk.x) - i64::from(cx);
                let dz = i64::from(chunk.z) - i64::from(cz);
                if dx.abs() <= 100 && dz.abs() <= 100 {
                    candidates.push((dx * dx + dz * dz, placement, chunk));
                }
            }
        }
    }
    candidates.sort_by_key(|c| c.0);
    for (_, placement, chunk) in candidates {
        match structures.structure_start(world, placement, target, chunk.x, chunk.z) {
            Lookup::Found(pos) => return Some(pos),
            Lookup::Pending => break,
            _ => {}
        }
    }
    None
}

#[test]
fn endolocator_ranks_frames_in_three_dimensions_inside_the_release_sphere() {
    let origin = Pos {
        x: -17,
        y: 65,
        z: -2,
    };
    let edge = origin.offset(0, 128, 0);
    let outside = origin.offset(1, 128, 0);
    let corner = origin.offset(-92, 18, 55);
    let find = |frames: &[Pos], dense: bool| {
        search_frames(origin, |mut center, radius| {
            // Keep edge queries inside the host coordinate limit. Moving the
            // center inward still covers every legal cell in the original tile.
            center.x = center.x.clamp(-30_000_000, 30_000_000);
            center.z = center.z.clamp(-30_000_000, 30_000_000);
            if dense && radius == 32 {
                return None;
            }
            Some(
                frames
                    .iter()
                    .copied()
                    .filter(|p| {
                        (p.x - center.x).pow(2) + (p.y - center.y).pow(2) + (p.z - center.z).pow(2)
                            <= (radius as i32).pow(2)
                    })
                    .map(|pos| world_points::LoadedBlockMatch { pos, state: 0 })
                    .collect(),
            )
        })
    };
    assert_eq!(find(&[outside], false), Some(None));
    assert_eq!(find(&[outside, edge], false), Some(Some(edge)));
    assert_eq!(find(&[edge, corner], false), Some(Some(corner)));
    assert_eq!(find(&[corner, edge], true), Some(Some(corner)));
    // A furthest grid corner and a tie across two different chunk rows.
    let vertex = origin.offset(84, 14, 0);
    let south = origin.offset(0, 0, 40);
    let west = origin.offset(-40, 0, 0);
    for dense in [false, true] {
        assert_eq!(find(&[vertex], dense), Some(Some(vertex)));
        assert_eq!(find(&[south, west], dense), Some(Some(west)));
    }
    assert_eq!(search_frames(origin, |_, _| None), None);
}
