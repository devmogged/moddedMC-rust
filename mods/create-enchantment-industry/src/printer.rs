//! Fabric CEI 2.5.4 printer, ordinary liquid XP name and enchanted-book printing.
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
const ENCHANTMENTS: &str = "minecraft:stored_enchantments";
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

fn item_is(stack: &Tag, id: &str) -> bool {
    matches!(stack.get("id"), Some(Value::String(actual)) if actual == id)
}

// The released defaults have empty custom-cost and denylist maps. Unknown
// enchantments fail closed until effective registry metadata is exposed.
fn book_cost(template: &Tag) -> Option<i32> {
    if !item_is(template, "minecraft:enchanted_book") {
        return None;
    }
    let enchants = compound(compound(template.get("components"))?.get(ENCHANTMENTS))?;
    let mut total = 0i32;
    for (id, value) in enchants {
        let Value::Int(level @ 1..=255) = value else {
            return None;
        };
        for l in 1..=*level {
            let min = match id.as_str() {
                "minecraft:binding_curse" | "minecraft:vanishing_curse" => 25,
                _ => crate::disenchant::cost(id, l)??,
            };
            let xp = match min {
                30.. => 9 * min - 158,
                15..=29 => 5 * min - 38,
                _ => 2 * min + 7,
            };
            total = total.checked_add(xp)?;
            if total > CAPACITY {
                return None;
            }
        }
    }
    (total > 0).then_some(total)
}

fn template_valid(template: &Tag) -> bool {
    template_name(template).is_some() || book_cost(template).is_some()
}

fn output(template: &Tag, input: &Tag) -> Option<(i32, Tag)> {
    if count(input) <= 0 || !matches!(input.get("id"), Some(Value::String(_))) {
        return None;
    }
    let mut result = one(input.clone());
    let Value::Compound(components) = result
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Tag::new()))
    else {
        return None;
    };
    if let Some(new_name) = template_name(template) {
        if name(input) == Some(new_name) {
            return None;
        }
        components.insert(NAME.into(), new_name.clone());
        return Some((COST, result));
    }
    if !item_is(input, "minecraft:book") {
        return None;
    }
    let cost = book_cost(template)?;
    let enchantments = compound(template.get("components"))?.get(ENCHANTMENTS)?;
    components.insert(ENCHANTMENTS.into(), enchantments.clone());
    result.insert(
        "id".into(),
        Value::String("minecraft:enchanted_book".into()),
    );
    Some((cost, result))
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
    let cost = amount(expected)?;
    actual.insert("amount".into(), Value::Int(cost));
    if &actual != expected || n < cost {
        return None;
    }
    if n == cost {
        content.remove("Fluid");
    } else {
        fluid.insert("amount".into(), Value::Int(n - cost));
    }
    Some(())
}

fn plan(data: &Tag, input: &Tag) -> Option<Tag> {
    let template = compound(data.get(TEMPLATE))?;
    let (cost, result) = output(template, input)?;
    let fluid = fluid(data)?;
    if fluid.get("id") != Some(&Value::String(XP.into())) || amount(fluid)? < cost {
        return None;
    }
    let input = one(input.clone());
    let mut required = fluid.clone();
    required.insert("amount".into(), Value::Int(cost));
    Some(HashMap::from([
        ("Input".into(), Value::Compound(input)),
        ("Template".into(), Value::Compound(template.clone())),
        ("Fluid".into(), Value::Compound(required)),
        ("Result".into(), Value::Compound(result)),
        ("RequiredItemCount".into(), Value::Int(1)),
        ("RequiredFluidAmount".into(), Value::Long(i64::from(cost))),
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
    let eligible = compound(data.get(TEMPLATE))
        .and_then(|template| output(template, &input))
        .is_some();
    if !offer.held {
        if !eligible {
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
        && matches!(
            active.get("RequiredFluidAmount"),
            Some(Value::Long(1..=4000))
        )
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
    if eligible && fluid(&data).is_none_or(|f| f.get("id") == Some(&Value::String(XP.into()))) {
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
        if !template_valid(&held) {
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

    #[test]
    fn book_cost_and_output_use_all_levels_and_preserve_input_components() {
        let template = Tag::from([
            (
                "id".into(),
                Value::String("minecraft:enchanted_book".into()),
            ),
            (
                "components".into(),
                Value::Compound(Tag::from([(
                    ENCHANTMENTS.into(),
                    Value::Compound(Tag::from([
                        ("minecraft:efficiency".into(), Value::Int(2)),
                        ("minecraft:mending".into(), Value::Int(1)),
                    ])),
                )])),
            ),
        ]);
        // Efficiency I: 9, II: 29, Mending I: 87.
        assert_eq!(book_cost(&template), Some(125));
        let input = Tag::from([
            ("id".into(), Value::String("minecraft:book".into())),
            ("count".into(), Value::Int(3)),
            (
                "components".into(),
                Value::Compound(Tag::from([(
                    NAME.into(),
                    Value::String("Input name".into()),
                )])),
            ),
        ]);
        let (cost, result) = output(&template, &input).unwrap();
        assert_eq!(cost, 125);
        assert!(item_is(&result, "minecraft:enchanted_book"));
        assert_eq!(count(&result), 1);
        assert_eq!(name(&result), name(&input));
        assert_eq!(
            compound(result.get("components")).unwrap()[ENCHANTMENTS],
            compound(template.get("components")).unwrap()[ENCHANTMENTS]
        );
        assert!(output(&template, &result).is_none());
    }
}
