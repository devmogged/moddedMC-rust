//! Neutral test paper items that differ only in the stock-client held-use pose.
use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry, content, entities,
    interaction::{
        self, InteractionExtension, ItemUse, ItemUseResult, ItemUseStagePhase, TimedUsePose,
    },
    items::{self, Item},
    stacks::{self, StacksExtension},
};

const LEGACY: &str = "abi_timed_use_animation:legacy";
const BOW: &str = "abi_timed_use_animation:bow_pose";
const EAT: &str = "abi_timed_use_animation:eat_pose";
const PLAIN: &str = "abi_timed_use_animation:plain";
const DURATION: u16 = 100;

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        entities::require()?;
        items::require()?;
        stacks::require()?.require_extension(StacksExtension::Component)?;
        interaction::require()?.require_extension(InteractionExtension::ItemUseStages)?;
        interaction::require_timed_use_animation()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for (id, display_name) in [
            (LEGACY, "Legacy timed paper"),
            (BOW, "Bow-pose timed paper"),
            (EAT, "Explicit Eat-pose paper"),
            (PLAIN, "Plain control paper"),
        ] {
            items.add_item(
                reg,
                &Item {
                    id,
                    display_name,
                    carrier: "minecraft:paper",
                    model: "minecraft:item/paper",
                },
            )?;
        }
        let old = interaction::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        let new = interaction::require_timed_use_animation()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        old.item_use_animation(reg, LEGACY, DURATION)?;
        new.register(reg, BOW, DURATION, TimedUsePose::Bow)?;
        new.register(reg, EAT, DURATION, TimedUsePose::Eat)?;
        if new.register(reg, LEGACY, DURATION, TimedUsePose::Bow)
            != Err(RegistrationError::DuplicateId)
            || old.item_use_animation(reg, BOW, 20) != Err(RegistrationError::DuplicateId)
            || new.register(reg, PLAIN, 0, TimedUsePose::Bow)
                != Err(RegistrationError::InvalidDefinition)
            || new.register(reg, "minecraft:paper", DURATION, TimedUsePose::Bow)
                != Err(RegistrationError::InvalidDefinition)
        {
            return Err(RegistrationError::InvalidDefinition);
        }
        moddedmc_api::info("timed paper registration refused duplicate, zero and foreign item");
        old.on_item_use_stages(reg, stage)
    }
}

fn stage(context: &mut ItemUse<'_, ItemUseStagePhase>, elapsed: u16) -> ItemUseResult {
    let label = match context.item {
        LEGACY => "legacy",
        BOW => "bow",
        EAT => "eat",
        _ => return ItemUseResult::Pass,
    };
    if context.phase != ItemUseStagePhase::Tick {
        let server_clear = context.stack.read().is_some_and(|bytes| {
            stacks::require().ok().is_some_and(|stacks| {
                stacks.info(&bytes).is_some()
                    && stacks.component(&bytes, "minecraft:consumable").is_none()
            })
        });
        if !server_clear {
            moddedmc_api::error("timed paper missing authoritative non-consumable stack witness");
            return ItemUseResult::Handled;
        }
        moddedmc_api::info(&format!(
            "timed paper {label} {:?} main={} creative={} elapsed={elapsed} count={} server_consumable=false",
            context.phase,
            context.main_hand,
            context.creative,
            context.stack.count()
        ));
    }
    if context.phase == ItemUseStagePhase::Start {
        ItemUseResult::Start(DURATION)
    } else {
        ItemUseResult::Handled
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi-timed-use-animation");
