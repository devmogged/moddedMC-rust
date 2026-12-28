//! Sea Pig feeding, digestion and natural seafloor placement from 2.0.2.

use std::collections::BTreeMap;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{Content, World, WorldExtension},
    effects,
    entities::Entity,
    equipment,
    interaction::{self, InteractionExtension, MobHandEquipmentEdit, UseMob, UseResult},
    mobs,
    native_entity::PayloadEdit,
    player_transactions::StackEdit,
    stacks::{self, StacksExtension},
};

pub(crate) const ID: &str = "alexscaves:sea_pig";
pub(crate) const DIGESTS: &str = "alexscaves:sea_pig_digests";
const DIGESTION_LOOT: &str = "alexscaves:gameplay/sea_pig_digestion";
const DIGESTION_TICKS: u8 = 20;

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::MobUse)?;
    interaction.require_extension(InteractionExtension::BlockUse)?;
    interaction::require_mob_hand_transaction()?.require_entity_edits()?;
    stacks::require()?.require_extension(StacksExtension::Match)?;
    equipment::require()?.require_living_actions()?;
    mobs::require_loot()?.require_barter()?;
    effects::require()?.require_entity_sound()?;
    content.require_extension(WorldExtension::FluidId)
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    interaction::require().map_err(missing)?.on_use_mob(
        registry,
        ID,
        crate::mob_catalog::interact,
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        registry,
        ID,
        0,
        Some(crate::mob_catalog::tick),
        None,
    )?;
    effects::require().map_err(missing)?.mob_sounds(
        registry,
        ID,
        "alexscaves:sea_pig_idle",
        "alexscaves:sea_pig_hurt",
        "alexscaves:sea_pig_death",
        "",
    )
}

pub(crate) fn feed(ctx: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(offered)) = (ctx.mob, ctx.stack.read()) else {
        return UseResult::Pass;
    };
    let (Ok(stacks), Ok(equipment), Ok(mobs), Ok(hand)) = (
        stacks::require(),
        equipment::require(),
        mobs::require(),
        interaction::require_mob_hand_transaction(),
    ) else {
        return UseResult::Pass;
    };
    if stacks.in_tag(&offered, DIGESTS) != Some(true) {
        return UseResult::Pass;
    }
    let held = equipment.living_held_stack(mob, true).unwrap_or_default();
    if stacks.in_tag(&held, DIGESTS) == Some(true) {
        return UseResult::Pass;
    }

    let count = ctx.stack.count();
    let (Some(state), Some(one), Some(remaining)) = (
        mobs.state(mob),
        with_count(&offered, 1),
        with_count(&offered, count.saturating_sub(u32::from(!ctx.creative))),
    ) else {
        return UseResult::Fail;
    };
    if hand.compare_entity(
        ctx,
        StackEdit {
            expected: &offered,
            replacement: &remaining,
        },
        PayloadEdit {
            expected: &state,
            replacement: &[DIGESTION_TICKS],
        },
        None,
        Some(MobHandEquipmentEdit {
            main_hand: true,
            suppress_drop: false,
            stack: StackEdit {
                expected: &held,
                replacement: &one,
            },
        }),
    ) {
        UseResult::Success
    } else {
        UseResult::Fail
    }
}

fn with_count(bytes: &[u8], count: u32) -> Option<Vec<u8>> {
    if count == 0 {
        return Some(Vec::new());
    }
    let mut stack: BTreeMap<String, Value> = fastnbt::from_bytes(bytes).ok()?;
    stack.insert("count".into(), Value::Int(i32::try_from(count).ok()?));
    fastnbt::to_bytes(&stack).ok()
}

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(equipment), Ok(tags), Ok(mobs)) = (
        equipment::require(),
        moddedmc_api::tags::require(),
        mobs::require(),
    ) else {
        return;
    };
    let Some(state) = mobs.state(mob) else {
        return;
    };
    if !equipment
        .living_held_item(mob, true)
        .is_some_and(|id| tags.contains("item", DIGESTS, &id))
    {
        if !state.is_empty() {
            mobs.set_state(mob, &[]);
        }
        return;
    }
    // SeaPigEntity's original progress is not saved. The first tick of either a
    // new bucket release or a cold-loaded body starts from the retained hand,
    // not the old countdown. Between ticks the hand remains the sole meal.
    let ticks = match (mob.age(), state.as_slice()) {
        (Some(age), [ticks @ 1..=DIGESTION_TICKS]) if age > 1 => *ticks,
        _ => DIGESTION_TICKS,
    };
    if ticks == DIGESTION_TICKS
        && let Ok(effects) = effects::require()
    {
        effects.play_entity_sound(
            world,
            mob.id(),
            "alexscaves:sea_pig_eat",
            abi::SOUND_NEUTRAL,
            1.0,
            1.0,
        );
    }
    if ticks > 1 {
        mobs.set_state(mob, &[ticks - 1]);
    } else if mobs::require_loot().is_ok_and(|loot| loot.finish_barter(mob, DIGESTION_LOOT)) {
        mobs.set_state(mob, &[]);
    }
}
