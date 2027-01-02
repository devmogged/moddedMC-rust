//! Alex's Mobs 1.22.9: savanna and desert species.
mod advancements;
mod aerial;
mod alligator_snapping_turtle;
mod anaconda_digestion;
mod anaconda_water;
mod anteater;
mod anthill;
mod anthill_workers;
mod anthill_worldgen;
mod bald_eagle;
mod banana_slug;
mod bison;
mod blobfish;
mod blue_jay;
mod bone_serpent;
mod brewing;
mod bunfungus;
mod cachalot_echo;
mod cachalot_whale;
mod caiman;
mod capsid_recipes;
mod carver;
mod catfish;
mod centipede;
mod comb_jelly;
mod config;
mod cosmaw;
mod cosmic_cod;
mod crocodile;
mod crow;
mod desert;
mod devils_hole_pupfish;
mod dispenser;
mod dropbear;
mod dropped_food;
mod eggs;
mod enderiophage;
mod enderiophage_rocket;
mod equipment;
mod farseer;
mod fart;
mod feeder;
mod fish_bucket;
mod flutter;
mod flying_fish;
mod food;
mod frilled_shark;
mod froststalker;
mod gelada_monkey;
mod ghostly_pickaxe;
mod giant_squid;
mod grizzly;
mod grizzly_hive;
mod gust;
mod guster;
mod hemolymph;
mod ice_shard;
mod insects;
mod jerboa;
mod laviathan;
mod mammal_rigs;
mod maned_wolf;
mod mantis_shrimp;
mod manual_bucket;
mod marine_rigs;
mod mimic_octopus;
mod mimicube;
mod mob_type;
mod moose;
mod mud_ball;
mod mudskipper;
mod mungus;
mod murmur;
mod pack2;
mod pack2_items;
mod pack3;
mod pack3_capuchin;
mod pack3_capuchin_combat;
mod pack3_caravan;
mod pack3_defense;
mod pack3_elephant;
mod pack3_emu;
mod pack3_forage;
mod pack3_looker;
mod pack3_peel;
mod pack3_pouch;
mod pack5;
mod pack6_food;
mod pack6_ingredients;
mod pack6_patterns;
mod pack6_weapons;
mod pack6a;
mod pack6a_combat;
mod pack6f_blocks;
mod pack6f_extras;
mod pack6h_lasso;
mod pack6h_pollen;
mod pack6j_blocks;
mod pack6j_items;
mod pack6k_items;
mod pack6m_blocks;
mod pack6n_discs;
mod pack6n_items;
mod pack6n_table;
mod platypus;
mod potoo;
mod primate_rigs;
mod pupfish_colony;
mod raccoon;
mod rain_frog;
mod rainbow_glass;
mod release_book;
mod release_diets;
mod release_eggs;
mod release_goals;
mod release_motion;
mod rhinoceros;
mod rocky_roller;
mod sculk_boomer;
mod sea_bear;
mod seagull;
mod seal;
mod semi_aquatic;
mod shoebill;
mod skelewag;
mod skreecher;
mod skunk;
mod skunk_spray;
mod snow_leopard;
mod soul_vulture;
mod special_recipes;
mod spectre;
mod squid_grapple;
mod straddleboard;
mod straddler;
mod straddlite;
mod stradpole;
mod sugar_glider;
mod sunbird;
mod tasmanian_devil;
mod tendon_whip;
mod terrapin;
mod tiger;
mod toucan;
mod trade_spawns;
mod transmutation;
mod triops;
mod tusklin;
mod underminer;
mod vanilla_predators;
mod void_portal;
mod void_worm;
mod wander;
mod warped_mosco;
mod worm_parts;
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    commands::{self, Argument, Node},
    content::{self, BlockUpdate, World, WorldExtension},
    entities::{self, EntitiesExtension, Entity},
    items::{self, Item},
    mob_ai::{self, Goal, MobAiExtension, goal_control, goal_phase},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};
use std::sync::atomic::{AtomicU64, Ordering};

const GAZELLE: &str = "alexsmobs:gazelle";
const PANIC: u64 = 1;
const RUNNING: u64 = 2;
const PANIC_DESTINATION: &str = "alexsmobs:gazelle_panic_destination";
const WALK: f64 = 0.25;
const RUN: f64 = 0.475_f32 as f64;
static RANDOM: AtomicU64 = AtomicU64::new(0x92ed_72da_d3bf_6941);

fn replace_block(world: World<'_>, position: Pos, expected: u32, state: u32) -> bool {
    world.compare_transition(
        BlockUpdate {
            position,
            state,
            flags: content::UPDATE_ALL,
        },
        expected,
        None,
    )
}

fn dimension_environment(world: World<'_>) -> Option<entities::DimensionDestination> {
    entities::require_dimension_destinations()
        .ok()?
        .destination(world.dimension_id()?)
}

fn raining_on(world: World<'_>, entity: Entity<'_>, position: [f64; 3]) -> bool {
    let [x, y, z] = position.map(|coordinate| coordinate.floor() as i32);
    let feet = Pos { x, y, z };
    world.raining_at(feet) == Some(true)
        || entity.body().is_some_and(|body| {
            world.raining_at(Pos {
                y: body.max[1].floor() as i32,
                ..feet
            }) == Some(true)
        })
}

fn random(bound: u64) -> u64 {
    let mut old = RANDOM.load(Ordering::Relaxed);
    loop {
        let mut next = old;
        next ^= next << 13;
        next ^= next >> 7;
        next ^= next << 17;
        match RANDOM.compare_exchange_weak(old, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return next % bound,
            Err(value) => old = value,
        }
    }
}

type MobNbt = std::collections::HashMap<String, fastnbt::Value>;

fn compare_block_entity_fields(
    world: World<'_>,
    pos: Pos,
    snapshot: &content::EntitySnapshot,
    fields: &impl serde::Serialize,
) -> bool {
    block_entity_with_fields(snapshot, fields)
        .is_some_and(|bytes| world.compare_entity(pos, snapshot, &bytes))
}

fn block_entity_with_fields(
    snapshot: &content::EntitySnapshot,
    fields: &impl serde::Serialize,
) -> Option<Vec<u8>> {
    let (Ok(mut current), Ok(fastnbt::Value::Compound(fields))) = (
        fastnbt::from_bytes::<MobNbt>(&snapshot.nbt),
        fastnbt::to_value(fields),
    ) else {
        return None;
    };
    current.extend(fields);
    fastnbt::to_bytes(&current).ok()
}

fn allow_hurt(_: World<'_>, mob: Entity<'_>, damage: &str, _: f32) -> bool {
    match mobs::require().ok().and_then(|mobs| mobs.kind(mob)) {
        Some(desert::ROADRUNNER) => !desert::roadrunner_immune(damage),
        Some(kind) => !insects::immune(kind, damage) && !pack2::immune(kind, damage),
        None => true,
    }
}

fn mob_nbt(mob: Entity<'_>) -> Option<MobNbt> {
    mobs::require_storage()
        .ok()
        .and_then(|storage| storage.save(mob))
        .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
}

// The released hurt override chooses 100..249 ticks and tells the nearby herd.
#[derive(Clone, Copy)]
struct PanicState {
    until: i64,
    attacker: i32,
    attacker_uuid: [u8; 16],
    threat_until: i64,
}

impl PanicState {
    fn empty() -> Self {
        Self {
            until: 0,
            attacker: -1,
            attacker_uuid: [0; 16],
            threat_until: 0,
        }
    }

    fn has_threat(self, now: i64) -> bool {
        self.attacker >= 0 && now < self.threat_until
    }

    fn remember(mut self, attacker: i32, uuid: [u8; 16], until: i64) -> Self {
        self.attacker = attacker;
        self.attacker_uuid = uuid;
        self.threat_until = until;
        self
    }

    fn refresh(
        now: i64,
        until: i64,
        attacker: Option<(i32, [u8; 16], i64)>,
        previous: Option<Self>,
    ) -> Self {
        let mut state = previous
            .filter(|state| state.has_threat(now))
            .unwrap_or_else(Self::empty);
        state.until = until;
        if let Some((id, uuid, expires)) = attacker {
            state = state.remember(id, uuid, expires);
        }
        state
    }

    fn encode(self) -> [u8; 36] {
        let mut bytes = [0; 36];
        bytes[..8].copy_from_slice(&self.until.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.attacker.to_le_bytes());
        bytes[12..28].copy_from_slice(&self.attacker_uuid);
        bytes[28..].copy_from_slice(&self.threat_until.to_le_bytes());
        bytes
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let until = i64::from_le_bytes(bytes.get(..8)?.try_into().ok()?);
        let threat_until = match bytes.len() {
            28 => until,
            36 => i64::from_le_bytes(bytes.get(28..36)?.try_into().ok()?),
            _ => return None,
        };
        Some(Self {
            until,
            attacker: i32::from_le_bytes(bytes.get(8..12)?.try_into().ok()?),
            attacker_uuid: bytes.get(12..28)?.try_into().ok()?,
            threat_until,
        })
    }
}

fn panic_state(world: World<'_>, mob: Entity<'_>) -> Option<PanicState> {
    let state = PanicState::decode(&mobs::require().ok()?.state(mob)?)?;
    state.has_threat(world.game_time()?).then_some(state)
}

fn hurt(
    world: World<'_>,
    mob: Entity<'_>,
    damage: &str,
    amount: f32,
    absorbed: f32,
    final_damage: f32,
) {
    if mobs::require().ok().and_then(|m| m.kind(mob)) == Some(jerboa::JERBOA) {
        jerboa::hurt(world, mob);
        return;
    }
    if mobs::require().ok().and_then(|m| m.kind(mob)) == Some(catfish::KIND) {
        catfish::hurt(world, mob);
        return;
    }
    if mobs::require().ok().and_then(|m| m.kind(mob)) == Some(cosmic_cod::KIND) {
        cosmic_cod::hurt(mob);
        return;
    }
    if mobs::require().ok().and_then(|m| m.kind(mob)) == Some(flying_fish::KIND) {
        flying_fish::hurt(world, mob, damage, amount, absorbed, final_damage);
        return;
    }
    if mobs::require().ok().and_then(|m| m.kind(mob)) == Some(shoebill::KIND) {
        shoebill::hurt(world, mob, damage, amount, absorbed, final_damage);
        return;
    }
    if mobs::require().ok().and_then(|m| m.kind(mob)) == Some(platypus::KIND) {
        platypus::poison(world, mob);
        return;
    }
    match mobs::require().ok().and_then(|m| m.kind(mob)) {
        Some(pack2::CROW) => {
            crow::hurt(world, mob);
            return;
        }
        Some(seal::KIND) => {
            seal::hurt(world, mob);
            return;
        }
        Some(mungus::KIND) => {
            mungus::hurt(world, mob, final_damage);
            return;
        }
        _ => {}
    }
    insects::roach_hurt(mob);
    let (Ok(mobs), Ok(ai), Ok(entities), Ok(health), Some(view), Some(now)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        mobs::require_health(),
        mob.view(),
        world.game_time(),
    ) else {
        return;
    };
    let Some(kind) = mobs.kind(mob) else {
        return;
    };
    pack2::hurt_sound(world, mob, kind);
    if kind == pack2::CROCODILE {
        crocodile::wake(mob);
    }
    if kind == pack2::RACCOON {
        raccoon::wake(mob);
    }
    if kind == pack6a::SUNBIRD {
        pack6a::sunbird_hurt(world);
        return;
    }
    if kind == snow_leopard::KIND {
        snow_leopard::wake(mob);
        return;
    }
    if kind == froststalker::KIND {
        froststalker::hurt(world, mob);
        return;
    }
    if kind == tiger::KIND {
        tiger::hurt(world, mob);
        return;
    }
    if kind == pack3_emu::KIND {
        pack3_emu::hurt(world, mob);
        return;
    }
    if kind != GAZELLE {
        return;
    }
    // The accepted-damage hook runs after native last-hurt history is updated.
    // Use that history rather than treating no-anger damage as a new threat.
    let previous = mobs.state(mob).and_then(|bytes| PanicState::decode(&bytes));
    let attacker = ai.last_hurt_by(mob).and_then(|(id, hit)| {
        let elapsed = mob.age()?.saturating_sub(hit).max(0);
        if elapsed > 100 || (elapsed > 0 && previous.is_some_and(|state| state.has_threat(now))) {
            return None;
        }
        entities
            .with_entity(world, id, |e| {
                if e.view()?.kind & entities::ENTITY_LIVING == 0
                    || e.flags() & entities::ENTITY_ALIVE == 0
                {
                    return None;
                }
                mobs.uuid(e)
                    .map(|uuid| (id, uuid, now + 101 - i64::from(elapsed)))
            })
            .flatten()
    });
    let until = now + 100 + random(150) as i64;
    let mark = |animal: Entity<'_>, threat| {
        if mobs.kind(animal) == Some(GAZELLE) && animal.flags() & entities::ENTITY_ALIVE != 0 {
            let previous = mobs
                .state(animal)
                .and_then(|bytes| PanicState::decode(&bytes));
            let state = PanicState::refresh(now, until, threat, previous);
            mobs.set_state(animal, &state.encode());
            health.set_attribute(animal, "minecraft:movement_speed", RUN);
            ai.set_sprinting(animal, true);
        }
    };
    mark(mob, attacker);
    let [x, y, z] = view.position;
    let (min, max) = mob
        .body()
        .map_or(([x, y, z], [x, y, z]), |body| (body.min, body.max));
    for id in entities.entities_matching(
        world,
        [min[0] - 15., min[1] - 7.5, min[2] - 15.],
        [max[0] + 15., max[1] + 7.5, max[2] + 15.],
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::abi::ENTITY_NON_LIVING
            | moddedmc_api::abi::ENTITY_IS_PLAYER,
    ) {
        // EntityGazelle.hurt changes only the herd's running cooldown.
        entities.with_entity(world, id, |animal| mark(animal, None));
    }
}

// AnimalAIHerdPanic passes the living attacker to gazelles in a separate
// 15-block cube. Inherited threats do not grant or renew the running cooldown.
fn share_threat(world: World<'_>, mob: Entity<'_>, state: PanicState, position: [f64; 3]) {
    let (Ok(entities), Ok(mobs), Ok(ai), Some(now)) = (
        entities::require(),
        mobs::require(),
        mob_ai::require(),
        world.game_time(),
    ) else {
        return;
    };
    let [x, y, z] = position;
    for id in entities.entities_matching(
        world,
        [x - 14.5, y - 14.5, z - 14.5],
        [x + 15.5, y + 15.5, z + 15.5],
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::abi::ENTITY_NON_LIVING
            | moddedmc_api::abi::ENTITY_IS_PLAYER,
    ) {
        entities.with_entity(world, id, |animal| {
            if mobs.kind(animal) != Some(GAZELLE) || animal.flags() & entities::ENTITY_ALIVE == 0 {
                return;
            }
            let previous = mobs
                .state(animal)
                .and_then(|bytes| PanicState::decode(&bytes))
                .unwrap_or_else(PanicState::empty);
            let next = previous.remember(state.attacker, state.attacker_uuid, now + 101);
            ai.remember_attacker(animal, Some(state.attacker));
            mobs.set_state(animal, &next.encode());
        });
    }
}

// AnimalAIHerdPanic searches five blocks horizontally and four vertically for
// the nearest water before selecting a flee position when the gazelle burns.
fn closest_water(origin: Pos, mut is_water: impl FnMut(Pos) -> bool) -> Option<Pos> {
    let mut best = None;
    let mut distance = i32::MAX;
    for dx in -5..=5 {
        for dy in -4..=4 {
            for dz in -5..=5 {
                let d = dx * dx + dy * dy + dz * dz;
                if d >= distance {
                    continue;
                }
                let at = Pos {
                    x: origin.x + dx,
                    y: origin.y + dy,
                    z: origin.z + dz,
                };
                if is_water(at) {
                    best = Some(at);
                    distance = d;
                }
            }
        }
    }
    best
}

fn burning(mob: Entity<'_>) -> bool {
    mob_nbt(mob).is_some_and(
        |nbt| matches!(nbt.get("Fire"), Some(fastnbt::Value::Short(ticks)) if *ticks > 0),
    )
}

fn gazelle_interact(
    click: &mut moddedmc_api::interaction::UseMob<'_>,
) -> moddedmc_api::interaction::UseResult {
    use moddedmc_api::interaction::UseResult;
    let (Some(mob), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    if click
        .stack
        .read()
        .and_then(|raw| pack2_items::item(&raw))
        .is_some_and(|id| pack2_items::tagged(crate::release_diets::food::GAZELLE, &id))
        && m.feed_breeding(mob, player, &mut click.stack)
    {
        UseResult::Success
    } else {
        UseResult::Pass
    }
}

fn save_gazelle_destination(mob: Entity<'_>, key: &str, target: Option<[f64; 3]>) -> bool {
    target.is_some_and(|target| {
        let bytes = target.map(f64::to_le_bytes);
        mob.set_opaque_data(key, bytes.as_flattened())
    })
}

fn take_gazelle_destination(mob: Entity<'_>, key: &str) -> Option<[f64; 3]> {
    let bytes: [u8; 24] = mob.opaque_data(key)?.try_into().ok()?;
    mob.set_opaque_data(key, &[]);
    Some(std::array::from_fn(|axis| {
        f64::from_le_bytes(std::array::from_fn(|index| bytes[axis * 8 + index]))
    }))
}

fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    if key == sunbird::FLY {
        return sunbird::goal(phase, world, mob);
    }
    if jerboa::owns(key) {
        return jerboa::goal(phase, key, world, mob);
    }
    if mudskipper::owns(key) {
        return mudskipper::goal(phase, key, world, mob);
    }
    if seal::owns(key) {
        return seal::goal(phase, key, world, mob);
    }
    if devils_hole_pupfish::owns(key) {
        return devils_hole_pupfish::goal(phase, key, world, mob);
    }
    if catfish::owns(key) {
        return catfish::goal(phase, key, world, mob);
    }
    if gelada_monkey::owns(key) {
        return gelada_monkey::goal(phase, key, world, mob);
    }
    if anteater::owns(key) {
        return anteater::goal(phase, key, world, mob);
    }
    if bunfungus::owns(key) {
        return bunfungus::goal(phase, key, world, mob);
    }
    if matches!(key, cosmic_cod::IDLE | cosmic_cod::FOLLOW) {
        return cosmic_cod::goal(phase, key, world, mob);
    }
    if maned_wolf::owns(key) {
        return maned_wolf::goal(phase, key, world, mob);
    }
    if cosmaw::owns(key) {
        return cosmaw::goal(phase, key, world, mob);
    }
    if flutter::owns(key) {
        return flutter::goal(phase, key, world, mob);
    }
    if enderiophage::owns(key) {
        return enderiophage::goal(phase, key, world, mob);
    }
    if bald_eagle::owns(key) {
        return bald_eagle::goal(phase, key, world, mob);
    }
    if matches!(
        key,
        froststalker::TARGET
            | froststalker::MELEE
            | froststalker::FOLLOW
            | froststalker::FLEE
            | froststalker::WATER
    ) {
        return froststalker::goal(phase, key, world, mob);
    }
    if seagull::owns(key) {
        return seagull::goal(phase, key, world, mob);
    }
    if toucan::owns(key) {
        return toucan::goal(phase, key, world, mob);
    }
    if sugar_glider::owns(key) {
        return sugar_glider::goal(phase, key, world, mob);
    }
    if skunk::owns(key) {
        return skunk::goal(phase, key, world, mob);
    }
    if caiman::owns(key) {
        return caiman::goal(phase, key, world, mob);
    }
    if blue_jay::owns(key) {
        return blue_jay::goal(phase, key, world, mob);
    }
    if triops::owns(key) {
        return triops::goal(phase, key, world, mob);
    }
    if sea_bear::owns(key) {
        return sea_bear::goal(phase, key, world, mob);
    }
    if key == murmur::ATTACK {
        return murmur::goal(phase, world, mob);
    }
    if skreecher::owns(key) {
        return skreecher::goal(phase, key, world, mob);
    }
    if flying_fish::owns(key) {
        return flying_fish::goal(phase, key, world, mob);
    }
    if skelewag::owns(key) {
        return skelewag::goal(phase, key, world, mob);
    }
    if rain_frog::owns(key) {
        return rain_frog::goal(phase, key, world, mob);
    }
    if potoo::owns(key) {
        return potoo::goal(phase, key, world, mob);
    }
    if giant_squid::owns(key) {
        return giant_squid::goal(phase, key, world, mob);
    }
    if key == frilled_shark::MELEE {
        return frilled_shark::goal(phase, world, mob);
    }
    if tasmanian_devil::owns(key) {
        return tasmanian_devil::goal(phase, key, world, mob);
    }
    if bison::owns(key) {
        return bison::goal(phase, key, world, mob);
    }
    if moose::owns(key) {
        return moose::goal(phase, key, world, mob);
    }
    if centipede::owns(key) {
        return centipede::goal(phase, key, world, mob);
    }
    if tusklin::owns(key) {
        return tusklin::goal(phase, key, world, mob);
    }
    if laviathan::owns(key) {
        return laviathan::goal(phase, key, world, mob);
    }
    if dropbear::owns(key) {
        return dropbear::goal(phase, key, world, mob);
    }
    if matches!(key, tiger::TARGET | tiger::MELEE | tiger::FOOD) {
        return tiger::goal(phase, key, world, mob);
    }
    if void_worm::owns(key) {
        return void_worm::goal(phase, key, world, mob);
    }
    if straddler::owns(key) {
        return straddler::goal(phase, key, world, mob);
    }
    if warped_mosco::owns(key) {
        return warped_mosco::goal(phase, key, world, mob);
    }
    if key == guster::MELEE {
        return guster::goal(phase, world, mob);
    }
    if mantis_shrimp::owns(key) {
        return mantis_shrimp::goal(phase, key, world, mob);
    }
    if mungus::owns(key) {
        return mungus::goal(phase, key, world, mob);
    }
    if alligator_snapping_turtle::owns(key) {
        return alligator_snapping_turtle::goal(phase, key, world, mob);
    }
    if terrapin::owns(key) {
        return terrapin::goal(phase, key, world, mob);
    }
    if key == banana_slug::TEMPT {
        return banana_slug::goal(phase, world, mob);
    }
    if rocky_roller::owns(key) {
        return rocky_roller::goal(phase, key, world, mob);
    }
    if key == rhinoceros::MELEE {
        return rhinoceros::goal(phase, world, mob);
    }
    if farseer::owns(key) {
        return farseer::goal(phase, key, world, mob);
    }
    if underminer::owns(key) {
        return underminer::goal(phase, key, world, mob);
    }
    if spectre::owns(key) {
        return spectre::goal(phase, key, world, mob);
    }
    if matches!(
        key,
        snow_leopard::TARGET | snow_leopard::MELEE | snow_leopard::FOOD
    ) {
        return snow_leopard::goal(phase, key, world, mob);
    }
    if shoebill::owns(key) {
        return shoebill::goal(phase, key, world, mob);
    }
    if key == soul_vulture::TARGET {
        return soul_vulture::goal(phase, world, mob);
    }
    if matches!(key, pack3_defense::DEFEND | pack3_defense::ASSIST) {
        return pack3_defense::goal(phase, key, world, mob);
    }
    if key == pack3_capuchin_combat::MELEE {
        return pack3_capuchin_combat::goal(phase, world, mob);
    }
    if key == pack3_capuchin_combat::BALLOON {
        return pack3_capuchin_combat::balloon_goal(phase, world, mob);
    }
    if key == pack3_capuchin::FOLLOW {
        return pack3_capuchin::follow(phase, world, mob);
    }
    if key == pack3_emu::MELEE {
        return pack3_emu::goal(phase, world, mob);
    }
    if matches!(key, pack3_emu::PANIC | pack3_emu::WANDER) {
        return pack3_emu::movement_goal(phase, key, world, mob);
    }
    if key == pack3_emu::RETALIATE {
        return pack3_emu::retaliation_goal(phase, world, mob);
    }
    if key == pack3_forage::FORAGE {
        return pack3_forage::goal(phase, world, mob);
    }
    if key == pack3_caravan::FOLLOW {
        return pack3_caravan::goal(phase, world, mob);
    }
    if key == pack3_looker::CHARGE {
        return pack3_looker::goal(phase, world, mob);
    }
    if matches!(
        key,
        pack3::EAT
            | pack3::PICK_UP_FOOD
            | pack3::GORILLA_MELEE
            | pack3::ELEPHANT_MELEE
            | pack3::KANGAROO_MELEE
            | pack3::RIDE_PARENT
            | pack3::KANGAROO_FOLLOW
    ) {
        return pack3::goal(phase, key, world, mob);
    }
    if matches!(key, feeder::SIP | feeder::COOLDOWNS | feeder::POLLINATE) {
        return feeder::goal(key, phase, world, mob);
    }
    if key == insects::ROACH_TICK {
        return insects::roach_goal(phase, world, mob);
    }
    if key == insects::FLY_ANNOY {
        return insects::fly_annoy_goal(phase, world, mob);
    }
    if matches!(key, insects::FLY_WANDER | insects::BIRD_WANDER) {
        return insects::flying_wander(phase, key, world, mob);
    }
    if key == insects::ANT_MELEE {
        return insects::ant_melee(phase, world, mob);
    }
    if key == insects::ROACH_FOOD {
        return insects::roach_food_goal(phase, world, mob);
    }
    if matches!(
        key,
        pack5::ANACONDA_MELEE
            | pack5::ANACONDA_BREED
            | pack5::ANACONDA_PREY
            | pack5::ANACONDA_PLAYER
            | pack5::ANACONDA_RETALIATION
            | pack5::TOAD_TONGUE
            | pack5::TOAD_PREY
            | pack5::TOAD_RETALIATION
            | pack5::KOMODO_FOOD
            | pack5::TOAD_FOOD
            | pack5::KOMODO_BREED
            | pack5::KOMODO_SIT
            | pack5::KOMODO_FOLLOW
            | pack5::TOAD_LEAP
            | pack5::TOAD_SIT
            | pack5::TOAD_FOLLOW
            | pack5::HAWK_SIT
            | pack5::HAWK_FOLLOW
            | pack5::HAWK_MELEE
            | pack5::HAWK_PREY
            | pack5::HAWK_RETALIATION
            | pack5::HAWK_BREED
            | pack5::HAWK_ROAM
            | pack5::HAWK_FLEE
            | pack5::HAWK_BURY_GOAL
    ) {
        return pack5::goal(phase, key, world, mob);
    }
    if pack6a_combat::owns(key) {
        return pack6a_combat::goal(phase, key, world, mob);
    }
    if pack6a::owns_endergrade_goal(key) {
        return pack6a::endergrade_goal(phase, key, world, mob);
    }
    if key == food::TEMPT {
        return food::goal(phase, world, mob);
    }
    if matches!(
        key,
        desert::COMBAT
            | desert::FEATHERS
            | desert::CURL
            | desert::PREY_TARGET
            | desert::JERBOA_TARGET
            | desert::RETALIATION_TARGET
            | desert::PLAYER_TARGET
            | desert::PRESENTATION
    ) {
        return desert::goal(phase, key, world, mob);
    }
    let (Ok(ai), Ok(entities), Ok(health)) = (
        mob_ai::require(),
        entities::require(),
        mobs::require_health(),
    ) else {
        return false;
    };
    if key == RUNNING {
        if phase == goal_phase::TICK
            && let Ok(mobs) = mobs::require()
            && let Some(now) = world.game_time()
        {
            let state = mobs.state(mob).and_then(|bytes| PanicState::decode(&bytes));
            let running = state.is_some_and(|state| now < state.until);
            if let Some(state) = state {
                if state.until > 0 && now >= state.until {
                    health.set_attribute(mob, "minecraft:movement_speed", WALK);
                    ai.set_sprinting(mob, false);
                    ai.remember_attacker(mob, None);
                    mobs.set_state(mob, &[]);
                } else if state.until == 0 && !state.has_threat(now) {
                    mobs.set_state(mob, &[]);
                }
            }
            if running {
                ai.set_sprinting(mob, true);
            }
            if let Ok(presentation) = mobs::require_presentation() {
                presentation.set(world, mob, if running { "running" } else { "" }, "");
            }
        }
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    // The released goal continues until navigation finishes, even if the
    // attacker dies or the running cooldown expires during the current path.
    if phase == goal_phase::CONTINUE {
        return ai.navigating(mob);
    }
    if phase == goal_phase::START {
        if let Some(target) = take_gazelle_destination(mob, PANIC_DESTINATION) {
            ai.walk_to(mob, target, 1.1);
        }
        return false;
    }
    if phase != goal_phase::CAN_START {
        return false;
    }
    let Some(state) = panic_state(world, mob) else {
        return false;
    };
    let threat = entities
        .with_entity(world, state.attacker, |e| {
            (e.flags() & entities::ENTITY_ALIVE != 0
                && mobs::require().ok().and_then(|m| m.uuid(e)) == Some(state.attacker_uuid))
            .then(|| e.view().map(|v| v.position))
            .flatten()
        })
        .flatten();
    let (Some(threat), Some(view)) = (threat, mob.view()) else {
        return false;
    };
    let [x, y, z] = view.position.map(|axis| axis.floor() as i32);
    let water = burning(mob)
        .then(|| {
            closest_water(Pos { x, y, z }, |at| {
                world.fluid_id(at).is_some_and(|id| {
                    matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water")
                })
            })
        })
        .flatten();
    let target = if let Some(water) = water {
        Some([f64::from(water.x), f64::from(water.y), f64::from(water.z)])
    } else {
        share_threat(world, mob, state, view.position);
        ai.sample_land_pos(mob, 16, 7, Some(threat))
    };
    save_gazelle_destination(mob, PANIC_DESTINATION, target)
}

fn register_structure_or_biome_spawn(
    mobs: mobs::Mobs,
    reg: &mut Registry<'_>,
    spawn: &mobs::Spawn<'_>,
    structures: Option<&str>,
) -> Result<(), RegistrationError> {
    match structures {
        Some(scope) => mobs::require_structure_mobs()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_spawn(reg, spawn, scope, spawn_rule),
        None => mobs.add_spawn(reg, spawn, spawn_rule),
    }
}

fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    if check.kind == blobfish::KIND {
        return blobfish::spawn_rule(world, check);
    }
    if check.kind == devils_hole_pupfish::KIND {
        return devils_hole_pupfish::spawn_rule(world, check);
    }
    if check.kind == bunfungus::KIND {
        return bunfungus::spawn_rule(world, check);
    }
    if check.kind == frilled_shark::KIND {
        return frilled_shark::spawn_rule(world, check);
    }
    if check.kind == comb_jelly::KIND {
        return comb_jelly::spawn_rule(world, check);
    }
    if check.kind == flying_fish::KIND {
        return flying_fish::spawn_rule(world, check);
    }
    if !config::spawn_allowed(check.kind) {
        return false;
    }
    if check.kind == sugar_glider::KIND {
        return sugar_glider::spawn_rule(world, check);
    }
    if check.kind == triops::KIND {
        return triops::spawn_rule(world, check);
    }
    if check.kind == mudskipper::KIND {
        return mudskipper::spawn_rule(world, check);
    }
    if check.kind == catfish::KIND {
        return catfish::spawn_rule(world, check);
    }
    if check.kind == giant_squid::KIND {
        return giant_squid::spawn_rule(world, check);
    }
    if check.kind == anteater::KIND {
        return anteater::spawn_rule(world, check);
    }
    if check.kind == bald_eagle::KIND {
        return bald_eagle::spawn_rule(world, check);
    }
    if check.kind == bison::KIND {
        return bison::spawn_rule(world, check);
    }
    if check.kind == moose::KIND {
        return moose::spawn_rule(world, check);
    }
    if check.kind == centipede::KIND {
        return centipede::spawn_rule(world, check);
    }
    if check.kind == tusklin::KIND {
        return tusklin::spawn_rule(world, check);
    }
    if check.kind == laviathan::KIND {
        return laviathan::spawn_rule(world, check);
    }
    if check.kind == seagull::KIND {
        return seagull::spawn_rule(world, check);
    }
    if check.kind == toucan::KIND {
        return toucan::spawn_rule(world, check);
    }
    if check.kind == blue_jay::KIND {
        return blue_jay::spawn_rule(world, check);
    }
    if check.kind == cosmaw::KIND {
        return cosmaw::spawn_rule(world, check);
    }
    if check.kind == flutter::KIND {
        return flutter::spawn_rule(world, check);
    }
    if check.kind == dropbear::KIND {
        return dropbear::spawn_rule(world, check);
    }
    if check.kind == froststalker::KIND {
        return froststalker::spawn_rule(world, check);
    }
    if check.kind == tiger::KIND {
        return tiger::spawn_rule(world, check);
    }
    if check.kind == spectre::KIND {
        return true;
    }
    if check.kind == platypus::KIND {
        return platypus::spawn_rule(world, check);
    }
    if check.kind == seal::KIND {
        return seal::spawn_rule(world, check);
    }
    if check.kind == terrapin::KIND {
        return terrapin::spawn_rule(world, check);
    }
    if check.kind == caiman::KIND {
        return caiman::spawn_rule(world, check);
    }
    if check.kind == banana_slug::KIND {
        return banana_slug::spawn_rule(world, check);
    }
    if check.kind == rocky_roller::KIND {
        return rocky_roller::spawn_rule(world, check);
    }
    if check.kind == murmur::KIND {
        return murmur::spawn_rule(world, check);
    }
    if check.kind == skreecher::KIND {
        return skreecher::spawn_rule(world, check);
    }
    if check.kind == farseer::KIND {
        return farseer::spawn_rule(world, check);
    }
    if check.kind == skelewag::KIND {
        return skelewag::spawn_rule(world, check);
    }
    if check.kind == rain_frog::KIND {
        return rain_frog::spawn_rule(world, check);
    }
    if check.kind == potoo::KIND {
        return potoo::spawn_rule(world, check);
    }
    if check.kind == rhinoceros::KIND {
        return rhinoceros::spawn_rule(world, check);
    }
    if check.kind == underminer::KIND {
        return underminer::spawn_rule(world, check);
    }
    if check.kind == cachalot_whale::KIND {
        return cachalot_whale::spawn_rule(world, check);
    }
    if check.kind == tasmanian_devil::KIND {
        return tasmanian_devil::spawn_rule(world, check);
    }
    if check.kind == stradpole::KIND {
        return stradpole::spawn_rule(world, check);
    }
    if check.kind == straddler::KIND {
        return straddler::spawn_rule(world, check);
    }
    if check.kind == guster::KIND {
        return guster::spawn_rule(world, check);
    }
    if check.kind == mantis_shrimp::KIND {
        return mantis_shrimp::spawn_rule(world, check);
    }
    if check.kind == mungus::KIND {
        return mungus::spawn_rule(world, check);
    }
    if check.kind == alligator_snapping_turtle::KIND {
        return alligator_snapping_turtle::spawn_rule(world, check);
    }
    if pack2::owns(check.kind) {
        return pack2::spawn_rule(world, check);
    }
    if pack5::owns(check.kind) {
        return pack5::spawn_rule(world, check);
    }
    if pack6a::is_species(check.kind) {
        return pack6a::spawn_rule(world, check);
    }
    if check.kind == soul_vulture::KIND {
        return soul_vulture::spawn_rule(world, check);
    }
    if check.kind == jerboa::JERBOA {
        return jerboa::spawn_rule(world, check);
    }
    if check.kind == snow_leopard::KIND {
        return snow_leopard::spawn_rule(world, check);
    }
    if matches!(check.kind, desert::ROADRUNNER | desert::RATTLESNAKE) {
        return desert::spawn_rule(world, check);
    }
    if pack3::SPECIES.iter().any(|species| species.0 == check.kind) {
        return pack3::spawn_rule(world, check);
    }
    if let Some(allowed) = insects::spawn_rule(world, check) {
        return allowed;
    }
    // Animal.checkAnimalSpawnRules is supplied by the sheep carrier. Gazelle's
    // default config roll is zero, so it adds no random rejection.
    true
}

struct AlexsMobs;

fn hurt_veto(world: World<'_>, mob: Entity<'_>, damage: &str, amount: f32) -> bool {
    let kind = mobs::require().ok().and_then(|m| m.kind(mob));
    match kind {
        None if mob.registry_id() == "minecraft:player" => {
            mimic_octopus::player_hurt_allowed(world, mob)
        }
        Some(mimicube::KIND) => mimicube::hurt(world, mob),
        Some(moose::KIND) => moose::hurt(world, mob, amount),
        Some(centipede::KIND | pack5::ANACONDA) => damage != "minecraft:in_wall",
        Some(rain_frog::KIND) => rain_frog::hurt(world, mob, damage, amount),
        Some(anteater::KIND) => anteater::hurt_allowed(world),
        Some(cachalot_whale::KIND) => cachalot_whale::hurt_allowed(damage),
        Some(giant_squid::KIND) => giant_squid::hurt_allowed(world, mob, damage),
        Some(enderiophage::KIND) => enderiophage::hurt_allowed(world, mob, damage, amount),
        Some(dropbear::KIND) => dropbear::hurt_allowed(damage),
        Some(skreecher::KIND) => skreecher::hurt(mob, damage),
        Some(sugar_glider::KIND) => sugar_glider::hurt_allowed(damage),
        Some(banana_slug::KIND) => banana_slug::hurt_allowed(damage),
        Some(rocky_roller::KIND) => {
            rocky_roller::reflect(world, mob, damage);
            rocky_roller::hurt_allowed(damage)
        }
        Some(murmur::HEAD) => murmur::hurt(world, mob, damage, amount),
        Some(underminer::KIND) => underminer::hurt_allowed(world, mob, damage),
        Some(farseer::KIND) => farseer::hurt_allowed(mob, damage),
        Some(bald_eagle::KIND) => bald_eagle::hurt_allowed(damage),
        Some(seagull::KIND) => seagull::hurt(world, mob, damage, amount),
        Some(toucan::KIND) => damage != "minecraft:fall",
        Some(potoo::KIND) => potoo::hurt(world, mob, damage),
        Some(blue_jay::KIND) => !matches!(damage, "minecraft:fall" | "minecraft:in_wall"),
        Some(cosmaw::KIND) => cosmaw::hurt_allowed(damage),
        Some(cosmic_cod::KIND) => cosmic_cod::hurt_allowed(damage),
        Some(flying_fish::KIND) => damage != "minecraft:fall",
        Some(flutter::KIND) => flutter::hurt_allowed(damage),
        Some(void_worm::KIND) => void_worm::hurt_allowed(damage),
        Some(worm_parts::VOID | worm_parts::BONE | worm_parts::ANACONDA) => {
            worm_parts::hurt(world, mob, damage, amount)
        }
        Some(stradpole::KIND) => stradpole::hurt_allowed(damage),
        Some(straddler::KIND) => straddler::hurt_allowed(world, mob, damage),
        Some(laviathan::KIND) => laviathan::hurt_allowed(damage),
        Some(warped_mosco::KIND) => warped_mosco::hurt_allowed(damage),
        Some(guster::KIND) => guster::hurt_allowed(world, mob, damage, amount),
        Some(mantis_shrimp::KIND) => mantis_shrimp::hurt_allowed(world, mob, damage, amount),
        Some(spectre::KIND) => spectre::hurt_allowed(world, damage),
        Some(soul_vulture::KIND) => !soul_vulture::immune(damage),
        Some(desert::ROADRUNNER) => !desert::roadrunner_immune(damage),
        Some(snow_leopard::KIND) => !snow_leopard::immune(damage),
        Some(froststalker::KIND) => froststalker::hurt_allowed(mob, damage, amount),
        Some(tiger::KIND) => damage != "minecraft:fall",
        Some(pack5::HAWK) => pack5::hawk_hurt(mob, damage),
        Some(bunfungus::KIND) => damage != "minecraft:fall",
        Some("alexsmobs:gorilla") => {
            pack3::gorilla_hurt(world, mob, amount);
            true
        }
        Some("alexsmobs:capuchin_monkey") => {
            pack3_capuchin::hurt_allowed(world, mob, damage, amount)
        }
        Some(jerboa::JERBOA | pack6a::ENDERGRADE | shoebill::KIND) => damage != "minecraft:fall",
        Some(pack6a::LOBSTER) => damage != "minecraft:dry_out",
        Some(pack6a::SUNBIRD) => !matches!(
            damage,
            "minecraft:fall"
                | "minecraft:in_fire"
                | "minecraft:on_fire"
                | "minecraft:lava"
                | "minecraft:hot_floor"
        ),
        Some(pack5::SERPENT) => !matches!(
            damage,
            "minecraft:fall"
                | "minecraft:drown"
                | "minecraft:in_wall"
                | "minecraft:in_fire"
                | "minecraft:on_fire"
                | "minecraft:lava"
                | "minecraft:hot_floor"
                | "minecraft:campfire"
        ),
        Some(pack5::TOAD) => pack5::toad_hurt(mob, damage),
        _ => allow_hurt(world, mob, damage, amount),
    }
}

fn effect_veto(_: World<'_>, mob: Entity<'_>, effect: &str, _: i32, _: u8) -> bool {
    let kind = mobs::require().ok().and_then(|m| m.kind(mob));
    match kind {
        Some(desert::RATTLESNAKE | pack5::KOMODO) => effect != "minecraft:poison",
        Some(pack5::SERPENT) => effect != "minecraft:wither",
        _ => true,
    }
}

impl Mod for AlexsMobs {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        moddedmc_api::resources::require()?;
        items::require()?;
        items::require_defaults()?;
        items::require_defaults_with_removals()?;
        moddedmc_api::block_light::require()?;
        moddedmc_api::block_path::require()?;
        let content = content::require()?;
        content.require_extension(WorldExtension::GameTime)?;
        content.require_extension(WorldExtension::Raycast)?;
        content.require_extension(WorldExtension::BlockSolid)?;
        content.require_extension(WorldExtension::FluidId)?;
        content.require_extension(WorldExtension::FaceSturdy)?;
        eggs::require()?;
        food::require()?;
        equipment::require()?;
        special_recipes::require()?;
        pack6_weapons::require()?;
        dispenser::require()?;
        pack6f_extras::require()?;
        pack6_ingredients::require()?;
        ghostly_pickaxe::require()?;
        pack6h_lasso::require()?;
        pack2::require()?;
        release_goals::require()?;
        let mobs = mobs::require()?;
        mobs.require_extension(MobsExtension::NaturalSpawns)?;
        mobs::require_structure_mobs()?.require_natural_spawns()?;
        mobs.require_extension(MobsExtension::Taming)?;
        mobs.require_extension(MobsExtension::Advancements)?;
        mobs.require_extension(MobsExtension::PetsSeats)?;
        mobs.require_extension(MobsExtension::AgeAndBreeding)?;
        mobs.require_extension(MobsExtension::LogicalBreeding)?;
        mobs::require_lifecycle()?;
        mobs::require_push()?;
        mobs::require_behavior()?;
        mob_ai::require_steering()?;
        mobs::require_physics()?;
        mob_ai::require_aquatic_steering()?;
        mob_ai::require_goal_control()?;
        moddedmc_api::world_points::require()?;
        moddedmc_api::interaction::require()?
            .require_extension(moddedmc_api::interaction::InteractionExtension::MobUse)?;
        moddedmc_api::interaction::require()?
            .require_extension(moddedmc_api::interaction::InteractionExtension::BlockUse)?;
        mobs::require_health()?.require_attributes()?;
        let ai = mob_ai::require()?;
        ai.require_extension(MobAiExtension::Combat)?;
        ai.require_extension(MobAiExtension::DamageSource)?;
        ai.require_extension(MobAiExtension::NavigationQueries)?;
        ai.require_idle_ticks()?;
        ai.require_extension(MobAiExtension::RandomGroundPosition)?;
        ai.require_extension(MobAiExtension::NavigatorSelection)?;
        ai.require_extension(MobAiExtension::RuntimeNavigator)?;
        ai.require_extension(MobAiExtension::AquaticControl)?;
        ai.require_native_panic_state()?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Carriers)?;
        entities.require_extension(EntitiesExtension::CombatRandom)?;
        entities.require_extension(EntitiesExtension::Movement)?;
        // The entity prefix through vertical collision also contains the
        // horizontal query. Both are needed: a landing is not a wall hit.
        entities.require_extension(EntitiesExtension::VerticalCollision)?;
        entities.require_extension(EntitiesExtension::MobGeometry)?;
        entities.require_extension(EntitiesExtension::DamageAccepted)?;
        entities.require_extension(EntitiesExtension::Arthropod)?;
        entities.require_extension(EntitiesExtension::MobCollisionControl)?;
        entities.require_extension(EntitiesExtension::Data)?;
        commands::require()?;
        desert::require()?;
        pack3::require()?;
        insects::require()?;
        anthill::require()?;
        anthill_worldgen::require()?;
        feeder::require()?;
        jerboa::require()?;
        triops::require()?;
        pack6a::require()?;
        spectre::require()?;
        snow_leopard::require()?;
        tiger::require()?;
        bison::require()?;
        mimicube::require()?;
        moose::require()?;
        mobs::require_presentation()?.require_parts()?;
        centipede::require()?;
        tusklin::require()?;
        laviathan::require()?;
        froststalker::require()?;
        shoebill::require()?;
        alligator_snapping_turtle::require()?;
        mantis_shrimp::require()?;
        manual_bucket::require()?;
        mudskipper::require()?;
        guster::require()?;
        gust::require()?;
        straddleboard::require()?;
        warped_mosco::require()?;
        straddler::require()?;
        stradpole::require()?;
        platypus::require()?;
        seal::require()?;
        terrapin::require()?;
        devils_hole_pupfish::require()?;
        catfish::require()?;
        banana_slug::require()?;
        rocky_roller::require()?;
        murmur::require()?;
        brewing::require()?;
        potoo::require()?;
        rhinoceros::require()?;
        farseer::require()?;
        underminer::require()?;
        cachalot_whale::require()?;
        tasmanian_devil::require()?;
        straddlite::require()?;
        mungus::require()?;
        soul_vulture::require()?;
        dropbear::require()?;
        enderiophage::require()?;
        bald_eagle::require()?;
        bunfungus::require()?;
        seagull::require()?;
        toucan::require()?;
        blue_jay::require()?;
        anteater::require()?;
        cosmaw::require()?;
        gelada_monkey::require()?;
        cosmic_cod::require()?;
        flutter::require()?;
        maned_wolf::require()?;
        frilled_shark::require()?;
        giant_squid::require()?;
        caiman::require()?;
        sea_bear::require()?;
        skreecher::require()?;
        sugar_glider::require()?;
        skunk::require()?;
        skelewag::require()?;
        rain_frog::require()?;
        comb_jelly::require()?;
        blobfish::require()?;
        flying_fish::require()?;
        void_worm::require()?;
        carver::require()?;
        pack6f_blocks::require()?;
        sculk_boomer::require()?;
        pack6j_blocks::require()?;
        pack6m_blocks::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let missing = |_| RegistrationError::InvalidDefinition;
        let entities = entities::require().map_err(missing)?;
        entities.require_registry_id().map_err(missing)?;
        entities.require_opaque_data().map_err(missing)?;
        items::require().map_err(missing)?.add_item(
            reg,
            &Item {
                id: "alexsmobs:gazelle_horn",
                display_name: "Gazelle Horn",
                carrier: "minecraft:netherite_ingot",
                model: "minecraft:item/nautilus_shell",
            },
        )?;
        let mobs = mobs::require().map_err(missing)?;
        mobs.add_mob(
            reg,
            &Mob {
                id: GAZELLE,
                carrier: "minecraft:sheep",
                attributes: &[
                    ("minecraft:max_health", 8.),
                    ("minecraft:attack_damage", 2.),
                    ("minecraft:movement_speed", WALK),
                    ("minecraft:follow_range", 32.),
                ],
            },
        )?;
        entities::require().map_err(missing)?.mob_geometry(
            reg,
            GAZELLE,
            [0.85, 1.25, 1.0625],
            false,
            "",
        )?;
        let lifecycle = mobs::require_lifecycle().map_err(missing)?;
        lifecycle.configure(reg, GAZELLE, 0, Some(pack5::lifecycle_tick), None)?;
        moddedmc_api::effects::require()
            .map_err(missing)?
            .mob_sounds(
                reg,
                GAZELLE,
                "",
                "alexsmobs:gazelle_hurt",
                "alexsmobs:gazelle_hurt",
                "minecraft:entity.sheep.step",
            )?;
        for biome in [
            "#minecraft:is_savanna",
            "terralith:arid_highlands",
            "terralith:brushland",
            "terralith:fractured_savanna",
            "terralith:savanna_badlands",
            "terralith:savanna_slopes",
            "terralith:shrubland",
            "terralith:red_oasis",
        ] {
            mobs.add_spawn(
                reg,
                &Spawn {
                    kind: GAZELLE,
                    biomes: biome,
                    category: SpawnCategory::Creature,
                    weight: 40,
                    min_count: 7,
                    max_count: 7,
                    location: SpawnLocation::OnGround,
                    carrier_rules: true,
                },
                spawn_rule,
            )?;
        }
        let ai = mob_ai::require().map_err(missing)?;
        ai.on_goal(goal)?;
        pack2::register(reg)?;
        desert::register(reg)?;
        pack3::register(reg)?;
        insects::register(reg)?;
        anthill::register(reg)?;
        anthill_worldgen::register(reg)?;
        feeder::register(reg)?;
        pack5::register(reg)?;
        jerboa::register(reg)?;
        triops::register(reg)?;
        pack6a::register(reg)?;
        pack6a_combat::register(reg)?;
        spectre::register(reg)?;
        snow_leopard::register(reg)?;
        tiger::register(reg)?;
        bison::register(reg)?;
        mimicube::register(reg)?;
        moose::register(reg)?;
        centipede::register(reg)?;
        tusklin::register(reg)?;
        laviathan::register(reg)?;
        froststalker::register(reg)?;
        shoebill::register(reg)?;
        alligator_snapping_turtle::register(reg)?;
        mantis_shrimp::register(reg)?;
        mudskipper::register(reg)?;
        guster::register(reg)?;
        gust::register(reg)?;
        straddleboard::register(reg)?;
        warped_mosco::register(reg)?;
        straddler::register(reg)?;
        stradpole::register(reg)?;
        platypus::register(reg)?;
        seal::register(reg)?;
        terrapin::register(reg)?;
        devils_hole_pupfish::register(reg)?;
        catfish::register(reg)?;
        banana_slug::register(reg)?;
        rocky_roller::register(reg)?;
        murmur::register(reg)?;
        potoo::register(reg)?;
        rhinoceros::register(reg)?;
        farseer::register(reg)?;
        underminer::register(reg)?;
        cachalot_whale::register(reg)?;
        tasmanian_devil::register(reg)?;
        straddlite::register(reg)?;
        mungus::register(reg)?;
        soul_vulture::register(reg)?;
        dropbear::register(reg)?;
        enderiophage::register(reg)?;
        bald_eagle::register(reg)?;
        bunfungus::register(reg)?;
        seagull::register(reg)?;
        toucan::register(reg)?;
        blue_jay::register(reg)?;
        anteater::register(reg)?;
        cosmaw::register(reg)?;
        gelada_monkey::register(reg)?;
        cosmic_cod::register(reg)?;
        flutter::register(reg)?;
        maned_wolf::register(reg)?;
        frilled_shark::register(reg)?;
        giant_squid::register(reg)?;
        caiman::register(reg)?;
        comb_jelly::register(reg)?;
        let physics = mobs::require_physics().map_err(missing)?;
        let behavior = mobs::require_behavior().map_err(missing)?;
        for kind in [pack5::ANACONDA, terrapin::KIND] {
            behavior.configure_move_control(reg, kind, semi_aquatic::steer_sink)?;
            physics.configure(reg, kind, travel_override)?;
        }
        for kind in [
            straddler::KIND,
            pack6a::SUNBIRD,
            comb_jelly::KIND,
            pack6a::LOBSTER,
            alligator_snapping_turtle::KIND,
            pack5::SERPENT,
            pack2::CROCODILE,
            caiman::KIND,
            pack5::TOAD,
        ] {
            physics.configure(reg, kind, travel_override)?;
        }
        sea_bear::register(reg)?;
        skreecher::register(reg)?;
        sugar_glider::register(reg)?;
        skunk::register(reg)?;
        skelewag::register(reg)?;
        rain_frog::register(reg)?;
        blobfish::register(reg)?;
        flying_fish::register(reg)?;
        release_goals::register_replacements(reg)?;
        release_motion::register(reg, travel_override)?;
        use moddedmc_api::abi::MobNavigator;
        for kind in [
            blobfish::KIND,
            cachalot_whale::KIND,
            catfish::KIND,
            devils_hole_pupfish::KIND,
            frilled_shark::KIND,
            giant_squid::KIND,
            triops::KIND,
        ] {
            ai.configure_navigator(reg, kind, MobNavigator::Swimming)?;
        }
        ai.configure_navigator(
            reg,
            alligator_snapping_turtle::KIND,
            MobNavigator::Amphibious,
        )?;
        // shortcut: the release's anonymous SemiAquaticPathNavigator additionally
        // wants dry destination cells. The feeding goal checks this itself, but
        // the native ground sampler cannot override that predicate on land.
        ai.configure_navigator(reg, pack6a::LOBSTER, MobNavigator::AmphibiousSwimmer)?;
        ai.configure_navigator(reg, pack6a::ORCA, MobNavigator::BreachingSwimmer)?;
        ai.configure_navigator(reg, flying_fish::KIND, MobNavigator::BreachingSwimmer)?;
        ai.configure_navigator(reg, pack5::SERPENT, MobNavigator::LiquidBreachingSwimmer)?;
        ai.configure_navigator(reg, stradpole::KIND, MobNavigator::LiquidBreachingSwimmer)?;
        ai.configure_navigator(reg, "alexsmobs:hummingbird", MobNavigator::Flying)?;
        ai.configure_navigator(reg, insects::FLY, MobNavigator::Flying)?;
        void_worm::register(reg)?;
        worm_parts::register(reg)?;
        eggs::register(reg)?;
        food::register(reg)?;
        pack6_food::register(reg)?;
        pack6_ingredients::register(reg)?;
        pack6_patterns::register(reg)?;
        pack6n_discs::register(reg)?;
        pack6n_items::register(reg)?;
        pack6n_table::register(reg)?;
        transmutation::register(reg)?;
        pack6_weapons::register(reg)?;
        pack6h_lasso::register(reg)?;
        pack6f_extras::register(reg)?;
        ghostly_pickaxe::register(reg)?;
        pack6k_items::register(reg)?;
        pack6m_blocks::register(reg)?;
        skunk_spray::register(reg)?;
        tendon_whip::register(reg)?;
        pack6f_blocks::register(reg)?;
        sculk_boomer::register(reg)?;
        rainbow_glass::register(reg)?;
        pack6j_blocks::register(reg)?;
        special_recipes::register(reg)?;
        pack6j_items::register(reg)?;
        squid_grapple::register(reg)?;
        equipment::register(reg)?;
        brewing::register(reg)?;
        dispenser::register(reg)?;
        food::register_wandering_offers(reg)?;
        vanilla_predators::register(reg)?;
        ai.add_goal(
            reg,
            &Goal {
                kind: GAZELLE,
                key: PANIC,
                priority: 1,
                controls: goal_control::MOVE,
            },
        )?;
        ai.add_goal(
            reg,
            &Goal {
                kind: GAZELLE,
                key: RUNNING,
                priority: 0,
                controls: 0,
            },
        )?;
        ai.replace_goals(reg, GAZELLE)?;
        for kind in [
            GAZELLE,
            pack2::BEAR,
            pack2::RACCOON,
            pack2::CROW,
            pack2::OCTOPUS,
            pack5::ANACONDA,
        ] {
            release_goals::register(reg, kind)?;
        }
        moddedmc_api::interaction::require()
            .map_err(missing)?
            .on_use_mob(reg, GAZELLE, pack2::use_mob)?;
        for kind in [
            GAZELLE,
            desert::ROADRUNNER,
            desert::RATTLESNAKE,
            pack2::CROCODILE,
            pack2::OCTOPUS,
            pack2::BEAR,
            pack2::RACCOON,
            pack2::CROW,
            "alexsmobs:cockroach",
            pack6a::SUNBIRD,
            pack3_emu::KIND,
            cosmic_cod::KIND,
        ] {
            entities::require()
                .map_err(missing)?
                .on_damage_accepted(reg, kind, hurt)?;
        }
        let mut nodes = Vec::new();
        for (index, species) in [
            "gazelle",
            "roadrunner",
            "rattlesnake",
            "crocodile",
            "mimic_octopus",
            "grizzly_bear",
            "raccoon",
            "crow",
            "elephant",
            "gorilla",
            "kangaroo",
            "emu",
            "capuchin_monkey",
            "hummingbird",
            "fly",
            "crimson_mosquito",
            "cockroach",
            "leafcutter_ant",
            "anaconda",
            "komodo_dragon",
            "warped_toad",
            "tarantula_hawk",
            "bone_serpent",
        ]
        .into_iter()
        .enumerate()
        {
            let base = nodes.len() as u32;
            nodes.push(Node {
                parent: None,
                name: species,
                argument: Argument::Literal,
                tag: None,
            });
            for (i, name) in ["x", "y", "z"].into_iter().enumerate() {
                nodes.push(Node {
                    parent: Some(base + i as u32),
                    name,
                    argument: Argument::Integer {
                        min: -30_000_000,
                        max: 30_000_000,
                    },
                    tag: (i == 2).then_some(index as u64 + 1),
                });
            }
        }
        commands::require().map_err(missing)?.add(
            reg,
            "alexsmobs",
            "Spawn native Alex's Mobs animals",
            2,
            &nodes,
        )?;
        Ok(())
    }

    fn menu_click(&self, player: moddedmc_api::Player<'_>, action: &str) {
        pack6n_items::menu_click(&player, action);
        transmutation::menu_click(player, action);
    }

    fn command(&self, tag: u64, cmd: Command<'_>) -> i32 {
        let (kind, name) = match tag {
            1 => (GAZELLE, "Gazelle"),
            2 => (desert::ROADRUNNER, "Roadrunner"),
            3 => (desert::RATTLESNAKE, "Rattlesnake"),
            4 => (pack2::CROCODILE, "Crocodile"),
            5 => (pack2::OCTOPUS, "Mimic Octopus"),
            6 => (pack2::BEAR, "Grizzly Bear"),
            7 => (pack2::RACCOON, "Raccoon"),
            8 => (pack2::CROW, "Crow"),
            9..=13 => {
                let (id, name, _, _) = pack3::SPECIES[(tag - 9) as usize];
                (id, name)
            }
            14..=18 => {
                let (kind, name, _, _) = insects::SPECIES[(tag - 14) as usize];
                (kind, name)
            }
            19 => (pack5::ANACONDA, "Anaconda"),
            20 => (pack5::KOMODO, "Komodo Dragon"),
            21 => (pack5::TOAD, "Warped Toad"),
            22 => (pack5::HAWK, "Tarantula Hawk"),
            23 => (pack5::SERPENT, "Bone Serpent"),
            _ => return 0,
        };
        let (Ok(commands), Ok(content), Ok(mobs)) =
            (commands::require(), content::require(), mobs::require())
        else {
            return 0;
        };
        let (Some(x), Some(y), Some(z), Some(world)) = (
            commands.integer(&cmd, "x"),
            commands.integer(&cmd, "y"),
            commands.integer(&cmd, "z"),
            content.command_world(&cmd),
        ) else {
            return 0;
        };
        if let Some(id) = mobs.spawn(world, kind, [x as f64 + 0.5, y as f64, z as f64 + 0.5]) {
            cmd.reply(&format!("{name} spawned: {id}"));
            1
        } else {
            0
        }
    }
}

moddedmc_api::export_mod!(AlexsMobs);

fn travel_override(world: World<'_>, mob: Entity<'_>, input: [f64; 3]) -> bool {
    let Ok(mobs) = mobs::require() else {
        return false;
    };
    match mobs.kind(mob) {
        Some(straddler::KIND) => straddler::travel(mob, input),
        Some(pack6a::SUNBIRD) => sunbird::travel(world, mob, input),
        Some(alligator_snapping_turtle::KIND) => semi_aquatic::bottom_travel(mob, input, 1.),
        Some(pack6a::LOBSTER) => semi_aquatic::bottom_travel(mob, input, 1.4),
        Some(comb_jelly::KIND) => {
            release_motion::swim(mob, input, false, false, [0.9, 0.6, 0.9], 0.)
        }
        Some(pack5::SERPENT) => bone_serpent::travel(mob),
        Some(pack5::ANACONDA | terrapin::KIND) => semi_aquatic::sink_travel(mob),
        Some(pack2::CROCODILE) => crocodile::water_travel(mob, input),
        Some(caiman::KIND) => caiman::water_travel(mob, input),
        Some(pack5::TOAD) => pack5::toad_water_travel(mob, input),
        Some(kind) => release_motion::travel(world, kind, mob, input),
        None => false,
    }
}

const MOB_STATE_SHARDS: usize = 64;
const MOB_STATE_SHARD_CAP: usize = 256;

struct CachedMobState {
    type_id: std::any::TypeId,
    value: Box<dyn std::any::Any + Send>,
}

fn mob_state_shard(
    entity_id: i32,
) -> &'static std::sync::Mutex<std::collections::HashMap<i32, CachedMobState>> {
    static SHARDS: std::sync::OnceLock<
        [std::sync::Mutex<std::collections::HashMap<i32, CachedMobState>>; MOB_STATE_SHARDS],
    > = std::sync::OnceLock::new();
    let shards = SHARDS.get_or_init(|| {
        std::array::from_fn(|_| std::sync::Mutex::new(std::collections::HashMap::new()))
    });
    &shards[(entity_id as usize) & (MOB_STATE_SHARDS - 1)]
}

pub(crate) fn resource_generation() -> u64 {
    moddedmc_api::resources::require()
        .ok()
        .map_or(0, moddedmc_api::resources::Resources::generation)
}

pub(crate) fn has_cached_mob_state<T: 'static>(mob: Entity<'_>) -> bool {
    let id = mob.id();
    let tid = std::any::TypeId::of::<T>();
    id != 0
        && mob_state_shard(id)
            .lock()
            .ok()
            .is_some_and(|shard| shard.get(&id).is_some_and(|entry| entry.type_id == tid))
}

pub(crate) fn load_mob_state_cached<
    T: serde::de::DeserializeOwned + Default + Clone + Send + 'static,
>(
    mob: Entity<'_>,
) -> T {
    load_mob_state_cached_or(mob, T::default)
}

pub(crate) fn load_mob_state_cached_or<T: serde::de::DeserializeOwned + Clone + Send + 'static>(
    mob: Entity<'_>,
    default: impl FnOnce() -> T,
) -> T {
    load_mob_state_cached_custom(mob, |mob| read_mob_state(mob).unwrap_or_else(default))
}

// Presentation can read a subset of the saved fields without replacing the AI cache.
fn read_mob_state<T: serde::de::DeserializeOwned>(mob: Entity<'_>) -> Option<T> {
    let bytes = mobs::require().ok()?.state(mob)?;
    serde_json::from_slice(&bytes).ok()
}

pub(crate) fn load_mob_state_cached_custom<T: Clone + Send + 'static>(
    mob: Entity<'_>,
    load: impl FnOnce(Entity<'_>) -> T,
) -> T {
    let id = mob.id();
    let tid = std::any::TypeId::of::<T>();
    if id != 0
        && let Ok(shard) = mob_state_shard(id).lock()
        && let Some(entry) = shard.get(&id)
        && entry.type_id == tid
        && let Some(val) = entry.value.downcast_ref::<T>()
    {
        return val.clone();
    }
    let val = load(mob);
    if id != 0
        && let Ok(mut shard) = mob_state_shard(id).lock()
    {
        if shard.len() >= MOB_STATE_SHARD_CAP && !shard.contains_key(&id) {
            shard.clear();
        }
        shard.insert(
            id,
            CachedMobState {
                type_id: tid,
                value: Box::new(val.clone()),
            },
        );
    }
    val
}

pub(crate) fn update_mob_state_cache<T: Clone + Send + 'static>(mob: Entity<'_>, state: &T) {
    let id = mob.id();
    if id != 0
        && let Ok(mut shard) = mob_state_shard(id).lock()
    {
        if shard.len() >= MOB_STATE_SHARD_CAP && !shard.contains_key(&id) {
            shard.clear();
        }
        shard.insert(
            id,
            CachedMobState {
                type_id: std::any::TypeId::of::<T>(),
                value: Box::new(state.clone()),
            },
        );
    }
}

pub(crate) fn save_mob_state_cached<T: serde::Serialize + Clone + PartialEq + Send + 'static>(
    mob: Entity<'_>,
    state: &T,
) -> bool {
    save_mob_state_cached_custom(mob, state, |mob, state| {
        mobs::require().is_ok_and(|m| serde_json::to_vec(state).is_ok_and(|b| m.set_state(mob, &b)))
    })
}

pub(crate) fn save_mob_state_cached_custom<T: Clone + PartialEq + Send + 'static>(
    mob: Entity<'_>,
    state: &T,
    save: impl FnOnce(Entity<'_>, &T) -> bool,
) -> bool {
    let id = mob.id();
    let tid = std::any::TypeId::of::<T>();
    if id != 0
        && let Ok(shard) = mob_state_shard(id).lock()
        && let Some(entry) = shard.get(&id)
        && entry.type_id == tid
        && let Some(prev) = entry.value.downcast_ref::<T>()
        && prev == state
    {
        return true;
    }
    let ok = save(mob, state);
    if ok
        && id != 0
        && let Ok(mut shard) = mob_state_shard(id).lock()
    {
        if shard.len() >= MOB_STATE_SHARD_CAP && !shard.contains_key(&id) {
            shard.clear();
        }
        shard.insert(
            id,
            CachedMobState {
                type_id: tid,
                value: Box::new(state.clone()),
            },
        );
    }
    ok
}
