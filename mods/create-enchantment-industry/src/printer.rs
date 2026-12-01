//! Fabric CEI 2.5.4 printer, ordinary liquid XP name-tag printing.
//! Transport owns the input and applies the machine preimage before converting.
use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{Block, Content, Placement, ShapeBox, State},
    interaction::{BlockUseResult, UseBlock},
    services::create_transport::{self, Offer, Proposal, Transport},
};

const ID: &str = "create_enchantment_industry:printer";
const XP: &str = "create_enchantment_industry:experience";
const FACINGS: [&str; 4] = ["north", "east", "south", "west"];
const COST: i32 = 10;
const CAPACITY: i32 = 4000;
const NAME: &str = "minecraft:custom_name";
const TEMPLATE: &str = "PrintingTemplate";
const ACTIVE: &str = "ActivePrinting";
const TICKS: &str = "ProcessingTicks";
type Tag = HashMap<String, Value>;
static CONTENT: OnceLock<Content> = OnceLock::new();
static TRANSPORT: OnceLock<Transport> = OnceLock::new();
static STATES: OnceLock<[Option<u32>; 4]> = OnceLock::new();

pub fn require(c: Content) -> Result<(), InterfaceUnavailable> {
    let _ = CONTENT.set(c);
    let _ = TRANSPORT.set(create_transport::require()?);
    Ok(())
}

fn selector(face: usize) -> String {
    format!("{ID}[facing={}]", FACINGS[face])
}

fn state(face: usize) -> Option<u32> {
    CONTENT.get()?.state(&selector(face))
}

fn kind(id: u32) -> Option<usize> {
    STATES
        .get_or_init(|| std::array::from_fn(state))
        .iter()
        .position(|s| *s == Some(id))
}

pub fn is_state(id: u32) -> bool {
    kind(id).is_some()
}

pub fn place(ctx: Placement<'_>) -> Option<u32> {
    state(((ctx.yaw / 90.).round() as i32).rem_euclid(4) as usize)
}

pub fn register(c: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let properties = FACINGS.map(|f| format!("facing={f}"));
    let states: Vec<_> = properties
        .iter()
        .enumerate()
        .map(|(face, properties)| State {
            properties,
            physical: "minecraft:copper_block",
            model: "create_enchantment_industry:block/printer/block",
            rotating_model: "",
            x: 0,
            y: face as i16 * 90,
            orientation: [0., 0., 0., 1.],
            shape: &[
                ShapeBox {
                    min: [1, 2, 1],
                    max: [15, 14, 15],
                },
                ShapeBox {
                    min: [2, 0, 2],
                    max: [14, 16, 14],
                },
            ],
        })
        .collect();
    c.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Printer",
            entity: ID,
            item_model: "create_enchantment_industry:item/printer",
            states: &states,
        },
        Some(crate::grindstone_machine::place),
    )?;
    let transport = TRANSPORT
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    for face in 0..4 {
        if !transport.declare_state(&selector(face), process) {
            return Err(RegistrationError::InvalidDefinition);
        }
    }
    Ok(())
}

fn compound(value: Option<&Value>) -> Option<&Tag> {
    match value? {
        Value::Compound(tag) => Some(tag),
        _ => None,
    }
}

fn name(stack: &Tag) -> Option<&Value> {
    compound(stack.get("components"))?.get(NAME)
}

fn template_name(stack: &Tag) -> Option<&Value> {
    if stack.get("id") != Some(&Value::String("minecraft:name_tag".into())) {
        return None;
    }
    name(stack)
}

fn count(stack: &Tag) -> i32 {
    match stack.get("count") {
        Some(Value::Int(n)) => *n,
        _ => 0,
    }
}

fn one(mut stack: Tag) -> Tag {
    stack.insert("count".into(), Value::Int(1));
    stack
}

fn fluid(data: &Tag) -> Option<&Tag> {
    let Value::List(segments) = data.get("Tanks")? else {
        return None;
    };
    compound(compound(segments.first())?.get("TankContent")).and_then(|c| compound(c.get("Fluid")))
}

fn amount(fluid: &Tag) -> Option<i32> {
    let Value::Int(n) = fluid.get("amount")? else {
        return None;
    };
    (1..=CAPACITY).contains(n).then_some(*n)
}

fn debit(data: &mut Tag, expected: &Tag) -> Option<()> {
    let Value::List(segments) = data.get_mut("Tanks")? else {
        return None;
    };
    let Value::Compound(segment) = segments.first_mut()? else {
        return None;
    };
    let Value::Compound(content) = segment.get_mut("TankContent")? else {
        return None;
    };
    let Value::Compound(fluid) = content.get_mut("Fluid")? else {
        return None;
    };
    let n = amount(fluid)?;
    let mut actual = fluid.clone();
    actual.insert("amount".into(), Value::Int(COST));
    if &actual != expected || n < COST {
        return None;
    }
    if n == COST {
        content.remove("Fluid");
    } else {
        fluid.insert("amount".into(), Value::Int(n - COST));
    }
    Some(())
}

fn plan(data: &Tag, input: &Tag) -> Option<Tag> {
    let template = compound(data.get(TEMPLATE))?;
    let new_name = template_name(template)?;
    if count(input) <= 0 || input.get("id").is_none() || Some(new_name) == name(input) {
        return None;
    }
    let fluid = fluid(data)?;
    if fluid.get("id") != Some(&Value::String(XP.into())) || amount(fluid)? < COST {
        return None;
    }
    let input = one(input.clone());
    let mut result = input.clone();
    let Value::Compound(components) = result
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Tag::new()))
    else {
        return None;
    };
    components.insert(NAME.into(), new_name.clone());
    let mut required = fluid.clone();
    required.insert("amount".into(), Value::Int(COST));
    Some(HashMap::from([
        ("Input".into(), Value::Compound(input)),
        ("Template".into(), Value::Compound(template.clone())),
        ("Fluid".into(), Value::Compound(required)),
        ("Result".into(), Value::Compound(result)),
        ("RequiredItemCount".into(), Value::Int(1)),
        ("RequiredFluidAmount".into(), Value::Long(i64::from(COST))),
    ]))
}

fn hold(data: &Tag) -> Proposal {
    Proposal::Hold {
        entity: fastnbt::to_bytes(data).ok(),
    }
}

fn process(offer: Offer<'_>) -> Proposal {
    let (Ok(mut data), Ok(input)) = (
        fastnbt::from_bytes::<Tag>(offer.entity),
        fastnbt::from_bytes::<Tag>(offer.stack),
    ) else {
        return Proposal::Pass;
    };
    let template = compound(data.get(TEMPLATE))
        .and_then(template_name)
        .cloned();
    if !offer.held {
        if template.is_none() || name(&input) == template.as_ref() {
            return Proposal::Pass;
        }
        // Release holds a valid input with an empty tank, but passes incompatible fluid.
        return if fluid(&data).is_none_or(|f| f.get("id") == Some(&Value::String(XP.into()))) {
            Proposal::Hold { entity: None }
        } else {
            Proposal::Pass
        };
    }
    if let Some(active) = compound(data.get(ACTIVE)).cloned()
        && compound(active.get("Input")) == Some(&one(input.clone()))
        && count(&input) > 0
        && active.get("RequiredItemCount") == Some(&Value::Int(1))
        && active.get("RequiredFluidAmount") == Some(&Value::Long(i64::from(COST)))
        && let Some(Value::Int(ticks @ 5..=50)) = data.get(TICKS).cloned()
    {
        if ticks > 5 {
            data.insert(TICKS.into(), Value::Int(ticks - 1));
            return hold(&data);
        }
        let Some(required) = compound(active.get("Fluid")) else {
            return Proposal::Pass;
        };
        // Validate the frozen proposal rather than trusting an arbitrary persisted output.
        let mut frozen = data.clone();
        frozen.insert(
            TEMPLATE.into(),
            active
                .get("Template")
                .cloned()
                .unwrap_or(Value::Compound(Tag::new())),
        );
        if plan(&frozen, &input).is_some_and(|expected| expected == active)
            && debit(&mut data, required).is_some()
        {
            data.remove(ACTIVE);
            data.insert(TICKS.into(), Value::Int(-1));
            if let (Ok(entity), Ok(output)) = (
                fastnbt::to_bytes(&data),
                fastnbt::to_bytes(&active["Result"]),
            ) {
                return Proposal::Convert {
                    entity,
                    consumed: 1,
                    outputs: vec![output],
                };
            }
        }
        return Proposal::Hold { entity: None };
    }
    if let Some(active) = plan(&data, &input) {
        data.insert(ACTIVE.into(), Value::Compound(active));
        data.insert(TICKS.into(), Value::Int(50));
        return hold(&data);
    }
    if data.remove(ACTIVE).is_some() {
        data.insert(TICKS.into(), Value::Int(-1));
        return hold(&data);
    }
    if template.is_some()
        && name(&input) != template.as_ref()
        && fluid(&data).is_none_or(|f| f.get("id") == Some(&Value::String(XP.into())))
    {
        Proposal::Hold { entity: None }
    } else {
        Proposal::Pass
    }
}

pub fn use_block(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(facing) = kind(ctx.state) else {
        return BlockUseResult::Pass;
    };
    if !ctx.main_hand
        || ctx.sneaking
        || ctx.face != [2, 5, 3, 4][facing]
        || !ctx.player.is_some_and(|p| p.may_build())
    {
        return BlockUseResult::Pass;
    }
    let [x, y, z] = ctx.hit;
    let horizontal = if matches!(ctx.face, 2 | 3) { x } else { z };
    if (horizontal - 0.5).abs() > 0.25 || (y - 0.5).abs() > 0.25 {
        return BlockUseResult::Pass;
    }
    let Some(old) = ctx.world.entity_snapshot(ctx.position) else {
        return BlockUseResult::Fail;
    };
    let Ok(mut data) = fastnbt::from_bytes::<Tag>(&old.nbt) else {
        return BlockUseResult::Fail;
    };
    if ctx.stack.count() == 0 {
        data.remove(TEMPLATE);
    } else {
        let Some(held) = ctx
            .stack
            .read()
            .and_then(|b| fastnbt::from_bytes::<Tag>(&b).ok())
        else {
            return BlockUseResult::Fail;
        };
        if template_name(&held).is_none() {
            return BlockUseResult::Pass;
        }
        data.insert(TEMPLATE.into(), Value::Compound(one(held)));
    }
    if fastnbt::to_bytes(&data).is_ok_and(|b| ctx.world.compare_entity(ctx.position, &old, &b)) {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn name_proposal_preserves_components_and_exact_cost() {
        let mut data:Tag = fastnbt::from_bytes(&fastnbt::to_bytes(&fastnbt::nbt!({
            "PrintingTemplate":{"id":"minecraft:name_tag","count":1,"components":{"minecraft:custom_name":"Brand"}},
            "Tanks":[{"TankContent":{"Fluid":{"id":XP,"amount":10}}}]
        })).unwrap()).unwrap();
        let input:Tag = fastnbt::from_bytes(&fastnbt::to_bytes(&fastnbt::nbt!({"id":"minecraft:iron_ingot","count":3,"components":{"minecraft:repair_cost":2}})).unwrap()).unwrap();
        let active = plan(&data, &input).unwrap();
        let result = compound(active.get("Result")).unwrap();
        assert_eq!(count(result), 1);
        assert_eq!(name(result), Some(&Value::String("Brand".into())));
        assert_eq!(
            compound(result.get("components")).unwrap()["minecraft:repair_cost"],
            Value::Int(2)
        );
        assert!(plan(&data, result).is_none());
        debit(&mut data, compound(active.get("Fluid")).unwrap()).unwrap();
        assert!(fluid(&data).is_none());
        assert!(plan(&data, &input).is_none());
    }
}
