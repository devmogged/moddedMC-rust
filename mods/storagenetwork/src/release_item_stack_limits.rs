//! Generated from released literal Item.Properties stack operands.
//! This is a requested input, not independent native admission or gameplay proof.

pub(crate) const BUILDER_REMOTE_STACK_LIMIT: i32 = 1;
pub(crate) const COLLECTOR_REMOTE_STACK_LIMIT: i32 = 1;
pub(crate) const CRAFTING_REMOTE_STACK_LIMIT: i32 = 1;
pub(crate) const EXPANDED_REMOTE_STACK_LIMIT: i32 = 1;
pub(crate) const INVENTORY_REMOTE_STACK_LIMIT: i32 = 1;
pub(crate) const PICKER_REMOTE_STACK_LIMIT: i32 = 1;

pub(crate) fn native_stack_limit(id: &str) -> Option<i32> {
    Some(match id {
        "storagenetwork:builder_remote" => BUILDER_REMOTE_STACK_LIMIT,
        "storagenetwork:collector_remote" => COLLECTOR_REMOTE_STACK_LIMIT,
        "storagenetwork:crafting_remote" => CRAFTING_REMOTE_STACK_LIMIT,
        "storagenetwork:expanded_remote" => EXPANDED_REMOTE_STACK_LIMIT,
        "storagenetwork:inventory_remote" => INVENTORY_REMOTE_STACK_LIMIT,
        "storagenetwork:picker_remote" => PICKER_REMOTE_STACK_LIMIT,
        _ => return None,
    })
}
