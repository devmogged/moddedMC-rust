//! Generated from released literal Item.Properties stack operands.
//! This is a requested input, not independent native admission or gameplay proof.

pub(crate) const DINOSAUR_TRAIN_STACK_LIMIT: i32 = 1;
pub(crate) const HEAVY_BONE_STACK_LIMIT: i32 = 16;

pub(crate) fn native_stack_limit(id: &str) -> Option<i32> {
    Some(match id {
        "alexscaves:dinosaur_train" => DINOSAUR_TRAIN_STACK_LIMIT,
        "alexscaves:heavy_bone" => HEAVY_BONE_STACK_LIMIT,
        _ => return None,
    })
}
