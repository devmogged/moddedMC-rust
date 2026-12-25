//! The living entity and spawn egg registry from the 2.0.2 release.

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi, content::World, entities::Entity, mobs,
};

// These four released Monster types use the same Magnetizing veto as the
// existing Ferrouslime and Notor registrations. The logical species, never
// its ordinary vanilla carrier, decides this added admission rule.
const ADDITIONAL_MAGNETIZING_VETO: &[&str] = &[
    "alexscaves:boundroid",
    "alexscaves:boundroid_winch",
    "alexscaves:teletor",
    crate::magnetron::ID,
];

pub(crate) fn logical_entity_id(entity: Entity<'_>) -> &'static str {
    mobs::require()
        .ok()
        .and_then(|mobs| mobs.kind(entity))
        .unwrap_or_else(|| entity.registry_id())
}

/// Original Caves 2.0.2 `Enemy` inheritance, not attack goals or the carrier.
/// For example Magnetron is a Monster despite its Iron Golem body; a hostile
/// Deep One and a Ravager-shaped Relicheirus are not released Enemy instances.
pub(crate) fn released_enemy(entity: Entity<'_>, kind: &str) -> bool {
    if let Some(path) = kind.strip_prefix("alexscaves:") {
        return crate::release_entity_traits::contains(path, "enemy") == Some(true);
    }
    // Unported peer traits retain prior behavior. An observed negative from
    // a port is authoritative even if its display body is a vanilla Enemy.
    moddedmc_api::services::released_entity_traits::contains(kind, "enemy")
        .unwrap_or_else(|| entity.is_enemy() == Some(true))
}

// This SDK slot is module-wide, even though each kind registers it separately.
pub(crate) fn before_hurt(world: World<'_>, mob: Entity<'_>, source: &str, amount: f32) -> bool {
    match logical_entity_id(mob) {
        crate::ferrouslime::ID | crate::watcher::ID | crate::magnetron::ID => {
            source != "minecraft:fall"
        }
        crate::forsaken::ID => crate::forsaken::before_hurt(mob, source),
        crate::underzealot::ID => source != "minecraft:in_wall",
        crate::corrodent::ID => source != "minecraft:in_wall",
        crate::luxtructosaurus::ID => crate::luxtructosaurus::mitigate(world, mob, source, amount),
        crate::gum_worm::ID => crate::gum_worm::vulnerable(source),
        crate::hullbreaker::ID => crate::hullbreaker::before_hurt(mob, source, amount),
        _ => true,
    }
}

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>) {
    let kind = mobs::require().ok().and_then(|mobs| mobs.kind(mob));
    if matches!(
        kind,
        Some(crate::deep_one_combat::ID | crate::deep_one_knight::ID | crate::deep_one_mage::ID)
    ) && crate::magic_conch::tick(world, mob)
    {
        return;
    }
    match kind {
        Some(crate::ferrouslime::ID) => crate::ferrouslime::tick(world, mob),
        Some(crate::notor::ID) => crate::notor::tick(mob),
        Some(crate::gammaroach::ID) => crate::gammaroach::tick(world, mob),
        Some(crate::nucleeper::ID) => crate::nucleeper::tick(world, mob),
        Some(crate::gumbeeper::ID) => crate::gumbeeper::tick(world, mob),
        Some(crate::gum_worm::ID) => crate::gum_worm::tick(world, mob),
        Some(crate::sea_pig::ID) => crate::sea_pig::tick(world, mob),
        Some(crate::gossamer_worm::ID) => crate::gossamer_worm::body_tick(world, mob),
        Some(crate::hullbreaker::ID) => crate::hullbreaker::tick(world, mob),
        Some(crate::relicheirus::PREDATOR) => crate::relicheirus::tick(world, mob),
        Some(crate::atlatitan::ID) => crate::atlatitan::tick(world, mob),
        Some(crate::grottoceratops::ID) => crate::grottoceratops::tick(mob),
        Some(crate::caramel_cube::ID) => crate::caramel_cube::tick(world, mob),
        Some(crate::tremorsaurus_riding::ID) => crate::tremorsaurus_riding::tick(world, mob),
        Some(crate::tremorzilla::ID) => crate::tremorzilla::tick(world, mob),
        Some(crate::gummy_bear::ID) => crate::gummy_bear::tick(world, mob),
        Some(crate::confection_oven::MAN) => crate::confection_oven::tick_man(mob),
        Some(crate::aquatic_goals::TRILOCARIS) => crate::aquatic_goals::trilocaris_tick(world, mob),
        Some(crate::deep_one_knight::ID) => crate::deep_one_knight::idle_retrieval(world, mob),
        Some(crate::deep_one_mage::ID) => crate::deep_one_mage::tick_living(world, mob),
        Some(crate::mine_guardian::ID) => crate::mine_guardian::tick(world, mob),
        Some(crate::licowitch::ID) => crate::licowitch::tick(world, mob),
        Some(crate::luxtructosaurus::ID) => crate::luxtructosaurus::tick(world, mob),
        Some(crate::magnetron::ID) => crate::magnetron::tick(world, mob),
        Some(crate::candicorn::ID) => crate::candicorn::tick_ridden(world, mob),
        Some(crate::underzealot::GLOOMOTH) => crate::underzealot::tick_prey(world, mob),
        Some(crate::underzealot::VESPER) => {
            crate::underzealot::tick_prey(world, mob);
            crate::forlorn_spawns::maintain_vesper_roost(world, mob);
        }
        _ => {}
    }
}

pub(crate) fn move_control(
    world: World<'_>,
    mob: Entity<'_>,
    wanted: Option<mobs::MobMoveTarget>,
) -> bool {
    match logical_entity_id(mob) {
        crate::ferrouslime::ID => crate::ferrouslime::move_control(world, mob, wanted),
        crate::notor::ID => crate::notor::move_control(world, mob, wanted),
        crate::watcher::ID => crate::watcher::move_control(mob, wanted),
        crate::magnetron::ID => crate::magnetron::move_control(world, mob, wanted),
        crate::aquatic_life::RADGILL => crate::aquatic_goals::acid_move(world, mob, wanted),
        crate::aquatic_life::SWEETISH => crate::aquatic_goals::vertical_move(mob, wanted, 0.7, 10.),
        crate::gossamer_worm::ID => crate::aquatic_goals::vertical_move(mob, wanted, 0.8, 4.),
        crate::deep_one_mage::ID => crate::deep_one_mage::move_control(mob, wanted),
        crate::underzealot::VESPER => crate::vesper::move_control(mob, wanted),
        crate::underzealot::GLOOMOTH => crate::gloomoth_light::steer(mob, wanted),
        crate::hullbreaker::ID => crate::aquatic_goals::vertical_move(mob, wanted, 0.7, 30.),
        crate::deep_one_combat::ID | crate::deep_one_knight::ID
            if mob.water_contact().is_some_and(|water| water.0) =>
        {
            crate::aquatic_goals::vertical_move(mob, wanted, 0.8, 10.)
        }
        crate::mine_guardian::ID => crate::aquatic_goals::vertical_move(mob, wanted, 0.7, 30.),
        _ => false,
    }
}

/// Acceleration shared by FlightMoveHelper and the acid swimmer. Returns true on arrival.
pub(crate) fn approach(
    mob: Entity<'_>,
    target: mobs::MobMoveTarget,
    acceleration: f64,
    horizontal: f64,
) -> bool {
    let (Some(view), Some(body)) = (mob.view(), mob.body()) else {
        return false;
    };
    let diff: [f64; 3] = std::array::from_fn(|i| target.position[i] - view.position[i]);
    let distance = diff.into_iter().map(|v| v * v).sum::<f64>().sqrt();
    let size = (0..3).map(|i| body.max[i] - body.min[i]).sum::<f64>() / 3.;
    if distance < size || distance == 0. {
        mob.change(&abi::EntityChange {
            mask: abi::SET_MOTION,
            motion: view.motion.map(|v| v * 0.5),
            ..Default::default()
        });
        return true;
    }
    let amount = target.speed * acceleration / distance;
    let motion: [f64; 3] = std::array::from_fn(|i| {
        view.motion[i] + diff[i] * amount * if i == 1 { 1. } else { horizontal }
    });
    let target = -(motion[0].atan2(motion[2]) as f32).to_degrees();
    let yaw = turn(view.yaw, target, 20.);
    mob.change(&abi::EntityChange {
        mask: abi::SET_MOTION | abi::SET_YAW | abi::SET_BODY_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        ..Default::default()
    });
    false
}

pub(crate) fn turn(yaw: f32, target: f32, limit: f32) -> f32 {
    let change = (target - yaw + 180.).rem_euclid(360.) - 180.;
    yaw + change.clamp(-limit, limit)
}

pub(crate) fn require(content: moddedmc_api::content::Content) -> Result<(), InterfaceUnavailable> {
    moddedmc_api::effects::require()?.require_effect_veto()?;
    crate::atlatitan::require(content)?;
    crate::dinosaur_breeding::require(content)?;
    crate::tremorsaurus_hunt::require()?;
    crate::tremorsaurus_taming::require()?;
    crate::tremorsaurus_riding::require()?;
    crate::grottoceratops::require(content)?;
    crate::release_spawns::require(content)?;
    crate::nucleeper::require(content)?;
    crate::worldgen::abyssal_ruins::require_guardian_spawns(content)?;
    crate::release_goals::require()?;
    crate::deep_one_combat::require()?;
    crate::deep_one_knight::require(content)?;
    crate::deep_one_mage::require(content)?;
    crate::forsaken::require(content)?;
    crate::watcher::require(content)?;
    crate::corrodent::require(content)?;
    crate::vesper::require(content)?;
    crate::brainiac::require(content)?;
    crate::tremorzilla::require(content)?;
    crate::notor::require(content)?;
    crate::gammaroach::require(content)?;
    crate::gumbeeper::require(content)?;
    crate::candy_spawns::require(content)?;
    crate::licowitch::require(content)?;
    crate::worldgen::licowitch_tower::require_population(content)?;
    crate::luxtructosaurus::require(content)?;
    crate::underzealot::require(content)?;
    crate::forlorn_spawns::require(content)?;
    crate::release_entities::require()
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    crate::release_entities::register(registry)?;
    let effects = moddedmc_api::effects::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    for kind in ADDITIONAL_MAGNETIZING_VETO {
        effects.on_effect(registry, kind, effect_allowed)?;
    }
    crate::atlatitan::register(registry)?;
    crate::dinosaur_breeding::register(registry)?;
    crate::tremorsaurus_hunt::register(registry)?;
    crate::tremorsaurus_taming::register(registry)?;
    crate::tremorsaurus_riding::register(registry)?;
    crate::pet_commands::register(registry)?;
    crate::deep_one_barter::register(registry)?;
    crate::deep_one_combat::register(registry)?;
    crate::deep_one_knight::register(registry)?;
    crate::grottoceratops::register(registry)?;
    crate::deep_one_mage::register(registry)?;
    crate::forsaken::register(registry)?;
    crate::watcher::register(registry)?;
    crate::nucleeper::register(registry)?;
    crate::corrodent::register(registry)?;
    crate::vesper::register(registry)?;
    crate::brainiac::register(registry)?;
    crate::primitive_club::register_death_observer(registry)?;
    crate::tremorzilla::register(registry)?;
    crate::notor::register(registry, natural_spawn)?;
    crate::gammaroach::register(registry, natural_spawn)?;
    crate::gumbeeper::register(registry)?;
    crate::gum_worm::register(registry)?;
    crate::candy_spawns::register(registry, natural_spawn)?;
    crate::magnetron::register_natural(registry, natural_spawn)?;
    crate::licowitch::register(registry)?;
    crate::luxtructosaurus::register(registry)?;
    crate::underzealot::register(registry)?;
    crate::forlorn_spawns::register(registry, natural_spawn)?;
    crate::release_spawns::register(registry, natural_spawn)?;
    crate::abyssal_spawns::register(registry, natural_spawn)?;
    crate::worldgen::abyssal_ruins::register_guardian_spawns(registry, natural_spawn)?;
    crate::worldgen::licowitch_tower::register_population(registry, natural_spawn)?;
    crate::worldgen::gingerbread_town::register_population(registry, natural_spawn)?;
    crate::barrels::ginger::register(registry)?;
    // Discard the ravager's default goals; the Tremorsaurus has its own targeting.
    crate::release_goals::register_replacements(registry)
}

fn natural_spawn(world: World<'_>, check: &mobs::SpawnCheck<'_>) -> bool {
    if check.kind == crate::worldgen::abyssal_ruins::MINE_GUARDIAN {
        crate::worldgen::abyssal_ruins::guardian_spawn(world, check.position)
    } else if check.kind == crate::licowitch::ID {
        crate::worldgen::licowitch_tower::licowitch_spawn(world, check.position)
    } else if check.kind == crate::worldgen::gingerbread_town::RESIDENT {
        crate::worldgen::gingerbread_town::allows_resident(world)
    } else if check.kind == crate::magnetron::ID {
        world.monster_spawn_dark(check.position) == Some(true)
    } else if crate::candy_spawns::owns(check.kind) {
        crate::candy_spawns::allows(world, check)
    } else if check.kind == crate::notor::ID {
        crate::notor::allows(world, check)
    } else if check.kind == crate::gammaroach::ID {
        crate::gammaroach::natural_spawn(world, check)
    } else if crate::forlorn_spawns::owns(check.kind) {
        crate::forlorn_spawns::allows(world, check)
    } else if crate::abyssal_spawns::owns(check.kind) {
        crate::abyssal_spawns::allows(world, check)
    } else {
        crate::release_spawns::allows(world, check)
    }
}

pub(crate) fn interact(
    ctx: &mut moddedmc_api::interaction::UseMob<'_>,
) -> moddedmc_api::interaction::UseResult {
    match ctx.mob.map(logical_entity_id) {
        Some(crate::relicheirus::PREDATOR) => {
            crate::relicheirus::meal(ctx).unwrap_or_else(|| crate::pet_commands::feed(ctx))
        }
        Some(crate::atlatitan::ID) => crate::atlatitan::interact(ctx),
        Some(crate::nucleeper::ID) => crate::nucleeper::ignite(ctx),
        Some(crate::gumbeeper::ID) => crate::gumbeeper::ignite(ctx),
        Some(crate::gummy_bear::ID) => crate::gummy_bear::feed(ctx),
        Some(crate::sea_pig::ID) => crate::sea_pig::feed(ctx),
        Some(crate::tremorsaurus_riding::ID) => crate::tremorsaurus_riding::interact(ctx),
        Some(crate::gammaroach::ID) => crate::gammaroach::feed(ctx),
        Some(crate::tremorzilla::ID) => crate::tremorzilla::interact(ctx),
        _ => crate::pet_commands::feed(ctx),
    }
}

// The SDK keeps one callback per module even though each kind opts in separately.
pub(crate) fn effect_allowed(_: World<'_>, mob: Entity<'_>, effect: &str, _: i32, _: u8) -> bool {
    let kind = logical_entity_id(mob);
    if matches!(kind, crate::ferrouslime::ID | crate::notor::ID)
        || ADDITIONAL_MAGNETIZING_VETO.contains(&kind)
    {
        return effect != crate::magnet::MAGNETIZING;
    }
    match kind {
        crate::gammaroach::ID => crate::gammaroach::effect_allowed(effect),
        crate::caramel_cube::ID => effect != "minecraft:poison",
        _ => true,
    }
}

// Native lifecycle dispatch stores one travel trampoline per loaded mod.
pub(crate) fn travel(world: World<'_>, mob: Entity<'_>, input: [f64; 3]) -> Option<[f64; 3]> {
    match logical_entity_id(mob) {
        crate::atlatitan::ID => crate::atlatitan::travel(world, mob, input),
        crate::tremorsaurus_riding::ID => crate::tremorsaurus_riding::travel(world, mob, input),
        crate::tremorzilla::ID => crate::tremorzilla::travel(world, mob, input),
        _ => None,
    }
}

//
// Entities::on_damage_accepted stores one callback per module, even though
// registration selects a logical species. Both progression groups use this
// one dispatcher so neither shadows the other.
pub(crate) fn accepted_hurt(
    world: World<'_>,
    mob: Entity<'_>,
    source: &str,
    raw: f32,
    health: f32,
    absorbed: f32,
) {
    match logical_entity_id(mob) {
        crate::caramel_cube::ID => crate::caramel_cube::accepted_hurt(world, mob),
        crate::underzealot::ID => crate::underzealot::accepted_hit(world, mob),
        "alexscaves:deep_one" | "alexscaves:deep_one_knight" | "alexscaves:deep_one_mage" => {
            crate::deep_one_reputation::accepted_hit(world, mob, source, raw, health, absorbed)
        }
        "alexscaves:tripodfish" | crate::gossamer_worm::ID => {
            crate::tripodfish_perch::accepted_hit(world, mob);
        }
        crate::gammaroach::ID => crate::gammaroach::accepted_hit(world, mob),
        crate::nucleeper::ID => crate::nucleeper::accepted_lightning(mob, source),
        crate::gumbeeper::ID => crate::gumbeeper::accepted_lightning(mob, source),
        crate::luxtructosaurus::ID => crate::luxtructosaurus::brace_after_hit(world, mob),
        _ => {}
    }
}
