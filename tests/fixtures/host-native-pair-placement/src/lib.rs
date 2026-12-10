//! Exercise the admitted native pair's journal, without a gameplay mod.
use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    block_output::ArchiveEdit,
    content::{self, Block, State, World, placement},
    entities::Entity,
    native_pair_placement::{self, Decision, Placement},
    saved_data::{self, Key},
};
use std::{collections::HashMap, sync::OnceLock};

const BLOCK: &str = "abi_native_pair:pair";
const LOWER: &str = "abi_native_pair:pair[half=lower]";
const UPPER: &str = "abi_native_pair:pair[half=upper]";
static KEY: OnceLock<Key> = OnceLock::new();

fn lower(_: placement::Context<'_>) -> Option<u32> {
    content::require().ok()?.state(LOWER)
}

fn upper(ctx: placement::UpperPlacement<'_>) -> Option<u32> {
    let api = content::require().ok()?;
    (ctx.upper_before == api.state("minecraft:air")?)
        .then(|| api.state(UPPER))
        .flatten()
}

fn replace(_: placement::Context<'_>) -> bool {
    false
}

fn plan(ctx: Placement<'_>) -> Decision {
    let pos = ctx.cells[0].position;
    // Separate sites exercise pass, deny, duplicate submission, wrong NBT,
    // and a stale archive CAS without modifying either cell or the hand.
    if pos.x == 1024 {
        return Decision::Pass;
    }
    if pos.x == 1025 {
        return Decision::Denied;
    }
    let Some(key) = KEY.get().copied() else {
        return Decision::Denied;
    };
    let Ok(saved) = saved_data::require() else {
        return Decision::Denied;
    };
    let Some(before) = saved.read(&ctx.world, key) else {
        return Decision::Denied;
    };
    let [count] = before.as_slice() else {
        return Decision::Denied;
    };
    let Some(next) = count.checked_add(1) else {
        return Decision::Denied;
    };
    let fields = HashMap::from([
        (
            "id".to_owned(),
            Value::String(if pos.x == 1027 {
                "minecraft:chest".into()
            } else {
                BLOCK.into()
            }),
        ),
        ("x".into(), Value::Int(pos.x)),
        ("y".into(), Value::Int(pos.y)),
        ("z".into(), Value::Int(pos.z)),
        ("PairRevision".into(), Value::Int(i32::from(next))),
    ]);
    let Ok(entity) = fastnbt::to_bytes(&fields) else {
        return Decision::Denied;
    };
    let replacement = [next];
    let stale = [255];
    let expected = if pos.x == 1028 {
        &stale[..]
    } else {
        before.as_slice()
    };
    let submit = || {
        ctx.submit(
            [Some(&entity), None],
            Some(ArchiveEdit {
                key,
                expected: Some(expected),
                replacement: &replacement,
            }),
        )
    };
    if !submit() {
        return Decision::Denied;
    }
    if pos.x == 1026 {
        assert!(!submit());
    }
    Decision::Planned
}

fn committed(_: World<'_>, _: Entity<'_>, pos: Pos, _: u32) {
    moddedmc_api::info(&format!("native pair committed x={}", pos.x));
}

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        placement::require()?;
        placement::require_double_height()?;
        native_pair_placement::require()?;
        saved_data::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let api = content::require().unwrap();
        let states = ["half=lower", "half=upper"].map(|properties| State {
            properties,
            physical: "minecraft:stone",
            model: "minecraft:block/stone",
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: &[],
        });
        api.add_block(
            reg,
            &Block {
                id: BLOCK,
                display_name: "Native pair fixture",
                entity: BLOCK,
                item_model: "minecraft:item/stone",
                states: &states,
            },
            None,
        )?;
        placement::require()
            .unwrap()
            .set(reg, BLOCK, lower, replace, false)?;
        placement::require_double_height()
            .unwrap()
            .set(reg, BLOCK, upper)?;
        let key = saved_data::require().unwrap().register(reg, "revision")?;
        KEY.set(key).map_err(|_| RegistrationError::DuplicateId)?;
        native_pair_placement::require()
            .unwrap()
            .register(reg, plan, Some(committed))?;
        reg.add_command("abi_native_pair_seed", "Persist initial revision", 1)?;
        reg.add_command("abi_native_pair_read", "Report persisted revision", 2)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let Some(world) = content::require()
            .ok()
            .and_then(|api| api.command_world(&command))
        else {
            return 0;
        };
        let Some(key) = KEY.get().copied() else {
            return 0;
        };
        let Ok(saved) = saved_data::require() else {
            return 0;
        };
        if tag == 1 {
            return i32::from(saved.commit(&world, key, &[0]) == Some(true));
        }
        let Some(bytes) = saved.read(&world, key) else {
            return 0;
        };
        let [revision] = bytes.as_slice() else {
            return 0;
        };
        moddedmc_api::info(&format!("native pair archive={revision}"));
        1
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_native_pair");
