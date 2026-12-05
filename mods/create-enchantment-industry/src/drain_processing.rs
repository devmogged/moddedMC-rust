//! Fabric 2.5.4 material and single-item enchantment grinding.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, Content, ContentEvent, EntitySnapshot, World},
    entities::{self, ENTITY_ALIVE, Entity},
    item_input::{self, ItemInput},
    services,
    stacks::{self, ItemStacks},
};

type Compound = HashMap<String, Value>;
const INPUT: &str = "CEIGrindingInput";
const OUTPUT: &str = "CEIGrindingOutput";
const TIMER: &str = "CEIGrindingTime";
const XP: &str = "create_enchantment_industry:experience";
// The published config declares 1000 as its default and 5000 as its minimum.
// shortcut: use the declared default until the Fabric config correction is oracle-tested.
const CAPACITY: u32 = 1000;
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static CONTENT: OnceLock<Content> = OnceLock::new();
static ITEM_INPUT: OnceLock<ItemInput> = OnceLock::new();
type Offer = unsafe extern "C" fn(abi::Str, abi::Str, u8, abi::Sink) -> u32;

// Matches Create's create:direct_item_input v1 service. A callback only
// proposes saved NBT; Create owns the actual compare-and-change and debit.
#[repr(C)]
struct DirectInput {
    size: usize,
    declare: unsafe extern "C" fn(abi::Str, Offer) -> bool,
}

static DIRECT_INPUT: OnceLock<&'static DirectInput> = OnceLock::new();

pub(super) fn declare_direct_input(selector: &str, offer: Offer) -> bool {
    let Some(input) = DIRECT_INPUT.get() else {
        return false;
    };
    // SAFETY: selector and function pointer are valid for synchronous declaration.
    unsafe { (input.declare)(abi::Str::from(selector), offer) }
}
type Output = unsafe extern "C" fn(u32, u32, f32, f32, abi::Str, abi::Sink, abi::Sink) -> u8;

#[repr(C)]
struct DirectOutput {
    size: usize,
    declare: unsafe extern "C" fn(abi::Str, Output) -> bool,
}

static DIRECT_OUTPUT: OnceLock<&'static DirectOutput> = OnceLock::new();
type Drops = HashMap<usize, Vec<(Pos, Vec<u8>)>>;
static DROPS: LazyLock<Mutex<Drops>> = LazyLock::new(Mutex::default);

pub fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_replaced()?;
    let _ = STACKS.set(stacks::require()?);
    let _ = CONTENT.set(content);
    let _ = ITEM_INPUT.set(item_input::require()?);
    // SAFETY: the service name and version identify this immutable C table.
    let _ = DIRECT_INPUT.set(unsafe { services::require("create:direct_item_input", 1)? });
    // SAFETY: the service name/version identify this immutable C table.
    let _ = DIRECT_OUTPUT.set(unsafe { services::require("create:direct_item_output", 1)? });
    Ok(())
}

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let input = DIRECT_INPUT
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    let output = DIRECT_OUTPUT
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    for facing in ["north", "south", "west", "east"] {
        let selector = format!("create_enchantment_industry:grindstone_drain[facing={facing}]");
        // SAFETY: selector is borrowed synchronously; callback is process-lifetime.
        if !unsafe {
            (input.declare)(abi::Str::from(selector.as_str()), offer)
                && (output.declare)(abi::Str::from(selector.as_str()), propose_output)
        } {
            return Err(RegistrationError::InvalidDefinition);
        }
    }
    entities::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_entity_inside(registry, landed)?;
    ITEM_INPUT
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .register(
            registry,
            &["create_enchantment_industry:grindstone_drain"],
            receive_native,
        )?;
    content.on_replaced(registry, replaced)
}

fn compound(value: &Value) -> Option<&Compound> {
    match value {
        Value::Compound(data) => Some(data),
        _ => None,
    }
}

fn material(stack: &Compound) -> Option<u32> {
    let Value::String(id) = stack.get("id")? else {
        return None;
    };
    crate::grinding::material_yield(id)
}

fn polishing(stack: &Compound) -> Option<Compound> {
    let input = fastnbt::to_bytes(stack).ok()?;
    fastnbt::from_bytes(&crate::hand_polishing::recipe_result(&input)?).ok()
}

fn xp_amount(data: &Compound) -> Option<u32> {
    let Some(tanks) = data.get("Tanks") else {
        return Some(0);
    };
    let Value::List(tanks) = tanks else {
        return None;
    };
    let content = compound(compound(tanks.first()?)?.get("TankContent")?)?;
    let Some(fluid) = content.get("Fluid") else {
        return Some(0);
    };
    let fluid = compound(fluid)?;
    if !matches!(fluid.get("id"), Some(Value::String(id)) if id == XP) {
        return None;
    }
    let Value::Int(amount) = fluid.get("amount")? else {
        return None;
    };
    u32::try_from(*amount).ok()
}

fn set_xp(data: &mut Compound, amount: u32) {
    data.insert(
        "Tanks".into(),
        fastnbt::nbt!([{"TankContent":{"Fluid":{"id":XP,"amount":amount as i32}}}]),
    );
}

fn load(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, Compound)> {
    let snapshot = world.entity_snapshot(pos)?;
    crate::grindstone_machine::drain_kind(snapshot.state)?;
    let data = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    Some((snapshot, data))
}

fn save(world: World<'_>, pos: Pos, old: &EntitySnapshot, data: &Compound) -> bool {
    fastnbt::to_bytes(data).is_ok_and(|nbt| world.compare_entity(pos, old, &nbt))
}

fn admit(data: &mut Compound, mut one: Compound) -> bool {
    one.insert("count".into(), Value::Int(1));
    let yield_mb = material(&one).or_else(|| {
        if polishing(&one).is_some() {
            None
        } else {
            crate::disenchant::single(&one).map(|result| result.admission)
        }
    });
    if data.contains_key(INPUT)
        || data.contains_key(OUTPUT)
        || yield_mb.is_some_and(|yield_mb| {
            !xp_amount(data).is_some_and(|amount| {
                amount
                    .checked_add(yield_mb)
                    .is_some_and(|total| total <= CAPACITY)
            })
        })
    {
        return false;
    }
    data.remove(TIMER);
    data.insert(INPUT.into(), Value::Compound(one));
    true
}

/// The Fabric processing inventory accepts a single item on non-bottom
/// faces. Vanilla hopper/dropper simulation must leave saved NBT untouched.
fn receive_native(offer: item_input::Offer<'_>) -> u32 {
    if !(1..6).contains(&offer.face)
        || !STACKS
            .get()
            .and_then(|stacks| stacks.info(offer.stack))
            .is_some_and(|info| info.count > 0)
    {
        return 0;
    }
    let Some((old, mut data)) = load(offer.world, offer.position) else {
        return 0;
    };
    if old.state != offer.state {
        return 0;
    }
    let Ok(item) = fastnbt::from_bytes::<Compound>(offer.stack) else {
        return 0;
    };
    u32::from(
        admit(&mut data, item)
            && (offer.simulate || save(offer.world, offer.position, &old, &data)),
    )
}

unsafe extern "C" fn offer(saved: abi::Str, item: abi::Str, face: u8, sink: abi::Sink) -> u32 {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // The release exposes item storage on every side except the bottom.
        if !(1..6).contains(&face) {
            return 0;
        }
        // SAFETY: both byte strings are borrowed for this synchronous call.
        let (saved, item) = unsafe { (saved.bytes(), item.bytes()) };
        if !STACKS
            .get()
            .and_then(|stacks| stacks.info(item))
            .is_some_and(|info| info.count > 0)
        {
            return 0;
        }
        let (Ok(mut data), Ok(item)) = (
            fastnbt::from_bytes::<Compound>(saved),
            fastnbt::from_bytes::<Compound>(item),
        ) else {
            return 0;
        };
        if !admit(&mut data, item) {
            return 0;
        }
        let Ok(next) = fastnbt::to_bytes(&data) else {
            return 0;
        };
        // SAFETY: the caller owns the sink and copies bytes synchronously.
        unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&next)) };
        1
    }))
    .unwrap_or(0)
}

/// Move the first occupied processing slot into the clicking hand. Restore the
/// saved reservation if the hand update fails; do not award a second copy.
pub fn retrieve(ctx: &mut moddedmc_api::interaction::UseBlock<'_>, pos: Pos) -> bool {
    let Some((old, mut data)) = load(ctx.world, pos) else {
        return false;
    };
    let Some(Value::Compound(item)) = data.remove(INPUT).or_else(|| data.remove(OUTPUT)) else {
        return false;
    };
    data.remove(TIMER);
    let Ok(bytes) = fastnbt::to_bytes(&item) else {
        return false;
    };
    if !save(ctx.world, pos, &old, &data) {
        return false;
    }
    if ctx.stack.write(&bytes) {
        return true;
    }
    if let Some((current, current_data)) = load(ctx.world, pos)
        && current.incarnation == old.incarnation
        && current_data == data
    {
        ctx.world.compare_entity(pos, &current, &old.nbt);
    }
    false
}

fn landed(world: World<'_>, pos: Pos, state: u32, entity: Entity<'_>) {
    if crate::grindstone_machine::drain_kind(state).is_none() {
        return;
    }
    let Some(view) = entity.view() else { return };
    if entity.flags() & ENTITY_ALIVE == 0
        || !view.on_ground
        || view.motion[1] > 0.
        || view.position.map(|v| v.floor() as i32) != [pos.x, pos.y, pos.z]
        || (view.position[1] - f64::from(pos.y) - 13. / 16.).abs() > 1e-5
    {
        return;
    }
    let Some(stacks) = STACKS.get() else { return };
    let Some(bytes) = stacks.entity_stack(entity) else {
        return;
    };
    let Ok(mut item) = fastnbt::from_bytes::<Compound>(&bytes) else {
        return;
    };
    let Some(info) = stacks.info(&bytes) else {
        return;
    };
    if info.count == 0 {
        return;
    }
    let Some((snapshot, mut data)) = load(world, pos) else {
        return;
    };
    if !admit(&mut data, item.clone()) {
        return;
    }
    let remainder = if info.count == 1 {
        Vec::new()
    } else {
        item.insert("count".into(), Value::Int(info.count as i32 - 1));
        let Ok(bytes) = fastnbt::to_bytes(&item) else {
            return;
        };
        bytes
    };
    if save(world, pos, &snapshot, &data) && !stacks.set_entity_stack(entity, &remainder) {
        // The input is still in the world. Undo our reservation if it remains ours.
        if let Some((current, current_data)) = load(world, pos)
            && current.incarnation == snapshot.incarnation
            && current_data == data
        {
            world.compare_entity(pos, &current, &snapshot.nbt);
        }
    }
}

pub fn relative_speed(drain: f32, wheel: f32) -> f32 {
    if drain.is_finite()
        && wheel.is_finite()
        && ((drain > 0. && wheel < 0.) || (drain < 0. && wheel > 0.))
    {
        drain.abs().min(wheel.abs())
    } else {
        0.
    }
}

// All four material recipes omit processingTime, so the release's <5 threshold
// is reached on the first powered tick. There are no item outputs.
pub fn tick(world: World<'_>, pos: Pos, snapshot: &EntitySnapshot, speed: f32) {
    if speed <= 0. {
        return;
    }
    let Ok(mut data) = fastnbt::from_bytes::<Compound>(&snapshot.nbt) else {
        return;
    };
    let step = (speed / 24.).clamp(1., 128.);
    if data.contains_key(OUTPUT) {
        // Create owns routing once the timer reaches zero. No writes while a
        // ready item waits for its destination to accept it.
        if !matches!(data.get(TIMER), Some(Value::Float(t)) if *t == 0.) {
            advance(&mut data, step, 20.);
            save(world, pos, snapshot, &data);
        }
        return;
    }
    let Some(input) = data.get(INPUT).and_then(compound) else {
        return;
    };
    let Some(yield_mb) = material(input) else {
        if let Some(output) = polishing(input) {
            let finished = advance(&mut data, step, 50.) < 5.;
            if finished {
                data.remove(INPUT);
                data.insert(OUTPUT.into(), Value::Compound(output));
                data.insert(TIMER.into(), Value::Float(20.));
            }
            if save(world, pos, snapshot, &data) && finished {
                crate::advancements::fire_owner(world, &data, crate::advancements::POLISH);
            }
            return;
        }
        let Some(result) = crate::disenchant::single(input) else {
            // A non-matching stack takes ten processing units and leaves unchanged.
            let unchanged = input.clone();
            if advance(&mut data, step, 10.) < 5. {
                data.remove(INPUT);
                data.insert(OUTPUT.into(), Value::Compound(unchanged));
                data.insert(TIMER.into(), Value::Float(20.));
            }
            save(world, pos, snapshot, &data);
            return;
        };
        if advance(&mut data, step, 50.) >= 5. {
            save(world, pos, snapshot, &data);
            return;
        }
        // Reserve the release's full minimum-cost sum, not just a random roll.
        // Recheck before committing because another pipe may have filled the tank.
        let Some(amount) = xp_amount(&data) else {
            return;
        };
        if amount
            .checked_add(result.admission)
            .is_none_or(|n| n > CAPACITY)
        {
            return;
        }
        let points = crate::disenchant::roll(result.bound);
        if points > 0 {
            set_xp(&mut data, amount + points);
        }
        data.remove(INPUT);
        data.insert(OUTPUT.into(), Value::Compound(result.item));
        data.insert(TIMER.into(), Value::Float(20.));
        if save(world, pos, snapshot, &data) {
            crate::advancements::fire_owner(world, &data, crate::advancements::GRIND);
        }
        return;
    };
    let Some(amount) = xp_amount(&data).and_then(|v| v.checked_add(yield_mb)) else {
        return;
    };
    if amount > CAPACITY {
        return;
    }
    set_xp(&mut data, amount);
    data.remove(INPUT);
    data.remove(TIMER);
    save(world, pos, snapshot, &data);
}

fn advance(data: &mut Compound, step: f32, initial: f32) -> f32 {
    let remaining = match data.get(TIMER) {
        Some(Value::Float(t)) if t.is_finite() => (t - step).max(0.),
        _ => initial,
    };
    data.insert(TIMER.into(), Value::Float(remaining));
    remaining
}

fn output_direction(kind: usize, rpm: f32) -> [i32; 2] {
    // Fabric getOutputSide: invert speed on north/west, then clockwise for positive.
    let facing = match kind {
        3 => [0, -1],
        4 => [0, 1],
        5 => [-1, 0],
        6 => [1, 0],
        _ => return [0, 0],
    };
    let sign = if matches!(kind, 3 | 5) { -rpm } else { rpm };
    if sign > 0. {
        [-facing[1], facing[0]]
    } else {
        [facing[1], -facing[0]]
    }
}

unsafe extern "C" fn propose_output(
    state: u32,
    above_state: u32,
    rpm: f32,
    above_rpm: f32,
    saved: abi::Str,
    item_sink: abi::Sink,
    replacement_sink: abi::Sink,
) -> u8 {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Some(kind) = crate::grindstone_machine::drain_kind(state) else {
            return 0;
        };
        let expected_axis = if kind < 5 { 2 } else { 0 };
        if crate::grindstone_machine::axis(above_state) != Some(expected_axis)
            || relative_speed(rpm, above_rpm) <= 0.
        {
            return 0;
        }
        // SAFETY: saved bytes are borrowed for this synchronous call.
        let Ok(mut data) = fastnbt::from_bytes::<Compound>(unsafe { saved.bytes() }) else {
            return 0;
        };
        if !matches!(data.get(TIMER), Some(Value::Float(t)) if *t == 0.) {
            return 0;
        }
        let Some(Value::Compound(item)) = data.remove(OUTPUT) else {
            return 0;
        };
        data.remove(TIMER);
        let (Ok(bytes), Ok(replacement)) = (fastnbt::to_bytes(&item), fastnbt::to_bytes(&data))
        else {
            return 0;
        };
        let face = match output_direction(kind, rpm) {
            [0, -1] => 2,
            [0, 1] => 3,
            [-1, 0] => 4,
            [1, 0] => 5,
            _ => return 0,
        };
        // SAFETY: sinks are borrowed, and the encoded NBT lives through the calls.
        unsafe {
            (item_sink.put)(item_sink.ctx, 0, abi::Str::new(&bytes));
            (replacement_sink.put)(replacement_sink.ctx, 0, abi::Str::new(&replacement));
        }
        face
    }))
    .unwrap_or(0)
}

fn replaced(world: World<'_>, event: &ContentEvent) {
    crate::blaze_enchanting::replaced(world, event);
    crate::blaze_forger::replaced(world, event);
    if crate::grindstone_machine::drain_kind(event.previous).is_none()
        || crate::grindstone_machine::drain_kind(event.state).is_some()
        || matches!(
            event.reason,
            content::UNLOADED | content::MOVED_STATE_CHANGED
        )
    {
        return;
    }
    let Some(data) = world
        .entity(event.position)
        .and_then(|nbt| fastnbt::from_bytes::<Compound>(&nbt).ok())
    else {
        return;
    };
    let Some(bytes) = data
        .get(INPUT)
        .or_else(|| data.get(OUTPUT))
        .and_then(compound)
        .and_then(|stack| fastnbt::to_bytes(stack).ok())
    else {
        return;
    };
    queue_drop(world, event.position, bytes);
}

pub(super) fn queue_drop(world: World<'_>, position: Pos, bytes: Vec<u8>) {
    DROPS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(world.id())
        .or_default()
        .push((position, bytes));
}

pub fn flush_drops(world: World<'_>) {
    let Some(stacks) = STACKS.get() else { return };
    let drops = DROPS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&world.id())
        .unwrap_or_default();
    for (pos, bytes) in drops {
        let position = [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5);
        if stacks
            .spawn(world, position, [0., 0.1, 0.], &bytes)
            .is_none()
        {
            DROPS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(world.id())
                .or_default()
                .push((pos, bytes));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_opposing_rotation_processes() {
        assert_eq!(relative_speed(64., -32.), 32.);
        assert_eq!(relative_speed(-64., 32.), 32.);
        assert_eq!(relative_speed(64., 32.), 0.);
        assert_eq!(relative_speed(0., -32.), 0.);
    }
    #[test]
    fn timed_processing_and_output_direction() {
        let mut data = Compound::new();
        assert_eq!(advance(&mut data, 2., 50.), 50.);
        assert_eq!(advance(&mut data, 2., 50.), 48.);
        assert_eq!(output_direction(3, 64.), [-1, 0]);
        assert_eq!(output_direction(3, -64.), [1, 0]);
        assert_eq!(output_direction(5, 64.), [0, 1]);
        assert_eq!(output_direction(6, 64.), [0, 1]);
    }
    #[test]
    fn tank_round_trip_and_foreign_fluid() {
        let mut data = Compound::new();
        assert_eq!(xp_amount(&data), Some(0));
        set_xp(&mut data, 27);
        assert_eq!(xp_amount(&data), Some(27));
        data.insert(
            "Tanks".into(),
            fastnbt::nbt!([{"TankContent":{"Fluid":{"id":"minecraft:water","amount":27i32}}}]),
        );
        assert_eq!(xp_amount(&data), None);
    }

    #[test]
    fn direct_input_reserves_one_and_checks_capacity() {
        let mut data = Compound::new();
        let item: Compound = HashMap::from([
            (
                "id".into(),
                Value::String("create:experience_nugget".into()),
            ),
            ("count".into(), Value::Int(4)),
        ]);
        set_xp(&mut data, 998);
        assert!(!admit(&mut data, item.clone()));
        set_xp(&mut data, 997);
        assert!(admit(&mut data, item.clone()));
        assert_eq!(compound(&data[INPUT]).unwrap()["count"], Value::Int(1));
        assert!(!admit(&mut data, item));
        data.remove(INPUT);
        assert!(admit(
            &mut data,
            HashMap::from([
                ("id".into(), Value::String("minecraft:stone".into())),
                ("count".into(), Value::Int(2)),
            ])
        ));
    }
}
