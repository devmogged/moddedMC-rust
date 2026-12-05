//! Independent native block owner. Exercises the same contract an add-on uses.
use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry, abi,
    block_tooltips::{self, Context},
    content,
};
use serde_json::json;
use std::{
    collections::HashMap,
    panic::{AssertUnwindSafe, catch_unwind},
};

const ID: &str = "abi_tooltip:machine";
const HIT_ID: &str = "abi_tooltip:hit_machine";

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        block_tooltips::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let content = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for id in [ID, HIT_ID] {
            content.add_block(
                reg,
                &content::Block {
                    id,
                    display_name: "Tooltip Fixture",
                    entity: id,
                    item_model: "minecraft:block/iron_block",
                    states: &[content::State {
                        properties: "",
                        physical: "minecraft:iron_block",
                        model: "minecraft:block/iron_block",
                        rotating_model: "",
                        x: 0,
                        y: 0,
                        orientation: [0.0, 0.0, 0.0, 1.0],
                        shape: &[],
                    }],
                },
                None,
            )?;
        }
        let tooltips =
            block_tooltips::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        // A different owner's block cannot be captured, even if registered earlier.
        if tooltips
            .register(reg, "create:creative_motor", read)
            .is_ok()
        {
            return Err(RegistrationError::InvalidDefinition);
        }
        tooltips.register(reg, ID, read)?;
        tooltips.register(reg, HIT_ID, read_hit)?;
        if tooltips.register(reg, ID, read).is_ok() {
            return Err(RegistrationError::InvalidDefinition);
        }
        moddedmc_api::info("abi_tooltip owner isolation and duplicate rejection PASS");
        Ok(())
    }
}

unsafe extern "C" fn read(context: *const Context, sink: abi::Sink) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: host supplies a borrowed, size-prefixed context.
        let Some(context) = (unsafe { context.as_ref() }) else { return false; };
        if context.size < size_of::<Context>() || context.incarnation == 0 {
            return false;
        }
        // SAFETY: NBT is borrowed for the current callback.
        let Ok(tag) = fastnbt::from_bytes::<HashMap<String, fastnbt::Value>>(unsafe { context.nbt.bytes() }) else {
            return false;
        };
        let value = match tag.get("Value") {
            Some(fastnbt::Value::Int(value)) => *value,
            _ => 0,
        };
        let bytes = json!({
            "icon": "minecraft:clock",
            "lines": [
                {"parts":[{"key":"abi_tooltip.title","fallback":"Independent Machine","color":16777215,"bold":true}]},
                {"indent":1,"parts":[{"text":"Live: "},{"number":value,"color":5636095}]},
                {"indent":1,"parts":[{"text":if context.sneaking {"Sneaking"} else {"Standing"},"color":16755200}]}
            ]
        }).to_string();
        // SAFETY: the sink copies this document during the callback.
        unsafe { block_tooltips::emit(sink, bytes.as_bytes()) }
    })).unwrap_or(false)
}

unsafe extern "C" fn read_hit(context: *const Context, sink: abi::Sink) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the host supplies the original live, size-prefixed callback pointer.
        let Some(hit) = (unsafe { block_tooltips::hit_location(context) }) else {
            return false;
        };
        // SAFETY: a successful hit read established a live prefix.
        let Some(context) = (unsafe { context.as_ref() }) else {
            return false;
        };
        let x = hit.0[0] - f64::from(context.position.x);
        if !(0.0..=1.0).contains(&x) {
            return false;
        }
        let bytes = json!({"lines":[
            {"parts":[{"text": if x < 0.5 {"West half"} else {"East half"}}]},
            {"parts":[{"text":"Hit X: "},{"number":(x * 100.0).round()},{"text":"%"}]}
        ]})
        .to_string();
        // SAFETY: the sink is live and copies synchronously.
        unsafe { block_tooltips::emit(sink, bytes.as_bytes()) }
    }))
    .unwrap_or(false)
}

moddedmc_api::export_mod!(Fixture, id = "abi_tooltip");
