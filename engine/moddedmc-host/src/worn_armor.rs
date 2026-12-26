use moddedmc_api::abi::{self, Reg, Str, code};
use pumpkin_core::entity::{
    living::install_armor_set_fire_immunity_hook,
    worn_fluid::{
        FluidTravelPhase, WornFluidMotion, install_worn_fluid_motion_hook,
        install_worn_fluid_swim_start_hook,
    },
};
use pumpkin_data::item_stack::ItemStack;
use pumpkin_util::math::vector3::Vector3;

use crate::native::{self, HookList};

#[derive(Clone)]
pub struct Rule {
    head: Box<str>,
    callback: abi::ArmorSetFireImmunityFn,
}

static RULES: HookList<Rule> = HookList::new();

pub static TABLE: abi::ArmorSetFireImmunityV1 = abi::ArmorSetFireImmunityV1 {
    size: size_of::<abi::ArmorSetFireImmunityV1>(),
    qualify,
};

unsafe extern "C" fn qualify(reg: Reg, head: Str, callback: abi::ArmorSetFireImmunityFn) -> i32 {
    // SAFETY: the mod lends the head key for the registration call.
    let key = unsafe { head.str() };
    let Some((namespace, path)) = key.split_once(':') else {
        return code::INVALID_DEFINITION;
    };
    if namespace.is_empty() || path.is_empty() || key.len() > 256 || path.contains(':') {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the mod owns the live staging registrar.
    let slot = &mut unsafe { native::staging(reg) }.armor_fire_immunity;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(Rule {
        head: key.into(),
        callback,
    });
    code::OK
}

pub fn register(rule: Option<Rule>) {
    let Some(rule) = rule else { return };
    if !RULES.push_if_installed(rule, || install_armor_set_fire_immunity_hook(dispatch)) {
        tracing::error!("moddedmc: armor set fire immunity hook is already installed");
    }
}

fn dispatch(armor: &[ItemStack; 4]) -> bool {
    let Some(rules) = RULES.snapshot() else {
        return false;
    };
    let head = armor[0].item.registry_key;
    if !rules.iter().any(|rule| rule.head.as_ref() == head) {
        return false;
    }
    let encode = |item: &ItemStack| {
        item.to_nbt()
            .map(|nbt| pumpkin_nbt::Nbt::from(nbt).write_canonical())
    };
    let Some(head_nbt) = encode(&armor[0]) else {
        return false;
    };
    let Some(chest) = encode(&armor[1]) else {
        return false;
    };
    let Some(legs) = encode(&armor[2]) else {
        return false;
    };
    let Some(feet) = encode(&armor[3]) else {
        return false;
    };
    let snapshot = abi::WornArmorSet {
        head: Str::new(&head_nbt),
        chest: Str::new(&chest),
        legs: Str::new(&legs),
        feet: Str::new(&feet),
    };
    rules
        .iter()
        .filter(|rule| rule.head.as_ref() == head)
        .any(|rule| {
            // SAFETY: the module is loaded; all borrowed shapes live through this invocation.
            unsafe { (rule.callback)(snapshot) }
        })
}

static MOTION_RULES: HookList<abi::WornFluidMotionFn> = HookList::new();
static SWIM_START_RULES: HookList<abi::WornFluidSwimStartFn> = HookList::new();

pub static FLUID_MOTION: abi::WornFluidMotionV1 = abi::WornFluidMotionV1 {
    size: size_of::<abi::WornFluidMotionV1>(),
    adjust: register_motion_rule,
    block_swim_start: register_swim_start_rule,
};

unsafe extern "C" fn register_motion_rule(reg: Reg, callback: abi::WornFluidMotionFn) -> i32 {
    // SAFETY: the mod has the live registrar during this call.
    let slot = &mut unsafe { native::staging(reg) }.worn_fluid_motion;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub fn register_motion(rule: Option<abi::WornFluidMotionFn>) {
    let Some(rule) = rule else { return };
    if !MOTION_RULES.push_if_installed(rule, || install_worn_fluid_motion_hook(dispatch_motion)) {
        tracing::error!("moddedmc: worn fluid motion hook is already installed");
    }
}

unsafe extern "C" fn register_swim_start_rule(reg: Reg, callback: abi::WornFluidSwimStartFn) -> i32 {
    // SAFETY: the mod has the live registrar during this call.
    let slot = &mut unsafe { native::staging(reg) }.worn_fluid_swim_start;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub fn register_swim_start(rule: Option<abi::WornFluidSwimStartFn>) {
    let Some(rule) = rule else { return };
    if !SWIM_START_RULES.push_if_installed(rule, || {
        install_worn_fluid_swim_start_hook(dispatch_swim_start)
    }) {
        tracing::error!("moddedmc: worn fluid swim start hook is already installed");
    }
}

fn swim_start_blocked(rules: &[abi::WornFluidSwimStartFn], feet: &str) -> bool {
    rules.iter().any(|rule| {
        // SAFETY: the loaded callback borrows only this immutable footwear identifier.
        unsafe { rule(Str::from(feet)) }
    })
}

fn dispatch_swim_start(feet: &str) -> bool {
    SWIM_START_RULES
        .snapshot()
        .is_some_and(|rules| swim_start_blocked(&rules, feet))
}

#[cfg(test)]
#[test]
fn new_swim_start_requires_an_explicit_read_only_rule() {
    unsafe extern "C" fn heavy(feet: Str) -> bool {
        // SAFETY: the local test lends the string for this invocation.
        unsafe { feet.str() == "test:heavy_boots" }
    }
    assert!(!swim_start_blocked(&[], "test:heavy_boots"));
    assert!(swim_start_blocked(&[heavy], "test:heavy_boots"));
    assert!(!swim_start_blocked(&[heavy], "minecraft:leather_boots"));
}

fn dispatch_motion(feet: &str, native: &mut WornFluidMotion) -> bool {
    let Some(rules) = MOTION_RULES.snapshot() else {
        return false;
    };
    let phase = match native.phase {
        FluidTravelPhase::WaterBeforeTravel => abi::WORN_FLUID_WATER_BEFORE_TRAVEL,
        FluidTravelPhase::LavaAfterMove => abi::WORN_FLUID_LAVA_AFTER_MOVE,
    };
    let flag = |on, bit| if on { bit } else { 0 };
    let flags = flag(native.on_ground, abi::WORN_FLUID_GROUND)
        | flag(
            native.vertical_collision,
            abi::WORN_FLUID_VERTICAL_COLLISION,
        )
        | flag(native.jumping, abi::WORN_FLUID_JUMP)
        | flag(native.crouching, abi::WORN_FLUID_CROUCH)
        | flag(native.sprinting, abi::WORN_FLUID_SPRINT)
        | flag(native.swimming, abi::WORN_FLUID_SWIMMING)
        | flag(native.flying, abi::WORN_FLUID_FLYING)
        | flag(native.eyes_in_lava, abi::WORN_FLUID_EYES_IN_LAVA)
        | flag(
            native.previous_lava_floor,
            abi::WORN_FLUID_PREVIOUS_LAVA_FLOOR,
        );
    let mut frame = abi::WornFluidFrame {
        phase,
        flags,
        velocity: [native.velocity.x, native.velocity.y, native.velocity.z],
        strafe: native.strafe,
        forward: native.forward,
    };
    let mut applied = false;
    for rule in rules.iter() {
        let mut candidate = frame;
        // SAFETY: the live callback borrows a string and exclusively owns a stack-local frame.
        if unsafe { rule(Str::from(feet), &raw mut candidate) }
            && candidate.velocity.iter().all(|v| v.is_finite())
        {
            frame.velocity = candidate.velocity;
            if phase == abi::WORN_FLUID_WATER_BEFORE_TRAVEL {
                frame.flags = (frame.flags & !abi::WORN_FLUID_GROUND)
                    | (candidate.flags & abi::WORN_FLUID_GROUND);
            }
            applied = true;
        }
    }
    let [x, y, z] = frame.velocity;
    native.velocity = Vector3::new(x, y, z);
    native.on_ground = frame.flags & abi::WORN_FLUID_GROUND != 0;
    applied
}
