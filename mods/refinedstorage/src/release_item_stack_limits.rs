//! Generated from released literal Item.Properties stack operands.
//! This is a requested input, not independent native admission or gameplay proof.

pub(crate) const WIRELESS_GRID_STACK_LIMIT: i32 = 1;

pub(crate) fn native_stack_limit(id: &str) -> Option<i32> {
    Some(match id {
        "refinedstorage:creative_wireless_grid" => WIRELESS_GRID_STACK_LIMIT,
        "refinedstorage:wireless_grid" => WIRELESS_GRID_STACK_LIMIT,
        _ => return None,
    })
}
