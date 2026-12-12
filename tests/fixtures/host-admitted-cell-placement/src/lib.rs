//! Exercise explicit admitted cell plans independently of Storage.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    block_output::CellEdit,
    content::{self, Block, State},
    interaction::{self, InteractionExtension, PreUseRay},
    multi_entity_cas,
    player_transactions::SlotEdit,
};
use std::collections::HashMap;

const BLOCK: &str = "abi_admitted_cells:cell";

fn place(ctx: &PreUseRay<'_>) -> bool {
    let Some((clicked, 1)) = ctx.block else {
        return false;
    };
    if clicked.y != 104 || clicked.z != 1030 || !(1024..=1027).contains(&clicked.x) {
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
        let state = api.state(BLOCK)?;
        let positions = [origin, secondary];
        let images = positions.map(|pos| {
            fastnbt::to_bytes(&HashMap::from([
                ("id", Value::String(BLOCK.into())),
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
        Some(multi_entity_cas::require_admitted_placement().ok()?.place(
            ctx.world,
            ctx.player,
            &[SlotEdit {
                slot,
                expected: ctx.stack_nbt,
                replacement: &[],
            }],
            &edits,
            None,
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

struct Fixture;
impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        moddedmc_api::entities::require()?;
        multi_entity_cas::require_admitted_placement()?;
        interaction::require()?.require_extension(InteractionExtension::PreUseRay)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        content::require().unwrap().add_block(
            reg,
            &Block {
                id: BLOCK,
                display_name: "Admitted cell fixture",
                entity: BLOCK,
                item_model: "minecraft:item/stone",
                states: &[State {
                    properties: "",
                    physical: "minecraft:stone",
                    model: "minecraft:block/stone",
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0., 0., 0., 1.],
                    shape: &[],
                }],
            },
            None,
        )?;
        interaction::require().unwrap().on_pre_use_ray(reg, place)
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_admitted_cells");
