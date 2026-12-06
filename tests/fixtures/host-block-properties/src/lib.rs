use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry, block_fire, block_light,
    block_physics,
    content::{self, Block, NeighborShape, State, WorldExtension},
    items, stacks,
};

const LAMP: &str = "abi_properties:lamp";
const FUEL: &str = "abi_properties:fuel";
const FIREPROOF: &str = "abi_properties:fireproof";
const ETERNAL: &str = "abi_properties:eternal";
const SPREADER: &str = "abi_properties:spreader";
const FALLING: &str = "abi_properties:falling";
const LAVA_ONLY: &str = "abi_properties:lava_only";

struct Fixture;

fn state<'a>(properties: &'a str, physical: &'a str) -> State<'a> {
    State {
        properties,
        physical,
        model: "minecraft:block/stone",
        rotating_model: "",
        x: 0,
        y: 0,
        orientation: [0., 0., 0., 1.],
        shape: &[],
    }
}

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        content.require_extension(WorldExtension::SkyLight)?;
        content.require_block_entityless()?;
        block_light::require()?;
        block_fire::require()?;
        block_physics::require()?.require_falling()?;
        items::require_block_defaults()?;
        items::require_compostability()?;
        stacks::require()?.require_extension(stacks::StacksExtension::Fuel)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let content = content::require().unwrap();
        let light = block_light::require().unwrap();
        let fire = block_fire::require().unwrap();
        let lamp = [
            state("lit=false", "minecraft:glowstone"),
            state("lit=true", "minecraft:stone"),
        ];
        let stone = [state("", "minecraft:stone")];
        let falling = [
            state("stage=0", "minecraft:stone"),
            state("stage=1", "minecraft:stone"),
        ];
        let wood = [state("", "minecraft:oak_planks")];
        for (id, states) in [
            (LAMP, lamp.as_slice()),
            (FUEL, stone.as_slice()),
            (FIREPROOF, wood.as_slice()),
            (ETERNAL, stone.as_slice()),
            (SPREADER, stone.as_slice()),
            (LAVA_ONLY, stone.as_slice()),
            (FALLING, falling.as_slice()),
        ] {
            content.add_block(
                reg,
                &Block {
                    id,
                    display_name: "Fixture block",
                    entity: "",
                    item_model: "minecraft:item/stone",
                    states,
                },
                None,
            )?;
        }
        content.set_block_entityless(reg, FIREPROOF)?;
        content.set_block_entityless(reg, FALLING)?;
        content.on_neighbor_shape(reg, keep_falling_shape)?;
        block_physics::require()
            .unwrap()
            .set_falling(reg, FALLING)?;
        light.set_emission(reg, "abi_properties:lamp[lit=false]", 0)?;
        light.set_emission(reg, "abi_properties:lamp[lit=true]", 14)?;
        assert_eq!(
            light.set_emission(reg, "abi_properties:lamp[lit=true]", 7),
            Err(RegistrationError::DuplicateId)
        );
        assert_eq!(
            light.set_emission(reg, FUEL, 16),
            Err(RegistrationError::InvalidDefinition)
        );
        assert_eq!(
            light.set_emission(reg, "abi_properties:lamp[lit=missing]", 8),
            Err(RegistrationError::InvalidDefinition)
        );
        assert_eq!(
            light.set_emission(reg, "minecraft:stone", 8),
            Err(RegistrationError::InvalidDefinition)
        );
        fire.set(reg, FUEL, 300, 1000, true, false)?;
        fire.set(reg, FIREPROOF, 0, 0, false, false)?;
        fire.set(reg, ETERNAL, 0, 0, false, true)?;
        // Force the air-spread branch without allowing direct destruction.
        fire.set(reg, SPREADER, 65535, 0, false, false)?;
        fire.set(reg, LAVA_ONLY, 0, 0, true, false)?;
        assert_eq!(
            fire.set(reg, FUEL, 0, 0, false, false),
            Err(RegistrationError::DuplicateId)
        );
        assert_eq!(
            fire.set(reg, "minecraft:oak_planks", 0, 0, false, false),
            Err(RegistrationError::InvalidDefinition)
        );
        let mut nbt = stack("minecraft:paper");
        nbt.insert(
            "components".into(),
            Value::Compound(HashMap::from([(
                "minecraft:cooking_fuel".into(),
                Value::Compound(HashMap::from([("burn_time".into(), Value::Int(16000))])),
            )])),
        );
        items::require_block_defaults().unwrap().set(
            reg,
            FUEL,
            &fastnbt::to_bytes(&nbt).unwrap(),
        )?;
        items::require_compostability()
            .unwrap()
            .register(reg, FUEL, 1.0)?;
        reg.add_command("abi_properties_on", "Check lighting and fuel", 1)?;
        reg.add_command("abi_properties_off", "Check lighting removal and fuel", 0)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let passed = content::require()
            .ok()
            .and_then(|api| api.command_world(&command))
            .is_some_and(|world| {
                let pos = |x| Pos { x, y: 300, z: 3000 };
                let custom = world.raw_brightness(pos(3000), 0);
                let vanilla = world.raw_brightness(pos(3008), 0);
                let sky = world.sky_light(pos(3000));
                let fuel = stacks::require().unwrap();
                let burn = |id| fuel.fuel(&fastnbt::to_bytes(&stack(id)).unwrap());
                moddedmc_api::info(&format!(
                    "abi properties custom={custom:?} vanilla={vanilla:?} sky={sky:?} fuel={:?}",
                    burn(FUEL)
                ));
                custom == Some(if tag == 1 { 13 } else { 0 })
                    && vanilla == Some(14)
                    && sky == Some(0)
                    && burn(FUEL) == Some((16000, vec![]))
                    && burn(FIREPROOF).is_none()
                    && burn("minecraft:paper").is_none()
            });
        moddedmc_api::info(&format!("abi properties tag={tag} passed={passed}"));
        i32::from(passed)
    }
}

fn keep_falling_shape(update: NeighborShape<'_>) -> Option<u32> {
    let state = content::require()
        .ok()?
        .state("abi_properties:falling[stage=1]")?;
    (update.state == state).then_some(state)
}

fn stack(id: &str) -> HashMap<String, Value> {
    HashMap::from([
        ("id".into(), Value::String(id.into())),
        ("count".into(), Value::Int(1)),
    ])
}

moddedmc_api::export_mod!(Fixture, id = "abi_properties");
