use super::{
    BATTERY_OPEN, Context, DISPLAY_COLOR, DISPLAY_DEPTH_DOWN, DISPLAY_DEPTH_RESET,
    DISPLAY_DEPTH_UP, DISPLAY_PAGE, DISPLAY_ROTATE_LEFT, DISPLAY_ROTATE_RIGHT, DISPLAY_SLOT,
    Destination, FILTER_PAGE, FILTER_TARGET, GHOST, Host, MAX_UPGRADES, MEMORY_COMPONENTS,
    MEMORY_PAGE, MEMORY_TOGGLE, NOSORT_PAGE, NOSORT_TOGGLE, OPEN_CHILD, PAGE_SIZE, RETURN_PARENT,
    SELECTOR, SETTINGS_CLEAR_ALL, SETTINGS_SELECT_ALL, SORT_MODE, Store, TANK_OPEN, UPGRADES,
    World, XP_OPEN, alchemy, authorized_context, battery, guest_write_allowed, jukebox_slot, nerfs,
    inception, mob_catcher, placed_page_supported, processing, pump, recipe_output, stack_bag, tank,
    xp,
};

pub(super) fn guest_can_select_child(ctx: Context) -> bool {
    ctx.parent.is_none() && ctx.inception && ctx.child_page().is_some()
}

pub(super) fn workstation_page(page: u8) -> bool {
    processing::anvil_index(page).is_some()
        || processing::cooking_page_kind(page).is_some()
        || processing::craft_index(page).is_some()
        || processing::stone_index(page).is_some()
        || processing::smith_index(page).is_some()
}

/// Shared tools operate on a single physical wrapper, but the active player
/// owns the cursor and the cost or award. Other specialized pages stay private.
pub(super) fn workstation_navigation(
    ctx: Context,
    tag: u64,
    quick_move: bool,
) -> Option<Destination> {
    Some(if ctx.page == UPGRADES {
        if let Ok(page) = u8::try_from(tag)
            && processing::cooking_page_kind(page).is_some()
        {
            return Some(Destination::Page(page));
        }
        let (start, page) = [
            (processing::ANVIL_OPEN, processing::ANVIL_FIRST_PAGE),
            (processing::CRAFT_OPEN, processing::CRAFT_FIRST_PAGE),
            (processing::STONE_OPEN, processing::STONE_FIRST_PAGE),
            (processing::SMITH_OPEN, processing::SMITH_FIRST_PAGE),
        ]
        .into_iter()
        .find(|(start, _)| (*start..*start + u64::from(MAX_UPGRADES)).contains(&tag))?;
        Destination::Page(page + (tag - start) as u8)
    } else if processing::recipe_index(ctx.page).is_some() && tag == processing::RECIPE_SHIFT {
        Destination::RecipeShift
    } else if processing::anvil_index(ctx.page).is_some() {
        match tag {
            processing::ANVIL_TAKE => Destination::AnvilTake(recipe_output::target(quick_move)),
            tag if tag == u64::from(UPGRADES) => Destination::Page(UPGRADES),
            _ => return None,
        }
    } else if processing::cooking_page_kind(ctx.page).is_some() && tag == u64::from(UPGRADES) {
        Destination::Page(UPGRADES)
    } else if processing::stone_index(ctx.page).is_some() {
        match tag {
            processing::STONE_TAKE => Destination::StoneTake(recipe_output::target(quick_move)),
            processing::STONE_REFILL => Destination::StoneRefill,
            tag if tag == u64::from(UPGRADES) => Destination::Page(UPGRADES),
            tag if (processing::STONE_SELECT..processing::STONE_SELECT + 45).contains(&tag) => {
                Destination::StoneSelect((tag - processing::STONE_SELECT) as usize)
            }
            _ => return None,
        }
    } else if processing::smith_index(ctx.page).is_some() {
        match tag {
            processing::SMITH_TAKE => Destination::SmithTake(recipe_output::target(quick_move)),
            tag if tag == u64::from(UPGRADES) => Destination::Page(UPGRADES),
            _ => return None,
        }
    } else if processing::craft_index(ctx.page).is_some() {
        match tag {
            processing::CRAFT_TAKE => Destination::CraftTake(recipe_output::target(quick_move)),
            processing::CRAFT_REFILL => Destination::CraftRefill,
            processing::CRAFT_NEXT => Destination::CraftNext,
            tag if tag == u64::from(UPGRADES) => Destination::Page(UPGRADES),
            _ => return None,
        }
    } else {
        return None;
    })
}

fn resource_page(page: u8) -> bool {
    tank::index(page).is_some() || battery::index(page).is_some() || xp::index(page).is_some()
}

// The released AnotherPlayerSubBackpack resolves an actual linked endpoint
// in the consenting wearer's parent slot. Keep the new guest scope to one
// linked child of an ordinary worn parent; no placed or linked parent expansion.
pub(super) fn guest_linked_child(ctx: Context) -> bool {
    ctx.guest_holder.is_some()
        && ctx.placed.is_none()
        && ctx.parent.is_some_and(|parent| parent.link.is_none())
        && ctx.link.is_some()
}

// The existing Tank/Battery paths still admit only the wearer's root or
// one ordinary child. Their mutable wrapper projection needs separate proof
// before a linked-child resource view is allowed.
pub(super) fn guest_resources(ctx: Context) -> bool {
    ctx.guest_holder.is_some()
        && ctx.placed.is_none()
        && (ctx.parent.is_none() || ctx.link.is_none())
}

// A guest can configure the ordinary unlinked wearer's own Pump using a
// borrowed sample. The existing closed-carrier pump never ticks on the guest.
fn guest_pump_scope(ctx: Context) -> bool {
    ctx.guest_holder.is_some()
        && ctx.placed.is_none()
        && ctx.link.is_none()
        && ctx.parent.is_none_or(|parent| parent.link.is_none())
        && ctx.infinity == 0
        && !ctx.admin
}

pub(super) fn guest_pump_page(ctx: Context, page: u8) -> bool {
    guest_pump_scope(ctx) && pump::index(page).is_some()
}

pub(super) fn guest_pump_edit(ctx: Context, tag: u64) -> bool {
    guest_pump_page(ctx, ctx.page) && pump::Pump::is_configuration(tag)
}

// Manual XP and the ordinary linked child's Battery compare the exact
// displayed wrapper and current physical payer. Tank is a separate route.
pub(super) fn guest_resource_page(ctx: Context, page: u8) -> bool {
    (guest_resources(ctx) && resource_page(page))
        || (guest_linked_child(ctx) && xp::index(page).is_some())
        || guest_linked_battery(ctx, page)
}

pub(super) fn guest_linked_battery(ctx: Context, page: u8) -> bool {
    guest_linked_child(ctx) && ctx.infinity == 0 && !ctx.admin && battery::index(page).is_some()
}

// Compare physical identities only: carrying a different real Ender member
// is not carrying either the exposed wrapper or the consenting wearer's bag.
// The action callback already validates the physical wearer, viewer, reach
// and duplicate custody. For the newly admitted linked child, recheck that
// the same ordinary parent's saved sharing flag is still true inside STORE_LOCK.
pub(super) fn guest_linked_child_consent(store: &Store, ctx: Context) -> bool {
    !guest_linked_child(ctx)
        || store
            .bags
            .get(&ctx.root().0)
            .is_some_and(|bag| bag.settings.another_player_can_open)
}

pub(super) fn guest_resource_carrier(ctx: Context, raw: &[u8]) -> bool {
    stack_bag(raw).is_some_and(|(id, _)| id == ctx.bag || id == ctx.root().0)
}

pub(super) fn resource_navigation(ctx: Context, tag: u64) -> Option<Destination> {
    if ctx.page == UPGRADES {
        for (first_tag, first_page) in [
            (TANK_OPEN, tank::FIRST_PAGE),
            (BATTERY_OPEN, battery::FIRST_PAGE),
            (XP_OPEN, xp::FIRST_PAGE),
        ] {
            if (first_tag..first_tag + u64::from(MAX_UPGRADES)).contains(&tag) {
                return Some(Destination::Page(first_page + (tag - first_tag) as u8));
            }
        }
    }
    (resource_page(ctx.page) && tag == u64::from(UPGRADES)).then_some(Destination::Page(UPGRADES))
}

pub(super) fn resource_view_live(world: World<'_>, host: &Host, ctx: Context) -> bool {
    host.entities
        .with_entity(world, ctx.owner.entity, |viewer| {
            if !ctx.owner.matches(viewer) || !authorized_context(world, viewer, ctx) {
                return false;
            }
            if let Some(holder) = ctx.guest_holder {
                let linked_battery = guest_linked_battery(ctx, ctx.page)
                    && viewer
                        .as_player()
                        .is_some_and(|player| !host.menus.gamemaster(&player));
                return (guest_resources(ctx) || linked_battery)
                    && guest_write_allowed(world, viewer, ctx, holder);
            }
            let (id, tier) = ctx.root();
            ctx.placed.is_some() || nerfs::active_carrier(world, viewer, id, tier)
        })
        .unwrap_or(false)
}

pub(super) fn guest_tank_exchange(ctx: Context, tag: u64) -> bool {
    guest_resources(ctx) && tank::index(ctx.page).is_some() && tag == tank::EXCHANGE
}

pub(super) fn guest_medicine(ctx: Context) -> bool {
    // Linked and ordinary child screens edit the admitted wrapper, not the
    // wearer's private settings. The actual held parent and canonical wrapper
    // are still checked for each change; passive primary selection is unchanged.
    ctx.guest_holder.is_some()
        && ctx.placed.is_none()
        && (ctx.parent.is_none() || ctx.link.is_none() || guest_linked_child(ctx))
}

// The first guest capture-control route is the finite, ordinary worn root.
pub(super) fn guest_mob_page(ctx: Context, page: u8) -> bool {
    ctx.guest_holder.is_some()
        && ctx.placed.is_none()
        && ctx.parent.is_none()
        && ctx.link.is_none()
        && !ctx.inception
        && !ctx.admin
        && ctx.infinity == 0
        && mob_catcher::menu_page(page).is_some()
}

pub(super) fn guest_mob_release(ctx: Context, tag: u64) -> bool {
    guest_mob_page(ctx, ctx.page)
        && (mob_catcher::RELEASE..mob_catcher::RELEASE + PAGE_SIZE as u64).contains(&tag)
}

pub(super) fn guest_inception_order(ctx: Context, tag: u64) -> bool {
    ctx.guest_holder.is_some()
        && ctx.placed.is_none()
        && ctx.parent.is_none()
        && ctx.link.is_none()
        && ctx.inception
        && !ctx.admin
        && ctx.infinity == 0
        && ctx.page == UPGRADES
        && tag == inception::ORDER
}

pub(super) fn guest_filter_page(ctx: Context, page: u8) -> bool {
    (FILTER_PAGE..FILTER_PAGE + MAX_UPGRADES).contains(&page)
        || guest_medicine(ctx) && alchemy::extra_filter_slot(page).is_some()
}

/// AnotherPlayer::onUpgradeChanged and BackpackContainer::openSettings use the
/// same worn wrapper. Neither player's private templates nor the wearer's
/// sharing preference are shared bag pages.
pub(super) fn guest_destination_supported(ctx: Context, destination: Destination) -> bool {
    match destination {
        Destination::Page(page) if page < UPGRADES => {
            ctx.selector_page() == Some(page)
                || ctx.page < UPGRADES && page.abs_diff(ctx.page) <= 1
                || ctx.page == UPGRADES && page == 0
                || ctx.settings_page().is_some_and(|(_, back)| back == page)
        }
        Destination::Page(page) if page == UPGRADES => {
            ctx.page <= UPGRADES
                || guest_filter_page(ctx, ctx.page)
                || workstation_page(ctx.page)
                || guest_resource_page(ctx, ctx.page)
                || guest_pump_page(ctx, ctx.page)
                || guest_mob_page(ctx, ctx.page)
        }
        Destination::Page(page) if guest_pump_page(ctx, page) => {
            ctx.page == UPGRADES || ctx.page == page
        }
        Destination::Page(page) if guest_mob_page(ctx, page) => {
            (ctx.page == UPGRADES && page == mob_catcher::MENU)
                || (guest_mob_page(ctx, ctx.page) && page.abs_diff(ctx.page) <= 1)
        }
        Destination::Page(page) if guest_resource_page(ctx, page) => {
            ctx.page == UPGRADES || ctx.page == page
        }
        Destination::Page(page) if workstation_page(page) => {
            ctx.page == UPGRADES || ctx.page == page
        }
        Destination::CraftTake(_) | Destination::CraftRefill | Destination::CraftNext => {
            processing::craft_index(ctx.page).is_some()
        }
        Destination::StoneSelect(_) | Destination::StoneTake(_) | Destination::StoneRefill => {
            processing::stone_index(ctx.page).is_some()
        }
        Destination::SmithTake(_) => processing::smith_index(ctx.page).is_some(),
        Destination::AnvilTake(_) => processing::anvil_index(ctx.page).is_some(),
        Destination::RecipeShift => processing::recipe_index(ctx.page).is_some(),
        Destination::Page(page) if guest_filter_page(ctx, page) => {
            (ctx.page == UPGRADES && alchemy::extra_filter_slot(page).is_none())
                || ctx.page == page
                || (guest_medicine(ctx)
                    && guest_filter_page(ctx, ctx.page)
                    && ctx.filter_slot().is_some_and(|slot| {
                        [alchemy::PREVIOUS, alchemy::NEXT]
                            .into_iter()
                            .any(|tag| alchemy::turn_page(ctx.page, slot, tag) == Some(page))
                    }))
        }
        Destination::RefreshFilter(page) => guest_filter_page(ctx, ctx.page) && page == ctx.page,
        Destination::RefreshCargo(page) => page == ctx.page && page < UPGRADES,
        Destination::Page(page) if (MEMORY_PAGE..NOSORT_PAGE + UPGRADES).contains(&page) => {
            ctx.page < UPGRADES
                && (page == MEMORY_PAGE + ctx.page || page == NOSORT_PAGE + ctx.page)
                || ctx.page == page
        }
        Destination::Page(page) if (DISPLAY_PAGE..DISPLAY_PAGE + UPGRADES).contains(&page) => ctx
            .settings_page()
            .is_some_and(|(_, back)| page == DISPLAY_PAGE + back),
        Destination::Page(page) => {
            guest_can_select_child(ctx) && ctx.page < UPGRADES && page == SELECTOR + ctx.page
        }
        Destination::Child(slot) => {
            guest_can_select_child(ctx) && ctx.selector_page().is_some() && slot < ctx.slots
        }
        Destination::HoveredChild(slot, _) => {
            guest_can_select_child(ctx) && ctx.page < UPGRADES && slot < ctx.slots
        }
        Destination::Parent => ctx.parent.is_some() && ctx.page < UPGRADES,
        _ => false,
    }
}

/// Only edits to the actual bag settings belonging to this live page. Do not
/// route a guest to templates, the sharing toggle, or owner-only operations.
pub(super) fn guest_settings_edit(ctx: Context, tag: u64) -> bool {
    let Some((memory, _)) = ctx.settings_page() else {
        return false;
    };
    if ctx.display_page() {
        return (DISPLAY_SLOT..DISPLAY_SLOT + PAGE_SIZE as u64).contains(&tag)
            || matches!(
                tag,
                DISPLAY_ROTATE_LEFT
                    | DISPLAY_ROTATE_RIGHT
                    | DISPLAY_DEPTH_DOWN
                    | DISPLAY_DEPTH_UP
                    | DISPLAY_DEPTH_RESET
                    | DISPLAY_COLOR
            );
    }
    matches!(tag, SETTINGS_SELECT_ALL | SETTINGS_CLEAR_ALL)
        || if memory {
            tag == MEMORY_COMPONENTS
                || (MEMORY_TOGGLE..MEMORY_TOGGLE + PAGE_SIZE as u64).contains(&tag)
        } else {
            tag == SORT_MODE || (NOSORT_TOGGLE..NOSORT_TOGGLE + PAGE_SIZE as u64).contains(&tag)
        }
}

// These controls edit only the installed filter through its existing exact-stack
// compare and read the active guest's own cursor; a ghost sample is never a debit.
pub(super) fn auto_cooking_control(tag: u64) -> bool {
    matches!(tag, 527..=533 | 536)
        || (processing::COOK_INPUT_GHOST..processing::COOK_FUEL_GHOST + 20).contains(&tag)
}

pub(super) fn guest_cooking_edit(ctx: Context, tag: u64) -> bool {
    (ctx.parent.is_none()
        || (ctx.link.is_none() && ctx.placed.is_none())
        || guest_linked_child(ctx))
        && processing::cooking_page_kind(ctx.page).is_some()
        && auto_cooking_control(tag)
}

pub(super) fn guest_filter_edit(ctx: Context, tag: u64) -> bool {
    guest_filter_page(ctx, ctx.page)
        && ((GHOST..FILTER_TARGET + PAGE_SIZE as u64).contains(&tag)
            || guest_medicine(ctx) && alchemy::worn_rule_control(ctx.page, tag))
}

pub(super) fn guest_navigation(ctx: Context, tag: u64, quick_move: bool) -> Option<Destination> {
    let destination = if let Some(destination) = workstation_navigation(ctx, tag, quick_move) {
        destination
    } else if let Some(destination) = resource_navigation(ctx, tag) {
        destination
    } else if ctx.page == UPGRADES
        && guest_pump_scope(ctx)
        && (pump::OPEN..pump::OPEN + u64::from(MAX_UPGRADES)).contains(&tag)
    {
        Destination::Page(pump::FIRST_PAGE + (tag - pump::OPEN) as u8)
    } else if guest_medicine(ctx)
        && guest_filter_page(ctx, ctx.page)
        && let Some(page) = ctx
            .filter_slot()
            .and_then(|slot| alchemy::turn_page(ctx.page, slot, tag))
    {
        Destination::Page(page)
    } else if tag == RETURN_PARENT && ctx.parent.is_some() {
        Destination::Parent
    } else if let Some(slot) = ctx
        .selector_page()
        .and_then(|_| tag.checked_sub(OPEN_CHILD))
        .and_then(|slot| usize::try_from(slot).ok())
    {
        Destination::Child(slot)
    } else {
        Destination::Page(u8::try_from(tag).ok()?)
    };
    guest_destination_supported(ctx, destination).then_some(destination)
}

pub(super) fn placed_destination_supported(page: u8, destination: Destination) -> bool {
    match destination {
        Destination::Page(page) | Destination::RefreshFilter(page) => placed_page_supported(page),
        Destination::RefreshCargo(page) => page < UPGRADES,
        Destination::Templates(_) => true,
        Destination::Child(_) => (SELECTOR..SELECTOR + UPGRADES).contains(&page),
        Destination::HoveredChild(_, _) => page < UPGRADES,
        Destination::Parent => true,
        Destination::Link | Destination::Unlink | Destination::ClearLinker => page == 0,
        Destination::Process(_) => page == processing::PAGE,
        Destination::RecipeChoice(_) => processing::is_choice_page(page),
        Destination::CraftTake(_) | Destination::CraftRefill | Destination::CraftNext => {
            processing::craft_index(page).is_some()
        }
        Destination::StoneSelect(_) | Destination::StoneTake(_) | Destination::StoneRefill => {
            processing::stone_index(page).is_some()
        }
        Destination::SmithTake(_) => processing::smith_index(page).is_some(),
        Destination::AnvilTake(_) => processing::anvil_index(page).is_some(),
        Destination::RecipeShift => processing::recipe_index(page).is_some(),
        Destination::Jukebox(_) => jukebox_slot(page).is_some(),
    }
}
