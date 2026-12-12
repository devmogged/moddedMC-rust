use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry, block_fire, block_light,
    block_physics,
    content::{self, Block, BlockUpdate, Content, NeighborShape, State, World, WorldExtension},
    items, stacks,
    structure_cells::{self, Mirror, Rotation},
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
        reg.add_command("abi_properties_off", "Check lighting removal and fuel", 0)?;
        reg.add_command(
            "abi_structure_cells",
            "Check structure capture and transforms",
            2,
        )
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if tag == 2 {
            let result = content::require().ok().and_then(|api| {
                let world = api.command_world(&command)?;
                check_structure_cells(api, world)
            });
            moddedmc_api::info(&format!("abi structure cells passed={}", result.is_some()));
            return i32::from(result.is_some());
        }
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

fn check_structure_cells(api: Content, world: World<'_>) -> Option<()> {
    let cells = structure_cells::require().ok()?;
    let first = Pos {
        x: 3000,
        y: 300,
        z: 3000,
    };
    let last = Pos { x: 3002, ..first };
    let destination = Pos { z: 3002, ..first };
    let ints = |values: [i32; 3]| Value::List(values.into_iter().map(Value::Int).collect());
    let cell = |x, state| {
        Value::Compound(HashMap::from([
            ("pos".into(), ints([x, 0, 0])),
            ("state".into(), Value::Int(state)),
        ]))
    };
    let bytes = cells.capture(world, last, first)?;
    let root: HashMap<String, Value> = fastnbt::from_bytes(&bytes).ok()?;
    let Some(Value::List(palette)) = root.get("palette") else {
        return None;
    };
    let [Value::Compound(stair), Value::Compound(stone)] = palette.as_slice() else {
        return None;
    };
    let properties = [
        ("facing", "north"),
        ("half", "bottom"),
        ("shape", "straight"),
        ("waterlogged", "false"),
    ];
    let stair_properties = Value::Compound(
        properties
            .into_iter()
            .map(|(name, value)| (name.into(), Value::String(value.into())))
            .collect(),
    );
    if root.get("size") != Some(&ints([3, 1, 1]))
        || root.get("blocks") != Some(&Value::List(vec![cell(0, 0), cell(2, 1)]))
        || stair.get("id") != Some(&Value::String("minecraft:oak_stairs".into()))
        || stair.get("properties") != Some(&stair_properties)
        || stone.get("id") != Some(&Value::String("minecraft:stone".into()))
    {
        return None;
    }

    let mut states = [0; 2];
    if !world.read(&[first, destination], &mut states) {
        return None;
    }
    let [source, current] = states;
    let transformed = cells.transform_state(source, Mirror::LeftRight, Rotation::Clockwise90)?;
    let west = api
        .state("minecraft:oak_stairs[facing=west,half=bottom,shape=straight,waterlogged=false]")?;
    let air = api.state("minecraft:air")?;
    if transformed != west {
        return None;
    }
    let update = BlockUpdate {
        position: destination,
        state: transformed,
        flags: content::UPDATE_ALL,
    };
    (current == west || (current == air && world.compare_transition(update, air, None)))
        .then_some(())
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
