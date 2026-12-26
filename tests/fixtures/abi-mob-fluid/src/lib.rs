//! Synthetic consumer of the existing native mob environment ABI.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::{self, World},
    entities::{self, EntitiesExtension, Entity, EntityChange, EntityView, SET_MOTION},
    mobs::{self, Mob, Mobs},
};

const STAND: &str = "abi_mob_fluid:stand";
const NO_PUSH: &str = "abi_mob_fluid:no_push";
const LIFT: &str = "abi_mob_fluid:lift";

struct Fixture;

#[derive(Clone, Copy)]
struct Sample {
    view: EntityView,
    water: (bool, bool, bool),
}

fn selected<T>(
    world: World<'_>,
    tag: &str,
    kind: Option<&str>,
    action: impl FnOnce(Entity<'_>) -> Option<T>,
) -> Option<T> {
    let entities = entities::require().ok()?;
    let mobs = mobs::require().ok()?;
    let ids: Vec<_> = entities
        .entities_matching(world, [2998., 158., 2998.], [3055., 167., 3021.], -1, 0)
        .into_iter()
        .filter(|&id| {
            entities.with_entity(world, id, |entity| entity.has_scoreboard_tag(tag)) == Some(true)
        })
        .collect();
    let [id] = ids.as_slice() else {
        return None;
    };
    entities.with_entity(world, *id, |mob| {
        if mobs.kind(mob) != kind
            || (kind.is_none() && !matches!(mob.type_id(), "iron_golem" | "minecraft:iron_golem"))
            || mob.flags() & entities::ENTITY_ALIVE == 0
        {
            return None;
        }
        action(mob)
    })?
}

fn sample(world: World<'_>, tag: &str, kind: Option<&str>) -> Option<Sample> {
    selected(world, tag, kind, |mob| {
        let sample = Sample {
            view: mob.view()?,
            water: mob.water_contact()?,
        };
        moddedmc_api::info(&format!(
            "mob fluid {tag} pos={:?} ground={} water={:?}",
            sample.view.position, sample.view.on_ground, sample.water
        ));
        Some(sample)
    })
}

fn near(value: f64, expected: f64) -> bool {
    (value - expected).abs() <= 0.08
}

fn floor(sample: Sample, height: f64) -> bool {
    near(sample.view.position[1], height) && sample.view.on_ground
}

fn move_east(world: World<'_>, tag: &str, kind: Option<&str>) -> bool {
    selected(world, tag, kind, |mob| {
        Some(mob.change(&EntityChange {
            mask: SET_MOTION,
            motion: [0.45, 0.0, 0.0],
            ..Default::default()
        }))
    })
    .unwrap_or(false)
}

// Explicit synthetic mod buoyancy. The host standing policy does not promise
// automatic rising while submerged. Only the selected kind and armed phase use
// this bounded upward velocity; the usual native movement still applies.
fn buoyancy(_: World<'_>, mob: Entity<'_>) {
    let (Ok(mobs), Some(view)) = (mobs::require(), mob.view()) else {
        return;
    };
    let Some(state) = mobs.state(mob) else {
        return;
    };
    if !matches!(state.as_slice(), [1] | [2]) || mob.water_contact() != Some((true, true, false)) {
        return;
    }
    let motion = [
        view.motion[0] * 0.5,
        view.motion[1] * 0.5 + 0.15,
        view.motion[2] * 0.5,
    ];
    if mob.change(&EntityChange {
        mask: SET_MOTION,
        motion,
        ..Default::default()
    }) && state == [1]
        && mobs.set_state(mob, &[2])
    {
        moddedmc_api::info(&format!(
            "mob fluid authored buoyancy armed at underwater y={:.3}",
            view.position[1]
        ));
    }
}

fn probe(world: World<'_>, tag: u64, mobs: Mobs) -> Option<bool> {
    Some(match tag {
        0 => {
            let standing = sample(world, "surface", Some(STAND))?;
            let no_push = sample(world, "surface_no_push", Some(NO_PUSH))?;
            let vanilla = sample(world, "surface_vanilla", None)?;
            let dry = sample(world, "dry", Some(STAND))?;
            let dry_vanilla = sample(world, "dry_vanilla", None)?;
            floor(standing, 160.5)
                && near(standing.view.position[0], 3002.5)
                && floor(no_push, 160.0)
                && no_push.water.0
                && floor(vanilla, 160.0)
                && vanilla.water.0
                && floor(dry, 160.0)
                && !dry.water.0
                && floor(dry_vanilla, 160.0)
                && !dry_vanilla.water.0
                && move_east(world, "surface", Some(STAND))
                && move_east(world, "dry", Some(STAND))
                && move_east(world, "dry_vanilla", None)
        }
        1 => {
            let standing = sample(world, "surface", Some(STAND))?;
            let dry = sample(world, "dry", Some(STAND))?;
            let dry_vanilla = sample(world, "dry_vanilla", None)?;
            floor(standing, 160.5)
                && standing.view.position[0] > 3002.9
                && floor(dry, 160.0)
                && dry.view.position[0] > 3022.9
                && floor(dry_vanilla, 160.0)
                && dry_vanilla.view.position[0] > 3022.9
        }
        2 => {
            let immune = sample(world, "flow_no_push", Some(NO_PUSH))?;
            let vanilla = sample(world, "flow_vanilla", None)?;
            floor(immune, 160.0)
                && immune.water.0
                && near(immune.view.position[0], 3042.5)
                && vanilla.view.position[0] > 3043.0
        }
        3 => {
            let submerged = sample(world, "submerged", Some(LIFT))?;
            floor(submerged, 159.0)
                && submerged.water == (true, true, false)
                && selected(world, "submerged", Some(LIFT), |mob| {
                    Some(mobs.set_state(mob, &[1]))
                })
                .unwrap_or(false)
        }
        4 => {
            let raised = sample(world, "submerged", Some(LIFT))?;
            raised.view.position[1] > 160.1
                && selected(world, "submerged", Some(LIFT), |mob| {
                    Some(mobs.state(mob).as_deref() == Some(&[2]) && mobs.set_state(mob, &[0]))
                })
                .unwrap_or(false)
        }
        5 => {
            let standing = sample(world, "surface", Some(STAND))?;
            let no_push = sample(world, "surface_no_push", Some(NO_PUSH))?;
            let immune = sample(world, "flow_no_push", Some(NO_PUSH))?;
            let dry = sample(world, "dry", Some(STAND))?;
            floor(standing, 160.5)
                && standing.view.position[0] > 3002.9
                && floor(no_push, 160.0)
                && no_push.water.0
                && floor(immune, 160.0)
                && immune.water.0
                && near(immune.view.position[0], 3042.5)
                && floor(dry, 160.0)
                && dry.view.position[0] > 3022.9
                && sample(world, "submerged", Some(LIFT)).is_some()
        }
        _ => false,
    })
}

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        let entities = entities::require()?;
        for extension in [
            EntitiesExtension::Movement,
            EntitiesExtension::Carriers,
            EntitiesExtension::Player,
            EntitiesExtension::ScoreboardTags,
            EntitiesExtension::WaterContact,
        ] {
            entities.require_extension(extension)?;
        }
        mobs::require()?;
        mobs::require_lifecycle()?;
        mobs::require_environment()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let unavailable = RegistrationError::InvalidDefinition;
        let mobs = mobs::require().map_err(|_| unavailable)?;
        let env = mobs::require_environment().map_err(|_| unavailable)?;
        for id in [STAND, NO_PUSH, LIFT] {
            mobs.add_mob(
                reg,
                &Mob {
                    id,
                    carrier: "minecraft:iron_golem",
                    attributes: &[],
                },
            )?;
        }
        env.add_standing_fluid(reg, STAND, "minecraft:water")?;
        env.add_standing_fluid(reg, LIFT, "minecraft:water")?;
        env.set_pushed_by_fluids(reg, NO_PUSH, false)?;
        env.set_pushed_by_fluids(reg, LIFT, false)?;
        if env.add_standing_fluid(reg, STAND, "minecraft:water")
            != Err(RegistrationError::DuplicateId)
            || env.add_standing_fluid(reg, "abi_mob_fluid:absent", "minecraft:water")
                != Err(unavailable)
        {
            return Err(unavailable);
        }
        mobs::require_lifecycle()
            .map_err(|_| unavailable)?
            .configure(reg, LIFT, 0, Some(buoyancy), None)?;
        for (tag, command) in [
            "fluid_surface_start",
            "fluid_surface_moved",
            "fluid_flow_check",
            "fluid_lift_start",
            "fluid_lift_check",
            "fluid_reload_check",
        ]
        .into_iter()
        .enumerate()
        {
            reg.add_command(
                command,
                "Observe the exact synthetic fluid policy probe",
                tag as u64,
            )?;
        }
        moddedmc_api::info("abi_mob_fluid ready");
        Ok(())
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let passed = (|| {
            let player = command.player.as_ref()?;
            let mobs = mobs::require().ok()?;
            player.with_entity_context(|world, _| probe(world, tag, mobs))?
        })()
        .unwrap_or(false);
        moddedmc_api::info(&format!("mob fluid tag={tag} passed={passed}"));
        i32::from(passed)
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_mob_fluid");
