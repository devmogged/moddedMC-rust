use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    content,
    entities::{self, EntitiesExtension},
    hotbar_placement,
    interaction::{self, InteractionExtension, UseOnBlock, UseResult},
    items::{self, Item},
    player_transactions::StackEdit,
    stacks,
};

const SELECTOR: &str = "abi_hotbar_placement:selector";
const SOURCE: u32 = 1;

struct Probe;

impl Mod for Probe {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        // The item-use callback borrows its world from the content table.
        content::require()?;
        hotbar_placement::require()?;
        interaction::require()?.require_extension(InteractionExtension::BlockUse)?;
        entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
        items::require_defaults()?;
        stacks::require()?.require_damage()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        items.add_item(
            reg,
            &Item {
                id: SELECTOR,
                display_name: "Placement Selector",
                carrier: "minecraft:paper",
                model: "minecraft:item/paper",
            },
        )?;
        items.item_durability(reg, SELECTOR, 8)?;
        interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_use_on_block(reg, |args| {
                if args.item == SELECTOR && place(args).is_some() {
                    UseResult::Consume
                } else {
                    UseResult::Pass
                }
            })?;
        moddedmc_api::info("abi_hotbar_placement ready");
        Ok(())
    }
}

fn place(args: &UseOnBlock<'_>) -> Option<()> {
    let player = args.player?;
    let placement = hotbar_placement::require().ok()?;
    let item = player.player_inventory_item(SOURCE)?;
    if !placement.is_block_item(&item) {
        return None;
    }
    let expected = player.player_inventory_stack(SOURCE)?;
    let hand = args.stack.read()?;
    let damaged = if args.creative {
        hand.clone()
    } else {
        stacks::require().ok()?.damage(&hand, 1)?
    };
    // A stale source must leave both slots and the destination untouched.
    if placement.place(
        args,
        SOURCE,
        &[],
        StackEdit {
            expected: &hand,
            replacement: &damaged,
        },
    ) {
        moddedmc_api::error("stale source unexpectedly placed");
        return None;
    }
    let placed = placement
        .place(
            args,
            SOURCE,
            &expected,
            StackEdit {
                expected: &hand,
                replacement: &damaged,
            },
        );
    if placed {
        moddedmc_api::info("hotbar probe placement committed");
    }
    placed.then_some(())
}

moddedmc_api::export_mod!(Probe, id = "abi_hotbar_placement");
