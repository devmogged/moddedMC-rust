//! Exercise explicit admitted cell plans independently of Storage.
use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    block_output::{self, ArchiveEdit, CellEdit},
    content::{self, Block, State},
    interaction::{self, InteractionExtension, PreUseRay},
    multi_entity_cas,
    player_transactions::SlotEdit,
    saved_data::{self, Key},
};
use std::{collections::HashMap, sync::OnceLock};

static KEY: OnceLock<Key> = OnceLock::new();

const BLOCK: &str = "abi_admitted_cells:cell";

fn place(ctx: &PreUseRay<'_>) -> bool {
    let Some((clicked, 1)) = ctx.block else {
        return false;
    };
    if clicked.y != 104 || clicked.z != 1030 || !(1024..=1029).contains(&clicked.x) {
        return false;
    }
    let Ok(Value::Compound(stack)) = fastnbt::from_bytes::<Value>(ctx.stack_nbt) else {
        return false;
    };
    if stack.get("id") != Some(&Value::String("minecraft:stick".into()))
        || stack.get("count") != Some(&Value::Int(1))
    {
        return false;
    }
    let origin = Pos { y: 105, ..clicked };
    let secondary = if clicked.x == 1026 {
        Pos {
            x: origin.x - 1,
            z: origin.z - 1,
            ..origin
        }
    } else {
        Pos {
            y: origin.y + 1,
            ..origin
        }
    };
    let mask = match clicked.x {
        1024 => 3,
        1027 => 4, // invalid: outside the two-cell plan
        _ => 1,
    };
    let apply = || {
        let api = content::require().ok()?;
        let air = api.state("minecraft:air")?;
        let id = if clicked.x == 1029 {
            "abi_multibreak:lower"
        } else {
            BLOCK
        };
        let state = api.state(if id == BLOCK {
            "abi_admitted_cells:cell[active=false]"
        } else {
            id
        })?;
        let positions = [origin, secondary];
        let images = positions.map(|pos| {
            fastnbt::to_bytes(&HashMap::from([
                ("id", Value::String(id.into())),
                ("x", Value::Int(pos.x)),
                ("y", Value::Int(pos.y)),
                ("z", Value::Int(pos.z)),
                ("Marker", Value::Int(2091)),
            ]))
        });
        let [Ok(first), Ok(second)] = images else {
            return None;
        };
        let edits = positions
            .into_iter()
            .zip([&first, &second])
            .map(|(position, image)| CellEdit {
                position,
                state: air,
                incarnation: 0,
                expected: None,
                replacement_state: state,
                replacement: Some(image),
            })
            .collect::<Vec<_>>();
        let slot = if ctx.main_hand {
            ctx.player.player_selected_slot()?
        } else {
            40
        };
        let key = *KEY.get()?;
        let before = saved_data::require().ok()?.read(&ctx.world, key);
        let after = clicked.x.to_le_bytes();
        let archive = (clicked.x != 1028).then_some(ArchiveEdit {
            key,
            expected: before.as_deref(),
            replacement: &after,
        });
        Some(multi_entity_cas::require_admitted_placement().ok()?.place(
            ctx.world,
            ctx.player,
            &[SlotEdit {
                slot,
                expected: ctx.stack_nbt,
                replacement: &[],
            }],
            &edits,
            archive,
            mask,
        ))
    };
    moddedmc_api::info(&format!(
        "admitted cells x={} mask={mask} committed={}",
        clicked.x,
        apply().unwrap_or(false)
    ));
    true
}

fn activate(world: content::World<'_>) -> Option<bool> {
    let key = *KEY.get()?;
    let saved = saved_data::require().ok()?;
    let old = saved.read(&world, key)?;
    let archive = || ArchiveEdit {
        key,
        expected: Some(&old),
        replacement: b"paired",
    };
    let api = content::require().ok()?;
    let on = api.state("abi_admitted_cells:cell[active=true]")?;
    let positions = [105, 106].map(|y| Pos {
        x: 1024,
        y,
        z: 1030,
    });
    let [Some(a), Some(b)] = positions.map(|p| world.entity_snapshot(p)) else {
        return None;
    };
    let mut edits = positions
        .into_iter()
        .zip([&a, &b])
        .map(|(position, snapshot)| CellEdit {
            position,
            state: snapshot.state,
            incarnation: snapshot.incarnation,
            expected: Some(&snapshot.nbt),
            replacement_state: on,
            replacement: None,
        })
        .collect::<Vec<_>>();
    let group = multi_entity_cas::require_archived_states().ok()?;
    edits[1].incarnation += 1;
    if group.compare(world, &edits, archive()) {
        return None;
    }
    edits[1].incarnation = b.incarnation;
    edits[1].replacement_state = api.state("abi_multibreak:lower")?;
    if group.compare(world, &edits, archive()) {
        return None;
    }
    edits[1].replacement_state = on;
    if group.compare(
        world,
        &edits,
        ArchiveEdit {
            expected: Some(b"stale"),
            ..archive()
        },
    ) || world.entity_snapshot(positions[0])?.state != a.state
        || saved.read(&world, key)? != old
    {
        return None;
    }
    Some(group.compare(world, &edits, archive()) && saved.read(&world, key)? == b"paired")
}

struct Fixture;
impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        moddedmc_api::entities::require()?;
        saved_data::require()?;
        block_output::require()?.require_protection()?;
        multi_entity_cas::require_admitted_placement()?;
        multi_entity_cas::require_archived_states()?;
        interaction::require()?.require_extension(InteractionExtension::PreUseRay)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let _ = KEY.set(saved_data::require().unwrap().register(reg, "admission")?);
        block_output::require()
            .unwrap()
            .protect(reg, |_, _, _| false)?;
        content::require().unwrap().add_block(
            reg,
            &Block {
                id: BLOCK,
                display_name: "Admitted cell fixture",
                entity: BLOCK,
                item_model: "minecraft:item/stone",
                states: &["active=false", "active=true"].map(|properties| State {
                    properties,
                    physical: "minecraft:stone",
                    model: "minecraft:block/stone",
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0., 0., 0., 1.],
                    shape: &[],
                }),
            },
            None,
        )?;
        reg.add_command("abi_activate_pair", "Toggle both cells", 0)?;
        interaction::require().unwrap().on_pre_use_ray(reg, place)
    }

    fn command(&self, _: u64, command: Command<'_>) -> i32 {
        let passed = content::require()
            .ok()
            .and_then(|api| api.command_world(&command))
            .and_then(activate)
            .unwrap_or(false);
        moddedmc_api::info(&format!("activate protected pair passed={passed}"));
        i32::from(passed)
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_admitted_cells");
