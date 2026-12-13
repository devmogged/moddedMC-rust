use std::{
    collections::BTreeMap,
    sync::{LazyLock, PoisonError, RwLock},
};

use moddedmc_api::abi::{self, Reg, Str, code};
use pumpkin_core::block::{
    blocks::sponge::{SpongeAbsorptionLimits, install_sponge_absorption_limits},
    environmental_support::{EnvironmentalSupport, install_environmental_support_policy},
};
use pumpkin_data::Block;

use crate::{native::staging, valid_resource_id};

#[derive(Default)]
pub struct Registration {
    support: [BTreeMap<String, bool>; 3],
    sponge: Option<SpongeAbsorptionLimits>,
}

static RULES: LazyLock<RwLock<Registration>> = LazyLock::new(RwLock::default);

pub static NATIVE_BLOCK_RULES: abi::NativeBlockRulesV1 = abi::NativeBlockRulesV1 {
    size: size_of::<abi::NativeBlockRulesV1>(),
    support: stage_support,
    sponge_limits: stage_sponge,
};

unsafe extern "C" fn stage_support(reg: Reg, check: u8, block: Str, result: bool) -> i32 {
    // SAFETY: the ABI borrows the registrar and block ID for the call.
    let (stage, block) = unsafe { (staging(reg), block.str()) };
    if block.len() > 256 || !valid_resource_id(block) {
        return code::INVALID_DEFINITION;
    }
    let Some(rules) = stage.native_block_rules.support.get_mut(usize::from(check)) else {
        return code::INVALID_DEFINITION;
    };
    rules.insert(
        block.strip_prefix("minecraft:").unwrap_or(block).to_owned(),
        result,
    );
    code::OK
}

const unsafe extern "C" fn stage_sponge(reg: Reg, distance: u8, blocks: u16) -> i32 {
    if distance == 0 || blocks == 0 {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the ABI borrows the registrar for the call.
    unsafe { staging(reg) }.native_block_rules.sponge =
        Some(SpongeAbsorptionLimits { distance, blocks });
    code::OK
}

pub fn commit(registration: Registration) {
    let has_support = registration.support.iter().any(|rules| !rules.is_empty());
    if !has_support && registration.sponge.is_none() {
        return;
    }
    let mut rules = RULES.write().unwrap_or_else(PoisonError::into_inner);
    for (rules, additions) in rules.support.iter_mut().zip(registration.support) {
        rules.extend(additions);
    }
    if registration.sponge.is_some() {
        rules.sponge = registration.sponge;
        install_sponge_absorption_limits(|| {
            RULES.read().unwrap_or_else(PoisonError::into_inner).sponge
        });
    }
    if has_support {
        install_environmental_support_policy(support);
    }
}

fn support(check: EnvironmentalSupport, block: &'static Block) -> Option<bool> {
    let index = match check {
        EnvironmentalSupport::ConcreteHardening => 0,
        EnvironmentalSupport::FloorCoralMoisture => 1,
        EnvironmentalSupport::FloorCoralSurvival => 2,
    };
    RULES.read().unwrap_or_else(PoisonError::into_inner).support[index]
        .get(block.name)
        .copied()
}
