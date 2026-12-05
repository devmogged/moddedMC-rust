//! Fabric CEI 2.5.4 printer, with default release fluid ingredients.
//! Transport owns the input and applies the machine preimage before converting.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{Block, Content, Placement, ShapeBox, State, World},
    interaction::{BlockUseResult, UseBlock},
    services::create_transport::{
        self, CommittedConversion, Offer, OfferV2, Proposal, ProposalV2, TransportV3,
    },
};

use crate::printer_config::{self, Settings, capacity};

const ID: &str = "create_enchantment_industry:printer";
const XP: &str = "create_enchantment_industry:experience";
const FACINGS: [&str; 4] = ["north", "east", "south", "west"];
const COST: i32 = 10;
const NAME: &str = "minecraft:custom_name";
const ENCHANTMENTS: &str = "minecraft:stored_enchantments";
const WRITTEN_BOOK: &str = "minecraft:written_book_content";
const BANNER_PATTERNS: &str = "minecraft:banner_patterns";
const BLACK_DYE: &str = "create_dragons_plus:black_dye";
const COLORS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];
const TEMPLATE: &str = "PrintingTemplate";
const ACTIVE: &str = "ActivePrinting";
const TICKS: &str = "ProcessingTicks";
type Tag = HashMap<String, Value>;
static CONTENT: OnceLock<Content> = OnceLock::new();
static TRANSPORT: OnceLock<TransportV3> = OnceLock::new();
static STATES: OnceLock<[Option<u32>; 4]> = OnceLock::new();
static TAGS: OnceLock<moddedmc_api::tags::Tags> = OnceLock::new();

pub fn require(c: Content) -> Result<(), InterfaceUnavailable> {
    let _ = CONTENT.set(c);
    let _ = TRANSPORT.set(create_transport::require_v3()?);
    if let Ok(tags) = moddedmc_api::tags::require() {
        let _ = TAGS.set(tags);
    }
    crate::printer_recipes::require()?;
    crate::printer_visuals::require()?;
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
        if !transport.declare_state(&selector(face), process_v3, committed) {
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

fn book_cost(template: &Tag) -> Option<i32> {
    book_cost_with(template, printer_config::get())
}

fn book_cost_with(template: &Tag, settings: Settings) -> Option<i32> {
    book_plan(template, settings).map(|(cost, _)| cost)
}

fn book_plan(template: &Tag, settings: Settings) -> Option<(i32, Tag)> {
    let costs = crate::data_maps::printing_costs()?;
    book_plan_with(
        template,
        settings,
        &|id, level| {
            costs
                .get(id)?
                .iter()
                .find(|(l, _)| *l == level)
                .map(|(_, cost)| *cost)
        },
        &|id| {
            TAGS.get().is_some_and(|tags| {
                tags.contains(
                    "enchantment",
                    "create_enchantment_industry:printer/deny",
                    id,
                )
            })
        },
    )
}

fn book_plan_with(
    template: &Tag,
    settings: Settings,
    custom_cost: &impl Fn(&str, i32) -> Option<i32>,
    denied: &impl Fn(&str) -> bool,
) -> Option<(i32, Tag)> {
    if !item_is(template, "minecraft:enchanted_book") {
        return None;
    }
    let enchants = compound(compound(template.get("components"))?.get(ENCHANTMENTS))?;
    let registry = crate::effective_enchantments::entries()?;
    let mut total = 0i32;
    let mut copied = Tag::new();
    for (id, value) in enchants {
        let Value::Int(level @ 1..=255) = value else {
            return None;
        };
        let entry = crate::effective_enchantments::get(&registry, id)?;
        if denied(id) {
            if settings.denylist_stop_copying {
                return None;
            }
            continue;
        }
        copied.insert(id.clone(), value.clone());
        // The first exact-level custom price replaces the complete default
        // cost, and bypasses the global fallback multiplier.
        if let Some(cost) = custom_cost(id, *level) {
            total = total.checked_add(cost)?;
            if total > settings.capacity {
                return None;
            }
            continue;
        }
        let mut enchantment_cost = 0i32;
        for l in 1..=*level {
            let min = crate::effective_enchantments::minimum_cost(entry, l);
            let xp = match min {
                30.. => min.checked_mul(9)?.checked_sub(158)?,
                15..=29 => min.checked_mul(5)?.checked_sub(38)?,
                0..=14 => min.checked_mul(2)?.checked_add(7)?,
                _ => return None,
            };
            enchantment_cost = enchantment_cost.checked_add(xp)?;
        }
        // The released fallback multiplies and truncates each enchantment's
        // complete cost, not every level and not the sum of all enchantments.
        let scaled = (f64::from(enchantment_cost) * settings.enchantment_cost_multiplier) as i32;
        total = total.checked_add(scaled)?;
        if total > settings.capacity {
            return None;
        }
    }
    (total > 0 && !copied.is_empty()).then_some((total, copied))
}

fn template_valid(template: &Tag) -> bool {
    template_name(template).is_some()
        || book_cost(template).is_some()
        || written_book(template).is_some()
        || copy_template(template)
        || banner_pattern(template).is_some()
        || package(template)
        || item_is(template, "create:schematic")
        || recipe_template(template)
}

// Registry fallback is only considered if no built-in provider claimed the
// template (a provider's explicit error does not fall through).
fn recipe_template(template: &Tag) -> bool {
    count(template) > 0
        && matches!(template.get("id"), Some(Value::String(id)) if id != "minecraft:air")
        && !package(template)
        && !copy_item(template)
        && !item_is(template, "create:schematic")
        && !banner(template)
        && !item_is(template, "minecraft:written_book")
        && !item_is(template, "minecraft:enchanted_book")
        && template_name(template).is_none()
}

fn component<'a>(stack: &'a Tag, key: &str) -> Option<&'a Value> {
    compound(stack.get("components"))?.get(key)
}

// The exact Fabric package IDs are also registered by Create's native
// logistics_package.rs. Its saved payload lives under minecraft:custom_data.
const PACKAGE_STYLES: [&str; 14] = [
    "cardboard_package_12x12",
    "cardboard_package_10x12",
    "cardboard_package_10x8",
    "cardboard_package_12x10",
    "rare_creeper_package",
    "rare_darcy_package",
    "rare_evan_package",
    "rare_jinx_package",
    "rare_kryppers_package",
    "rare_simi_package",
    "rare_starlotte_package",
    "rare_thunder_package",
    "rare_up_package",
    "rare_vector_package",
];
const PACKAGE_DATA: &str = "create:package";
const PACKAGE_ADDRESS: &str = "package_address";
const CUSTOM_DATA: &str = "minecraft:custom_data";

fn package(stack: &Tag) -> bool {
    let Some(Value::String(id)) = stack.get("id") else {
        return false;
    };
    id.strip_prefix("create:")
        .is_some_and(|style| PACKAGE_STYLES.contains(&style))
}

fn package_address(stack: &Tag) -> &str {
    let Some(Value::String(address)) = compound(component(stack, CUSTOM_DATA))
        .and_then(|custom| compound(custom.get(PACKAGE_DATA)))
        .and_then(|data| data.get(PACKAGE_ADDRESS))
    else {
        return "";
    };
    address
}

fn set_package_address(components: &mut Tag, address: &str) -> Option<()> {
    let Value::Compound(custom) = components
        .entry(CUSTOM_DATA.into())
        .or_insert_with(|| Value::Compound(Tag::new()))
    else {
        return None;
    };
    let Value::Compound(data) = custom
        .entry(PACKAGE_DATA.into())
        .or_insert_with(|| Value::Compound(Tag::new()))
    else {
        return None;
    };
    data.insert(PACKAGE_ADDRESS.into(), Value::String(address.into()));
    Some(())
}

fn written_book(template: &Tag) -> Option<(i32, Tag)> {
    written_book_with(template, printer_config::get())
}

fn written_book_with(template: &Tag, settings: Settings) -> Option<(i32, Tag)> {
    if !item_is(template, "minecraft:written_book") {
        return None;
    }
    let mut content = compound(component(template, WRITTEN_BOOK))?.clone();
    let Value::List(pages) = content.get("pages")? else {
        return None;
    };
    // The released data map costs 10 mB black dye per page.
    let cost = i32::try_from(pages.len()).ok()?.checked_mul(10)?;
    if !(1..=settings.capacity).contains(&cost) {
        return None;
    }
    let generation = match content.get("generation") {
        Some(Value::Int(value)) if *value >= 0 => *value,
        None => 0,
        _ => return None,
    };
    let generation = generation.saturating_add(settings.generation_change).max(0);
    if generation > 2 {
        return None;
    }
    content.insert("generation".into(), Value::Int(generation));
    Some((cost, content))
}

fn copy_item(stack: &Tag) -> bool {
    // These are the native counterparts of the release's SupportsItemCopying
    // implementations. SchematicItemCopying is a distinct built-in case.
    [
        "create:filter",
        "create:attribute_filter",
        "create:package_filter",
        "create:clipboard",
        "create:schedule",
    ]
    .iter()
    .any(|id| item_is(stack, id))
}

fn has_item_data(stack: &Tag) -> bool {
    compound(stack.get("components")).is_some_and(|parts| !parts.is_empty())
}

fn copy_template(stack: &Tag) -> bool {
    // The Fabric SupportsItemCopying default uses hasNbt(), not a specific
    // filter or schedule field. Explicit native stack components represent it.
    copy_item(stack) && has_item_data(stack)
}

fn banner(stack: &Tag) -> bool {
    let Some(Value::String(id)) = stack.get("id") else {
        return false;
    };
    id.strip_prefix("minecraft:")
        .and_then(|path| path.strip_suffix("_banner"))
        .is_some_and(|color| COLORS.contains(&color))
}

fn patterns(stack: &Tag) -> Option<&[Value]> {
    match component(stack, BANNER_PATTERNS) {
        None => Some(&[]),
        Some(Value::List(layers)) => Some(layers),
        _ => None,
    }
}

fn layer_pattern(layer: &Value) -> Option<&str> {
    let Value::String(pattern) = compound(Some(layer))?.get("pattern")? else {
        return None;
    };
    Some(pattern.strip_prefix("minecraft:").unwrap_or(pattern))
}

fn banner_pattern(template: &Tag) -> Option<&str> {
    if !banner(template) {
        return None;
    }
    let [layer] = patterns(template)? else {
        return None;
    };
    let pattern = layer_pattern(layer)?;
    // Legacy BannerPattern.byHash only accepts patterns known to that release.
    // Newer/custom banner patterns lack an unambiguous 1.20.1 hash mapping.
    [
        "base",
        "square_bottom_left",
        "square_bottom_right",
        "square_top_left",
        "square_top_right",
        "stripe_bottom",
        "stripe_top",
        "stripe_left",
        "stripe_right",
        "stripe_center",
        "stripe_middle",
        "stripe_downright",
        "stripe_downleft",
        "small_stripes",
        "cross",
        "straight_cross",
        "triangle_bottom",
        "triangle_top",
        "triangles_bottom",
        "triangles_top",
        "diagonal_left",
        "diagonal_up_right",
        "diagonal_up_left",
        "diagonal_right",
        "circle",
        "rhombus",
        "half_vertical",
        "half_horizontal",
        "half_vertical_right",
        "half_horizontal_bottom",
        "border",
        "curly_border",
        "gradient",
        "gradient_up",
        "bricks",
        "globe",
        "creeper",
        "skull",
        "flower",
        "mojang",
        "piglin",
    ]
    .contains(&pattern)
    .then_some(pattern)
}

fn dye_color(fluid: &str) -> Option<&'static str> {
    // CEIDyeFluids.color uses CDP DyeFluidType, not merely a dye tag.
    let path = fluid.strip_prefix("create_dragons_plus:")?;
    let color = path
        .strip_prefix("flowing_")
        .unwrap_or(path)
        .strip_suffix("_dye")?;
    COLORS.into_iter().find(|known| *known == color)
}

fn black_ink(fluid: &str) -> bool {
    // The two non-banner modes use the release's #c:dyes/black data map;
    // unlike banner printing they do not require a CDP DyeFluidType.
    dye_color(fluid) == Some("black")
        || TAGS
            .get()
            .is_some_and(|tags| tags.contains("fluid", "c:dyes/black", fluid))
}

// Exact Fabric 2.5.4 printing/custom_name data maps. The source replaces
// the root Style with the dye's style, leaving child components intact.
fn printed_name(name: &Value, fluid: &str) -> Option<(i32, Value)> {
    if fluid == XP {
        return Some((COST, name.clone()));
    }
    const RGB: [&str; 16] = [
        "#FFFFFF", "#FF681F", "#FF00FF", "#9AC0CD", "#FFFF00", "#BFFF00", "#FF69B4", "#808080",
        "#D3D3D3", "#00FFFF", "#A020F0", "#0000FF", "#8B4513", "#00FF00", "#FF0000", "#000000",
    ];
    let native_color = dye_color(fluid);
    let tags = TAGS.get();
    if native_color.is_none() && !tags.is_some_and(|tags| tags.contains("fluid", "c:dyes", fluid)) {
        return None;
    }
    let color = COLORS
        .iter()
        .position(|color| {
            tags.is_some_and(|tags| tags.contains("fluid", &format!("c:dyes/{color}"), fluid))
        })
        .or_else(|| COLORS.iter().position(|color| Some(*color) == native_color));
    let Some(color) = color else {
        return Some((250, name.clone()));
    };
    let mut component = match name {
        Value::String(text) => Tag::from([("text".into(), Value::String(text.clone()))]),
        Value::Compound(component) => component.clone(),
        _ => return None,
    };
    for key in [
        "color",
        "bold",
        "italic",
        "underlined",
        "strikethrough",
        "obfuscated",
        "font",
        "insertion",
        "click_event",
        "hover_event",
        "shadow_color",
    ] {
        component.remove(key);
    }
    component.insert("color".into(), Value::String(RGB[color].into()));
    Some((250, Value::Compound(component)))
}

fn default_fluid(template: &Tag) -> &str {
    if template_name(template).is_some() || book_cost(template).is_some() {
        XP
    } else {
        BLACK_DYE
    }
}

fn output(template: &Tag, input: &Tag, fluid_id: &str) -> Option<(i32, Tag)> {
    if count(input) <= 0 || !matches!(input.get("id"), Some(Value::String(_))) {
        return None;
    }
    if recipe_template(template) {
        return crate::printer_recipes::find(template, input, Some(fluid_id));
    }
    // Fabric CopyPrintingBehaviour.SchematicItemCopying overrides createCopy:
    // copyWithCount(1) of the source including every component. Create owns
    // the actual schematic item registration; CEI never synthesizes it.
    if item_is(template, "create:schematic") {
        return (item_is(input, "create:empty_schematic") && black_ink(fluid_id))
            .then(|| (10, one(template.clone())));
    }
    let mut result = one(input.clone());
    let Value::Compound(components) = result
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Tag::new()))
    else {
        return None;
    };
    // AddressPrintingBehaviour wins over PackagePatternPrintingBehaviour
    // when the ghost package has a nonempty address.
    if package(template) {
        if !package(input) || !black_ink(fluid_id) {
            return None;
        }
        let address = package_address(template);
        if !address.is_empty() {
            set_package_address(components, address)?;
            return Some((10, result));
        }
        if input.get("id") == template.get("id") {
            return None;
        }
        result.insert("id".into(), template.get("id")?.clone());
        return Some((100, result));
    }
    if copy_template(template) {
        if !black_ink(fluid_id) || input.get("id") != template.get("id") || has_item_data(input) {
            return None;
        }
        let mut result = one(template.clone());
        // Fabric ItemCopyingRecipe.SupportsItemCopying.createCopy removes Enchantments.
        if let Some(Value::Compound(parts)) = result.get_mut("components") {
            parts.remove("minecraft:enchantments");
        }
        return Some((10, result));
    }
    if let Some(new_name) = template_name(template) {
        let (cost, new_name) = printed_name(new_name, fluid_id)?;
        if name(input) == Some(&new_name) {
            return None;
        }
        components.insert(NAME.into(), new_name);
        return Some((cost, result));
    }
    if let Some((cost, content)) = written_book(template) {
        if !item_is(input, "minecraft:book") || !black_ink(fluid_id) {
            return None;
        }
        components.insert(WRITTEN_BOOK.into(), Value::Compound(content));
        result.insert("id".into(), Value::String("minecraft:written_book".into()));
        return Some((cost, result));
    }
    if let Some(pattern) = banner_pattern(template) {
        if !banner(input) {
            return None;
        }
        let mut layers = patterns(input)?.to_vec();
        // The source rejects only a matching final layer, irrespective of color.
        if layers.last().and_then(layer_pattern) == Some(pattern) {
            return None;
        }
        let color = dye_color(fluid_id)?;
        layers.push(Value::Compound(Tag::from([
            (
                "pattern".into(),
                Value::String(format!("minecraft:{pattern}")),
            ),
            ("color".into(), Value::String(color.into())),
        ])));
        components.insert(BANNER_PATTERNS.into(), Value::List(layers));
        return Some((100, result));
    }
    if fluid_id != XP || !item_is(input, "minecraft:book") {
        return None;
    }
    let (cost, enchantments) = book_plan(template, printer_config::get())?;
    components.insert(ENCHANTMENTS.into(), Value::Compound(enchantments));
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

pub(super) fn fluid(data: &Tag) -> Option<&Tag> {
    let Value::List(segments) = data.get("Tanks")? else {
        return None;
    };
    compound(compound(segments.first())?.get("TankContent")).and_then(|c| compound(c.get("Fluid")))
}

pub(super) fn amount(fluid: &Tag) -> Option<i32> {
    let Value::Int(n) = fluid.get("amount")? else {
        return None;
    };
    (1..=capacity()).contains(n).then_some(*n)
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
    let fluid = fluid(data)?;
    let Value::String(fluid_id) = fluid.get("id")? else {
        return None;
    };
    let (cost, result) = output(template, input, fluid_id)?;
    if amount(fluid)? < cost {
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

fn process_v3(offer: OfferV2<'_>) -> ProposalV2 {
    ProposalV2::Standard(process(offer.base))
}

fn printing_criterion(active: &Tag) -> Option<&'static str> {
    use crate::advancements::*;
    let template = compound(active.get("Template"))?;
    let result = compound(active.get("Result"))?;
    // Released awardPrintingAdvancements orders the behavior checks before
    // and after the result item checks exactly like this.
    if template_name(template).is_some() {
        Some(BRAND)
    } else if item_is(result, "minecraft:written_book") {
        Some(MASTERPIECE)
    } else if item_is(result, "minecraft:enchanted_book") {
        Some(MYSTERY)
    } else if package(template) {
        Some(if package_address(template).is_empty() {
            AESTHETICS
        } else {
            SUPPLY_CHAIN
        })
    } else {
        None
    }
}

type PendingCriteria = HashMap<usize, Vec<([u8; 16], &'static str)>>;
static PENDING_CRITERIA: LazyLock<Mutex<PendingCriteria>> = LazyLock::new(Mutex::default);

fn committed(event: CommittedConversion<'_>) {
    if event.consumed != 1 {
        return;
    }
    let Ok(data) = fastnbt::from_bytes::<Tag>(event.before) else {
        return;
    };
    let (Some(owner), Some(criterion)) = (
        crate::advancements::owner(&data),
        compound(data.get(ACTIVE)).and_then(printing_criterion),
    ) else {
        return;
    };
    // Create still owns its transport lock: only copy the committed event.
    PENDING_CRITERIA
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(event.world_id)
        .or_default()
        .push((owner, criterion));
}

pub(super) fn flush_criteria(world: World<'_>) {
    let pending = PENDING_CRITERIA
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&world.id());
    for (owner, criterion) in pending.into_iter().flatten() {
        crate::advancements::fire_uuid(world, &owner, criterion);
    }
}

fn process(offer: Offer<'_>) -> Proposal {
    let (Ok(mut data), Ok(input)) = (
        fastnbt::from_bytes::<Tag>(offer.entity),
        fastnbt::from_bytes::<Tag>(offer.stack),
    ) else {
        return Proposal::Pass;
    };
    let eligible = compound(data.get(TEMPLATE)).is_some_and(|template| {
        let id = match fluid(&data) {
            Some(f) => match f.get("id") {
                Some(Value::String(id)) => id.as_str(),
                _ => return false,
            },
            None if recipe_template(template) => {
                return count(&input) > 0
                    && crate::printer_recipes::find(template, &input, None).is_some();
            }
            None => default_fluid(template),
        };
        output(template, &input, id).is_some()
    });
    if !offer.held {
        if !eligible {
            return Proposal::Pass;
        }
        // Release holds a valid input with an empty tank, but passes incompatible fluid.
        return Proposal::Hold { entity: None };
    }
    if let Some(active) = compound(data.get(ACTIVE)).cloned()
        && compound(active.get("Input")) == Some(&one(input.clone()))
        && count(&input) > 0
        && active.get("RequiredItemCount") == Some(&Value::Int(1))
        && matches!(
            active.get("RequiredFluidAmount"),
            Some(Value::Long(n)) if (1..=i64::from(capacity())).contains(n)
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
    if eligible {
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
    fn committed_conversion_awards_only_released_modes_to_saved_owner() {
        use crate::advancements::*;
        let cases = [
            (
                stack(
                    "minecraft:name_tag",
                    tag(fastnbt::nbt!({"minecraft:custom_name": "Brand"})),
                ),
                "minecraft:written_book",
                Some(BRAND),
            ),
            (
                stack("minecraft:written_book", Tag::new()),
                "minecraft:written_book",
                Some(MASTERPIECE),
            ),
            (
                stack("minecraft:enchanted_book", Tag::new()),
                "minecraft:enchanted_book",
                Some(MYSTERY),
            ),
            (
                stack("create:rare_vector_package", Tag::new()),
                "create:rare_vector_package",
                Some(AESTHETICS),
            ),
            (
                stack(
                    "create:cardboard_package_10x8",
                    tag(
                        fastnbt::nbt!({"minecraft:custom_data": {"create:package": {"package_address": "Depot"}}}),
                    ),
                ),
                "create:rare_vector_package",
                Some(SUPPLY_CHAIN),
            ),
            (
                stack("create:schematic", Tag::new()),
                "create:schematic",
                None,
            ),
        ];
        let world_id = usize::MAX;
        let mut expected = Vec::new();
        for (template, result, criterion) in cases {
            let active = Tag::from([
                ("Template".into(), Value::Compound(template)),
                ("Result".into(), Value::Compound(stack(result, Tag::new()))),
            ]);
            assert_eq!(printing_criterion(&active), criterion);
            let owner = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
            let data = Tag::from([
                (
                    "Owner".into(),
                    Value::IntArray(fastnbt::IntArray::new(vec![
                        0x00010203, 0x04050607, 0x08090a0b, 0x0c0d0e0f,
                    ])),
                ),
                (ACTIVE.into(), Value::Compound(active)),
            ]);
            let before = fastnbt::to_bytes(&data).unwrap();
            for consumed in [0, 2, 1] {
                committed(CommittedConversion {
                    world_id,
                    position: moddedmc_api::Pos { x: 0, y: 0, z: 0 },
                    state: 1,
                    incarnation: 1,
                    consumed,
                    before: &before,
                });
            }
            if let Some(criterion) = criterion {
                expected.push((owner, criterion));
            }
        }
        assert_eq!(
            PENDING_CRITERIA.lock().unwrap().remove(&world_id).unwrap(),
            expected
        );
    }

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
    fn dye_name_uses_released_rgb_cost_and_replaces_only_root_style() {
        let original = Value::Compound(Tag::from([
            ("text".into(), Value::String("Brand".into())),
            ("bold".into(), Value::Byte(1)),
            (
                "extra".into(),
                Value::List(vec![Value::String(" child".into())]),
            ),
        ]));
        let (cost, printed) = printed_name(&original, "create_dragons_plus:red_dye").unwrap();
        assert_eq!(cost, 250);
        let Value::Compound(printed) = printed else {
            panic!("styled text")
        };
        assert_eq!(printed["text"], Value::String("Brand".into()));
        assert_eq!(printed["color"], Value::String("#FF0000".into()));
        assert_eq!(
            printed["extra"],
            Value::List(vec![Value::String(" child".into())])
        );
        assert!(!printed.contains_key("bold"));
        assert_eq!(printed_name(&original, XP), Some((10, original.clone())));
        assert!(printed_name(&original, "minecraft:water").is_none());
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
        let mut settings = printer_config::get();
        settings.enchantment_cost_multiplier = 1.25;
        // Truncate 38 * 1.25 and 87 * 1.25 separately: 47 + 108.
        assert_eq!(book_cost_with(&template, settings), Some(155));
        settings.enchantment_cost_multiplier = 40.0;
        settings.capacity = 6000;
        assert_eq!(book_cost_with(&template, settings), Some(5000));
        settings.capacity = 4000;
        assert_eq!(book_cost_with(&template, settings), None);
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
        let (cost, result) = output(&template, &input, XP).unwrap();
        assert_eq!(cost, 125);
        assert!(item_is(&result, "minecraft:enchanted_book"));
        assert_eq!(count(&result), 1);
        assert_eq!(name(&result), name(&input));
        assert_eq!(
            compound(result.get("components")).unwrap()[ENCHANTMENTS],
            compound(template.get("components")).unwrap()[ENCHANTMENTS]
        );
        assert!(output(&template, &result, XP).is_none());
    }

    fn tag(value: Value) -> Tag {
        let Value::Compound(data) = value else {
            panic!("expected compound")
        };
        data
    }
    #[test]
    fn book_cost_resolves_custom_enchantments_including_curses() {
        let template = tag(fastnbt::nbt!({
            "id":"minecraft:enchanted_book","count":1i32,
            "components":{"minecraft:stored_enchantments":{"cei_test:ordinary":2i32,"cei_test:curse":1i32}}
        }));
        // Ordinary I: 21, II: 27, curse I: 15.
        assert_eq!(book_cost(&template), Some(63));
        let unknown = tag(fastnbt::nbt!({
            "id":"minecraft:enchanted_book","count":1i32,
            "components":{"minecraft:stored_enchantments":{"cei_test:unknown":1i32}}
        }));
        assert_eq!(book_cost(&unknown), None);
    }

    #[test]
    fn book_custom_price_and_denylist_filter_the_actual_result() {
        let template = tag(fastnbt::nbt!({
            "id":"minecraft:enchanted_book","count":1i32,
            "components":{"minecraft:stored_enchantments":{"minecraft:efficiency":2i32,"minecraft:mending":1i32}}
        }));
        let mut settings = printer_config::get();
        settings.enchantment_cost_multiplier = 2.0;
        let price = |id: &str, level| (id == "minecraft:efficiency" && level == 2).then_some(53);
        let deny = |id: &str| id == "minecraft:mending";
        assert!(book_plan_with(&template, settings, &price, &deny).is_none());
        settings.denylist_stop_copying = false;
        let (cost, result) = book_plan_with(&template, settings, &price, &deny).unwrap();
        assert_eq!(cost, 53);
        assert_eq!(
            result,
            Tag::from([("minecraft:efficiency".into(), Value::Int(2))])
        );
        assert!(book_plan_with(&template, settings, &price, &|_| true).is_none());
        assert_eq!(
            book_plan_with(&template, settings, &price, &|_| false)
                .unwrap()
                .0,
            53 + 174
        );
    }

    fn stack(id: &str, components: Tag) -> Tag {
        Tag::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(1)),
            ("components".into(), Value::Compound(components)),
        ])
    }

    fn machine(template: &Tag, id: &str, amount: i32) -> Tag {
        tag(fastnbt::nbt!({
            "PrintingTemplate": template.clone(),
            "Tanks": [{"TankContent": {"Fluid": {"id": id, "amount": amount}}}]
        }))
    }

    #[test]
    fn written_book_copies_pages_author_title_and_resets_generation() {
        let content = tag(fastnbt::nbt!({
            "title": "Manual", "author": "Alex", "generation": 2,
            "resolved": 1i8, "pages": ["First", "Second"]
        }));
        let template = stack(
            "minecraft:written_book",
            Tag::from([
                (WRITTEN_BOOK.into(), Value::Compound(content.clone())),
                (NAME.into(), Value::String("Template only".into())),
            ]),
        );
        let input = stack(
            "minecraft:book",
            Tag::from([(NAME.into(), Value::String("Input".into()))]),
        );
        assert!(template_valid(&template));
        let mut settings = printer_config::get();
        settings.generation_change = 1;
        assert!(written_book_with(&template, settings).is_none());
        settings.generation_change = -1;
        assert_eq!(
            written_book_with(&template, settings).unwrap().1["generation"],
            Value::Int(1)
        );
        assert!(output(&template, &input, XP).is_none());
        assert!(plan(&machine(&template, BLACK_DYE, 19), &input).is_none());
        let mut data = machine(&template, BLACK_DYE, 21);
        let active = plan(&data, &input).unwrap();
        let result = compound(active.get("Result")).unwrap();
        let mut expected = content;
        expected.insert("generation".into(), Value::Int(0));
        assert!(item_is(result, "minecraft:written_book"));
        assert_eq!(
            component(result, WRITTEN_BOOK),
            Some(&Value::Compound(expected))
        );
        assert_eq!(name(result), name(&input));
        debit(&mut data, compound(active.get("Fluid")).unwrap()).unwrap();
        assert_eq!(amount(fluid(&data).unwrap()), Some(1));
        assert!(output(&template, result, BLACK_DYE).is_none());
        let empty = stack(
            "minecraft:written_book",
            Tag::from([(WRITTEN_BOOK.into(), fastnbt::nbt!({"pages": []}))]),
        );
        assert!(!template_valid(&empty));
    }

    #[test]
    fn copies_only_blank_same_create_item_and_strips_applied_enchantment() {
        for id in [
            "create:filter",
            "create:attribute_filter",
            "create:package_filter",
            "create:clipboard",
            "create:schedule",
        ] {
            let original = stack(
                id,
                tag(fastnbt::nbt!({
                    "minecraft:custom_data": {"Marker": 17},
                    "minecraft:custom_name": "Original",
                    "minecraft:enchantments": {"minecraft:unbreaking": 1}
                })),
            );
            let blank = stack(id, Tag::new());
            assert!(!template_valid(&blank));
            assert!(output(&original, &original, BLACK_DYE).is_none());
            assert!(output(&original, &blank, "create_dragons_plus:red_dye").is_none());
            assert!(output(&original, &stack("minecraft:paper", Tag::new()), BLACK_DYE).is_none());
            let (cost, result) = output(&original, &blank, BLACK_DYE).unwrap();
            assert_eq!(cost, 10);
            assert_eq!(count(&result), 1);
            assert_eq!(
                component(&result, "minecraft:custom_data"),
                component(&original, "minecraft:custom_data")
            );
            assert_eq!(name(&result), name(&original));
            assert!(component(&result, "minecraft:enchantments").is_none());
        }
    }

    #[test]
    fn schematic_copy_preserves_all_payload_and_only_accepts_empty_schematic() {
        let schematic = stack(
            "create:schematic",
            tag(fastnbt::nbt!({
                "minecraft:custom_data": {
                    "Owner": "Alex", "File": "factory.nbt", "Deployed": 1i8,
                    "Anchor": {"X": 1, "Y": 64, "Z": -3},
                    "Rotation": "CLOCKWISE_90", "Mirror": "NONE",
                    "Bounds": {"X": 12, "Y": 8, "Z": 14}
                },
                "minecraft:custom_name": "Factory",
                "minecraft:enchantments": {"minecraft:unbreaking": 1}
            })),
        );
        let blank = stack("create:empty_schematic", Tag::new());
        assert!(template_valid(&schematic));
        assert!(output(&schematic, &schematic, BLACK_DYE).is_none());
        assert!(output(&schematic, &blank, XP).is_none());
        assert_eq!(
            output(&schematic, &blank, BLACK_DYE),
            Some((10, schematic.clone()))
        );
    }

    fn banner_layer(pattern: &str, color: &str) -> Value {
        fastnbt::nbt!({"pattern": pattern, "color": color})
    }

    #[test]
    fn package_address_printing_preserves_style_contents_and_order() {
        let template = stack(
            "create:rare_creeper_package",
            tag(fastnbt::nbt!({
                "minecraft:custom_data": {"create:package": {"package_address": "Depot B"}}
            })),
        );
        let input = stack(
            "create:cardboard_package_10x12",
            tag(fastnbt::nbt!({
                "minecraft:custom_data": {"create:package": {
                    "package_address": "Depot A",
                    "package_contents": [{"slot": 3, "item": {"id": "minecraft:diamond", "count": 7}}],
                    "package_order_data": {"OrderId": 42}
                }, "Marker": 7},
                "minecraft:custom_name": "Cargo"
            })),
        );
        assert!(template_valid(&template));
        assert!(output(&template, &input, XP).is_none());
        assert!(output(&template, &stack("minecraft:paper", Tag::new()), BLACK_DYE).is_none());
        assert!(plan(&machine(&template, BLACK_DYE, 9), &input).is_none());
        let (cost, result) = output(&template, &input, BLACK_DYE).unwrap();
        assert_eq!(cost, 10);
        assert_eq!(package_address(&result), "Depot B");
        let mut expected = input.clone();
        let Value::Compound(parts) = expected.get_mut("components").unwrap() else {
            panic!("expected components");
        };
        set_package_address(parts, "Depot B").unwrap();
        assert_eq!(result, expected);
        // The released address mode accepts any package, even already addressed.
        assert!(output(&template, &result, BLACK_DYE).is_some());
    }

    #[test]
    fn package_pattern_printing_transmutes_only_style() {
        let template = stack(
            "create:rare_vector_package",
            tag(fastnbt::nbt!({
                "minecraft:custom_data": {"create:package": {
                    "package_contents": [{"slot": 0, "item": {"id": "minecraft:paper", "count": 1}}]
                }}
            })),
        );
        let input = stack(
            "create:cardboard_package_10x8",
            tag(fastnbt::nbt!({
                "minecraft:custom_data": {"create:package": {
                    "package_address": "Factory A",
                    "package_contents": [{"slot": 8, "item": {"id": "minecraft:iron_ingot", "count": 2}}],
                    "package_order_data": {"OrderId": 43}
                }}
            })),
        );
        assert!(template_valid(&template));
        assert!(output(&template, &template, BLACK_DYE).is_none());
        assert!(output(&template, &input, "create_dragons_plus:red_dye").is_none());
        assert!(plan(&machine(&template, BLACK_DYE, 99), &input).is_none());
        let mut data = machine(&template, BLACK_DYE, 100);
        let active = plan(&data, &input).unwrap();
        let mut expected = input;
        expected.insert("id".into(), template["id"].clone());
        assert_eq!(compound(active.get("Result")), Some(&expected));
        debit(&mut data, compound(active.get("Fluid")).unwrap()).unwrap();
        assert!(fluid(&data).is_none());
    }

    #[test]
    fn banner_uses_dye_color_and_rejects_only_repeated_last_pattern() {
        let cross = banner_layer("minecraft:cross", "white");
        let stripe = banner_layer("minecraft:stripe_bottom", "black");
        let template = stack(
            "minecraft:white_banner",
            Tag::from([(BANNER_PATTERNS.into(), Value::List(vec![cross.clone()]))]),
        );
        let input = stack(
            "minecraft:blue_banner",
            Tag::from([
                (
                    BANNER_PATTERNS.into(),
                    Value::List(vec![cross.clone(), stripe.clone()]),
                ),
                (NAME.into(), Value::String("Banner".into())),
            ]),
        );
        assert!(template_valid(&template));
        assert!(!template_valid(&input));
        assert!(output(&template, &input, XP).is_none());
        assert!(output(&template, &input, "minecraft:water").is_none());
        let (cost, result) = output(&template, &input, "create_dragons_plus:red_dye").unwrap();
        assert_eq!(cost, 100);
        assert!(item_is(&result, "minecraft:blue_banner"));
        assert_eq!(name(&result), name(&input));
        assert_eq!(
            patterns(&result),
            Some([cross, stripe, banner_layer("minecraft:cross", "red")].as_slice())
        );
        assert!(output(&template, &result, BLACK_DYE).is_none());
        let bare = stack(
            "minecraft:black_banner",
            Tag::from([(
                BANNER_PATTERNS.into(),
                Value::List(vec![banner_layer("cross", "black")]),
            )]),
        );
        assert!(output(&template, &bare, BLACK_DYE).is_none());
        let newer = stack(
            "minecraft:black_banner",
            Tag::from([(
                BANNER_PATTERNS.into(),
                Value::List(vec![banner_layer("minecraft:flow", "black")]),
            )]),
        );
        assert!(!template_valid(&newer));
        let blank = stack("minecraft:black_banner", Tag::new());
        assert!(plan(&machine(&template, BLACK_DYE, 99), &blank).is_none());
        let active = plan(&machine(&template, BLACK_DYE, 100), &blank).unwrap();
        assert_eq!(
            patterns(compound(active.get("Result")).unwrap())
                .unwrap()
                .len(),
            1
        );
    }

    fn offer(data: &Tag, input: &Tag, held: bool) -> Proposal {
        process(Offer {
            world_id: 0,
            position: moddedmc_api::Pos { x: 0, y: 0, z: 0 },
            state: 0,
            incarnation: 1,
            rpm: 0.,
            held,
            entity: &fastnbt::to_bytes(data).unwrap(),
            stack: &fastnbt::to_bytes(input).unwrap(),
        })
    }

    #[test]
    fn dye_processing_holds_empty_tank_and_commits_frozen_result_once() {
        let template = stack(
            "minecraft:white_banner",
            Tag::from([(
                BANNER_PATTERNS.into(),
                Value::List(vec![banner_layer("minecraft:cross", "black")]),
            )]),
        );
        let mut input = stack("minecraft:white_banner", Tag::new());
        input.insert("count".into(), Value::Int(3));
        let mut data = machine(&template, "create_dragons_plus:red_dye", 101);
        let mut empty = data.clone();
        empty.remove("Tanks");
        assert!(matches!(
            offer(&empty, &input, false),
            Proposal::Hold { entity: None }
        ));
        let wrong = machine(&template, XP, 101);
        assert!(matches!(offer(&wrong, &input, false), Proposal::Pass));
        assert!(matches!(
            offer(&data, &input, false),
            Proposal::Hold { entity: None }
        ));
        let Proposal::Hold {
            entity: Some(saved),
        } = offer(&data, &input, true)
        else {
            panic!("eligible input should start printing");
        };
        data = fastnbt::from_bytes(&saved).unwrap();
        data.insert(TICKS.into(), Value::Int(5));
        data.remove(TEMPLATE);
        let Proposal::Convert {
            entity,
            consumed,
            outputs,
        } = offer(&data, &input, true)
        else {
            panic!("frozen template should complete after reload");
        };
        assert_eq!(consumed, 1);
        assert_eq!(outputs.len(), 1);
        let output: Tag = fastnbt::from_bytes(&outputs[0]).unwrap();
        assert_eq!(count(&output), 1);
        assert_eq!(
            patterns(&output),
            Some([banner_layer("minecraft:cross", "red")].as_slice())
        );
        let next: Tag = fastnbt::from_bytes(&entity).unwrap();
        assert_eq!(amount(fluid(&next).unwrap()), Some(1));
        assert!(!next.contains_key(ACTIVE));
        assert!(matches!(offer(&next, &input, true), Proposal::Pass));
    }
}
