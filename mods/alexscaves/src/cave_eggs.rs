use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{BlockUpdate, CollisionBox},
    block_physics::BlockPhysics,
    content::{self, Content, World, placement},
    effects,
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity, RegisteredJuvenile},
    items, mob_ai, mobs, tags,
};

use crate::{
    CONTENT,
    galena::{Material, register_block, whole_block},
};

const EGGS: &[(&str, &str, u8, u8, bool)] = &[
    (
        "alexscaves:subterranodon_egg",
        "Subterranodon Egg",
        8,
        9,
        true,
    ),
    (
        "alexscaves:vallumraptor_egg",
        "Vallumraptor Egg",
        8,
        9,
        true,
    ),
    (
        "alexscaves:grottoceratops_egg",
        "Grottoceratops Egg",
        8,
        10,
        false,
    ),
    (
        "alexscaves:tremorsaurus_egg",
        "Tremorsaurus Egg",
        10,
        16,
        false,
    ),
    (
        "alexscaves:relicheirus_egg",
        "Relicheirus Egg",
        14,
        16,
        false,
    ),
    ("alexscaves:atlatitan_egg", "Atlatitan Egg", 16, 16, false),
    (
        "alexscaves:tremorzilla_egg",
        "Tremorzilla Egg",
        10,
        16,
        false,
    ),
];

const DINOSAURS: &str = "alexscaves:dinosaurs";
const TREMORZILLA_EGG: &str = "alexscaves:tremorzilla_egg";

static ATLATITAN_JUVENILE: OnceLock<RegisteredJuvenile> = OnceLock::new();
static RELICHEIRUS_JUVENILE: OnceLock<RegisteredJuvenile> = OnceLock::new();

/// The released species override getScale() only while young. Register after the
/// generated adult body declarations, without changing their shared carrier.
pub(crate) fn register_juvenile_geometry(
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let entities = entities::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (kind, scale, slot) in [
        (crate::atlatitan::ID, 0.15, &ATLATITAN_JUVENILE),
        (crate::relicheirus::PREDATOR, 0.25, &RELICHEIRUS_JUVENILE),
    ] {
        slot.set(entities.register_juvenile_geometry(registry, kind, scale)?)
            .map_err(|_| RegistrationError::DuplicateId)?;
    }
    Ok(())
}

fn properties(count: u8, hatch: u8, needs_player: bool, multiple: bool) -> String {
    if multiple {
        format!("eggs={count},hatch={hatch},needs_player={needs_player}")
    } else {
        format!("hatch={hatch},needs_player={needs_player}")
    }
}

pub(crate) fn require_trampling(physics: BlockPhysics) -> Result<(), InterfaceUnavailable> {
    physics.require_step()?;
    physics.require_land()?;
    let actors = entities::require()?;
    actors.require_registry_id()?;
    actors.require_extension(EntitiesExtension::Carriers)?;
    let mobs = mobs::require()?;
    mobs.require_extension(mobs::MobsExtension::Taming)?;
    mobs.require_extension(mobs::MobsExtension::PetsSeats)?;
    mob_ai::require()?;
    tags::require()?;
    Ok(())
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for &(id, label, width, height, multiple) in EGGS {
        let path = id.trim_start_matches("alexscaves:");
        let mut variants = Vec::new();
        let mut shapes = Vec::new();
        let tremorzilla = path == "tremorzilla_egg";
        let template = "minecraft:turtle_egg";
        for count in 1..=if multiple { 4 } else { 1 } {
            let (width, height) = if count > 1 { (14, 7) } else { (width, height) };
            let edge = f64::from(16 - width) / 32.0;
            let shape = CollisionBox {
                min: [edge, 0.0, edge],
                max: [1.0 - edge, f64::from(height) / 16.0, 1.0 - edge],
            };
            for hatch in 0..=2 {
                let suffix = if hatch > 0 && !tremorzilla {
                    "_cracked"
                } else {
                    ""
                };
                let model = if multiple {
                    format!("{path}_{count}{suffix}")
                } else {
                    format!("{path}{suffix}")
                };
                for needs_player in [false, true] {
                    variants.push(
                        whole_block(&model, &format!("{template}[eggs={count},hatch={hatch}]"))
                            .with_properties(properties(count, hatch, needs_player, multiple)),
                    );
                    shapes.push(shape);
                }
            }
        }
        register_block(
            content,
            physics,
            registry,
            (path, label),
            &variants,
            None,
            Material {
                template,
                hardness: if tremorzilla { 2.0 } else { 0.5 },
                blast_resistance: if tremorzilla { 5000.0 } else { 0.5 },
                map_color: Some(if tremorzilla {
                    "color_light_green"
                } else {
                    "terracotta_white"
                }),
                sound_from: "minecraft:iron_block",
                tool_required: false,
            },
        )?;
        content.set_block_entityless(registry, id)?;
        if multiple {
            placement.set(registry, id, crate::native_place, crate::can_replace, false)?;
        }
        for (variant, shape) in variants.iter().zip(shapes) {
            content.set_state_shapes(
                registry,
                &format!("{id}[{}]", variant.properties),
                &[shape],
                &[shape],
                None,
            )?;
        }
        if tremorzilla {
            let bytes = fastnbt::to_bytes(&fastnbt::nbt!({
                "id": "minecraft:paper", "count": 1i32,
                "components": {
                    "minecraft:custom_name": {"text": "Tremorzilla Egg", "color": "green", "italic": 0i8},
                    "minecraft:damage_resistant": {"types": "#minecraft:is_fire"},
                },
            })).map_err(|_| RegistrationError::InvalidDefinition)?;
            items::require_block_defaults()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .set(registry, id, &bytes)?;
        }
    }
    // TremorzillaEggBlock overrides both methods and never tramples. The
    // other logical eggs need their own native events, not the display template.
    let eggs = incubating().collect::<Vec<_>>();
    physics.on_step(registry, &eggs, step_on)?;
    physics.on_land(registry, &eggs, land_on)?;
    Ok(())
}

pub(crate) fn species() -> impl Iterator<Item = &'static str> {
    EGGS.iter().map(|egg| egg.0.trim_end_matches("_egg"))
}

pub(crate) fn incubating() -> impl Iterator<Item = &'static str> {
    // TremorzillaEggBlock.canHatchAt always returns false.
    EGGS.iter()
        .map(|egg| egg.0)
        .filter(|id| *id != TREMORZILLA_EGG)
}

struct Clutch {
    id: &'static str,
    count: u8,
    hatch: u8,
    needs_player: bool,
    multiple: bool,
}

impl Clutch {
    fn state(&self) -> Option<u32> {
        let values = properties(self.count, self.hatch, self.needs_player, self.multiple);
        CONTENT.get()?.state(&format!("{}[{values}]", self.id))
    }
}

fn clutch(state: u32) -> Option<Clutch> {
    let described = CONTENT.get()?.describe_state(state)?;
    let (id, properties) = described.strip_suffix(']')?.split_once('[')?;
    let &(id, _, _, _, multiple) = EGGS.iter().find(|entry| entry.0 == id)?;
    let mut values = properties.split(',');
    let count = if multiple {
        values.next()?.strip_prefix("eggs=")?.parse().ok()?
    } else {
        1
    };
    let hatch = values.next()?.strip_prefix("hatch=")?.parse().ok()?;
    let needs_player = values.next()?.strip_prefix("needs_player=")?.parse().ok()?;
    Some(Clutch {
        id,
        count,
        hatch,
        needs_player,
        multiple,
    })
}

fn eligible_trampler(living: bool, dinosaur: bool, player: bool, mob_griefing: bool) -> bool {
    living && !dinosaur && (player || mob_griefing)
}

fn is_vanilla_zombie(kind: &str) -> bool {
    // Class membership for the ordinary 1.20.1 vanilla Zombie family.
    // Match the logical identity, not a port's unrelated presentation body.
    matches!(
        kind,
        "minecraft:zombie"
            | "minecraft:husk"
            | "minecraft:drowned"
            | "minecraft:zombie_villager"
            | "minecraft:zombified_piglin"
    )
}

fn step_on(world: World<'_>, pos: Pos, state: u32, trampler: Entity<'_>, _: bool) {
    // DinosaurEggBlock does not add a careful-step exclusion.
    trample(world, pos, state, trampler, 100);
}

fn land_on(world: World<'_>, pos: Pos, state: u32, trampler: Entity<'_>, _: f64) {
    if !is_vanilla_zombie(crate::mob_catalog::logical_entity_id(trampler)) {
        trample(world, pos, state, trampler, 3);
    }
    // Host invokes the original native fall damage after this callback.
}

fn remaining_after_trample(egg: &Clutch) -> Option<Clutch> {
    let count = egg.count.checked_sub(1).filter(|&count| count > 0)?;
    Some(Clutch {
        count,
        id: egg.id,
        hatch: egg.hatch,
        needs_player: egg.needs_player,
        multiple: egg.multiple,
    })
}

fn trample(world: World<'_>, pos: Pos, state: u32, trampler: Entity<'_>, chance: i32) {
    let (Some(egg), Ok(mobs), Ok(tags)) = (clutch(state), mobs::require(), tags::require()) else {
        return;
    };
    if egg.id == TREMORZILLA_EGG || world.block_state(pos) != Some(state) {
        return;
    }
    let player = mobs.game_mode(trampler);
    let kind = crate::mob_catalog::logical_entity_id(trampler);
    let living = mobs.health(trampler).is_some();
    let dinosaur = tags.contains("entity_type", DINOSAURS, kind);
    let mob_griefing = living
        && !dinosaur
        && player.is_none()
        && mobs.boolean_gamerule(world, "minecraft:mob_griefing") == Some(true);
    if !eligible_trampler(living, dinosaur, player.is_some(), mob_griefing)
        || world.random_int(chance) != Some(0)
    {
        return;
    }

    let remainder = if let Some(next) = remaining_after_trample(&egg) {
        next.state().map(|state| (state, content::UPDATE_CLIENTS))
    } else {
        CONTENT
            .get()
            .and_then(|content| content.state("minecraft:air"))
            .map(|state| (state, content::UPDATE_ALL))
    };
    let Some((next, flags)) = remainder else {
        return;
    };
    // The real physical block is consumed without drops. A surviving multi
    // clutch keeps its hatch and needs_player fields exactly.
    if !world.compare_transition(
        BlockUpdate {
            position: pos,
            state: next,
            flags,
        },
        state,
        Some(("minecraft:block_destroy", center(pos), None)),
    ) {
        return;
    }
    if player != Some(1) {
        alert_parents(world, pos, egg.id.trim_end_matches("_egg"), trampler);
    }
    sound(world, pos, "minecraft:entity.turtle.egg_break", 0.7);
}

fn alert_parents(world: World<'_>, pos: Pos, species: &str, trampler: Entity<'_>) {
    let (Ok(mobs), Ok(actors), Ok(ai)) = (mobs::require(), entities::require(), mob_ai::require())
    else {
        return;
    };
    let Some(trampler_uuid) = mobs.uuid(trampler) else {
        return;
    };
    let at = [pos.x, pos.y, pos.z].map(f64::from);
    for id in actors.entities_matching(
        world,
        at.map(|n| n - 25.0),
        at.map(|n| n + 26.0),
        trampler.id(),
        0,
    ) {
        actors.with_entity(world, id, |parent| {
            if parent.flags() & ENTITY_ALIVE != 0
                && mobs.kind(parent) == Some(species)
                && mobs.pet_owner(parent) != Some(trampler_uuid)
            {
                ai.set_target(world, parent, Some(trampler.id()));
            }
        });
    }
}

pub(crate) fn select(context: &placement::Context<'_>) -> Option<u32> {
    let default = clutch(context.hit.default_state).filter(|egg| egg.multiple)?;
    if context.hit.replacing_same
        && let Some(mut egg) = clutch(context.hit.existing_state)
        && egg.id == default.id
    {
        egg.count = (egg.count + 1).min(4);
        egg.state()
    } else {
        Some(context.hit.default_state)
    }
}

pub(crate) fn can_replace(context: &placement::Context<'_>) -> bool {
    context.hit.replacing_same
        && !context.hit.sneak
        && clutch(context.hit.existing_state).is_some_and(|egg| egg.multiple && egg.count < 4)
        && clutch(context.hit.default_state).is_some_and(|egg| egg.multiple)
}

pub(crate) fn laid_state(world: World<'_>, kind: &str) -> Option<u32> {
    let &(id, _, _, _, multiple) = EGGS
        .iter()
        .find(|egg| egg.0.trim_end_matches("_egg") == kind)?;
    let count = if multiple {
        1 + world.random_int(3)? as u8
    } else {
        1
    };
    Clutch {
        id,
        count,
        hatch: 0,
        needs_player: false,
        multiple,
    }
    .state()
}

pub(crate) fn habitat(world: World<'_>, base: Pos) -> Option<u32> {
    if world.block_solid(base) != Some(true) {
        return None;
    }
    let state = world.block_state(base)?;
    let description = CONTENT.get()?.describe_state(state)?;
    let id = description.split('[').next()?;
    (!tags::require()
        .ok()?
        .contains("block", "alexscaves:stops_dinosaur_eggs", id))
    .then_some(state)
}

pub(crate) fn center(pos: Pos) -> [f64; 3] {
    [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5)
}

pub(crate) fn sound(world: World<'_>, pos: Pos, id: &str, volume: f32) {
    if let Ok(effects) = effects::require() {
        let pitch = 0.9 + world.random_float().unwrap_or(0.5) * 0.2;
        effects.play_sound(world, center(pos), id, effects::SOUND_BLOCKS, volume, pitch);
    }
}

fn nearest_player(world: World<'_>, pos: Pos) -> Option<(f64, [u8; 16])> {
    let entities = entities::require().ok()?;
    let mobs = mobs::require().ok()?;
    let [x, y, z] = center(pos);
    entities
        .players(world)
        .into_iter()
        .filter_map(|id| {
            entities.with_entity(world, id, |player| {
                if mobs.game_mode(player)? == 3 {
                    return None;
                }
                let [px, py, pz] = player.view()?.position;
                let distance = (px - x).powi(2) + (py - y).powi(2) + (pz - z).powi(2);
                (distance < 225.).then_some((distance, mobs.uuid(player)?))
            })?
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

pub(crate) fn random_tick(world: World<'_>, pos: Pos, state: u32) -> bool {
    let Some(egg) = clutch(state) else {
        return false;
    };
    let Some(base) = habitat(
        world,
        Pos {
            y: pos.y - 1,
            ..pos
        },
    ) else {
        return true;
    };
    let thatch = CONTENT
        .get()
        .and_then(|c| c.state("alexscaves:fern_thatch"));
    if world.random_int(if Some(base) == thatch { 10 } else { 20 }) != Some(0) {
        return true;
    }
    let nearest = nearest_player(world, pos);
    if egg.needs_player && nearest.is_none() {
        return true;
    }
    if egg.hatch < 2 {
        let next = Clutch {
            hatch: egg.hatch + 1,
            ..egg
        };
        if let Some(state_next) = next.state()
            && world.compare_state(pos, state, state_next)
        {
            world.emit_game_event("minecraft:block_destroy", center(pos), None);
            sound(world, pos, "minecraft:entity.turtle.egg_crack", 0.7);
        }
    } else {
        hatch(world, pos, state, &egg, nearest);
    }
    true
}

fn hatch(world: World<'_>, pos: Pos, state: u32, egg: &Clutch, nearest: Option<(f64, [u8; 16])>) {
    let kind = egg.id.trim_end_matches("_egg");
    // Only Vallumraptor uses a peaceful-safe carrier. The engine discards
    // phantoms and ravagers even when persistent, so keep their clutch intact.
    if kind != "alexscaves:vallumraptor"
        && matches!(
            world.difficulty(),
            None | Some(content::Difficulty::Peaceful)
        )
    {
        return;
    }
    let (Some(air), Ok(mobs), Ok(entities)) = (
        CONTENT.get().and_then(|c| c.state("minecraft:air")),
        mobs::require(),
        entities::require(),
    ) else {
        return;
    };
    let juvenile = match kind {
        crate::atlatitan::ID => Some(&ATLATITAN_JUVENILE),
        crate::relicheirus::PREDATOR => Some(&RELICHEIRUS_JUVENILE),
        _ => None,
    };
    let juvenile = match juvenile {
        Some(slot) => match slot.get() {
            Some(token) => Some(*token),
            None => return,
        },
        None => None,
    };
    if !world.compare_transition(
        BlockUpdate {
            position: pos,
            state: air,
            flags: content::UPDATE_ALL,
        },
        state,
        Some(("minecraft:block_destroy", center(pos), None)),
    ) {
        return;
    }
    sound(world, pos, "minecraft:entity.turtle.egg_hatch", 0.7);
    if let Ok(effects) = effects::require() {
        effects.particles_with_options(
            world,
            "minecraft:block",
            center(pos),
            [0.28, 0.2, 0.28],
            0.06,
            12 * u32::from(egg.count),
            effects::ParticleOption::Block(state),
            None,
        );
    }
    let tames = matches!(
        kind,
        "alexscaves:subterranodon" | "alexscaves:vallumraptor" | "alexscaves:tremorsaurus"
    );
    for i in 0..egg.count {
        let at = [
            f64::from(pos.x) + 0.3 + 0.2 * f64::from(i),
            f64::from(pos.y),
            f64::from(pos.z) + 0.3,
        ];
        if let Some(juvenile) = juvenile {
            // Both large species are born at their juvenile size before native publication.
            let _ = entities.spawn_juvenile(world, juvenile, at);
            continue;
        }
        if let Some(id) = mobs.spawn(world, kind, at) {
            entities.with_entity(world, id, |baby| {
                mobs.set_age(baby, -24000);
                mobs.make_persistent(baby);
                if tames
                    && let Some((distance, owner)) = nearest
                    && distance < 100.
                {
                    mobs.update_native_pet(baby, owner, true);
                }
            });
        }
    }
}

pub(crate) fn tremorzilla_states() -> Option<[u32; 6]> {
    let content = CONTENT.get()?;
    let mut states = [0; 6];
    for hatch in 0..3 {
        for (i, needs_player) in [false, true].into_iter().enumerate() {
            states[hatch * 2 + i] = content.state(&format!(
                "alexscaves:tremorzilla_egg[hatch={hatch},needs_player={needs_player}]",
            ))?;
        }
    }
    Some(states)
}

fn hatch_credit_box(pos: Pos) -> ([f64; 3], [f64; 3]) {
    let base = [pos.x, pos.y, pos.z].map(f64::from);
    (base.map(|n| n - 200.), base.map(|n| n + 201.))
}

pub(crate) fn nuclear_hatch(world: World<'_>, source: Entity<'_>, pos: Pos, state: u32) {
    if matches!(
        world.difficulty(),
        None | Some(content::Difficulty::Peaceful)
    ) || !clutch(state).is_some_and(|egg| egg.id == "alexscaves:tremorzilla_egg")
        || world.block_state(pos) != Some(state)
    {
        return;
    }
    let (Ok(mobs), Ok(api)) = (mobs::require(), entities::require()) else {
        return;
    };
    let at = [
        f64::from(pos.x) + 0.3,
        f64::from(pos.y),
        f64::from(pos.z) + 0.3,
    ];
    let Some(child) = mobs.spawn(world, "alexscaves:tremorzilla", at) else {
        return;
    };
    let juvenile = api.with_entity(world, child, |entity| {
        if !mobs.set_age(entity, -24000) {
            return false;
        }
        mobs.make_persistent(entity);
        true
    }) == Some(true);
    if !juvenile || world.break_block_as_entity(source, pos, state, false) != Some(true) {
        api.with_entity(world, child, |entity| entity.discard());
        return;
    }
    sound(world, pos, "minecraft:entity.turtle.egg_hatch", 0.7);
    let (min, max) = hatch_credit_box(pos);
    for id in api.players(world) {
        api.with_entity(world, id, |player| {
            if mobs.game_mode(player) == Some(3) {
                return;
            }
            if player
                .body()
                .is_some_and(|body| (0..3).all(|i| body.max[i] > min[i] && body.min[i] < max[i]))
            {
                mobs.award_advancement(
                    player,
                    "alexscaves:alexscaves/hatch_tremorzilla_egg",
                    "hatch_tremorzilla_egg",
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_step_and_landing_exclusions_use_logical_kind_and_mob_griefing() {
        assert!(eligible_trampler(true, false, true, false));
        assert!(eligible_trampler(true, false, false, true));
        assert!(!eligible_trampler(true, false, false, false));
        assert!(!eligible_trampler(false, false, true, true));
        assert!(!eligible_trampler(true, true, false, true));
        assert!(!eligible_trampler(true, true, true, true));
        for kind in [
            "minecraft:zombie",
            "minecraft:husk",
            "minecraft:drowned",
            "minecraft:zombie_villager",
            "minecraft:zombified_piglin",
        ] {
            assert!(is_vanilla_zombie(kind), "{kind}");
        }
        assert!(!is_vanilla_zombie("minecraft:player"));
        assert!(!is_vanilla_zombie("minecraft:cow"));
        assert!(!is_vanilla_zombie("alexscaves:caniac"));
        let eggs = incubating().collect::<Vec<_>>();
        assert_eq!(eggs.len(), 6);
        assert!(!eggs.contains(&TREMORZILLA_EGG));
    }

    #[test]
    fn trample_consumes_only_one_egg_and_keeps_the_other_clutch_properties()
    -> Result<(), &'static str> {
        let mut clutch = Clutch {
            id: "alexscaves:vallumraptor_egg",
            count: 4,
            hatch: 2,
            needs_player: true,
            multiple: true,
        };
        for count in (1..4).rev() {
            let next = remaining_after_trample(&clutch).ok_or("a paid clutch still has eggs")?;
            assert_eq!(next.id, clutch.id);
            assert_eq!(next.count, count);
            assert_eq!(next.hatch, 2);
            assert!(next.needs_player);
            assert!(next.multiple);
            clutch = next;
        }
        assert!(remaining_after_trample(&clutch).is_none());
        let single = Clutch {
            id: "alexscaves:grottoceratops_egg",
            count: 1,
            hatch: 1,
            needs_player: false,
            multiple: false,
        };
        assert!(remaining_after_trample(&single).is_none());
        Ok(())
    }
}
