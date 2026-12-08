use moddedmc_api::abi::{self, EntityRef, Str, Vec3, WorldRef};
use pumpkin_core::world::HandDrop;
use pumpkin_util::{Hand, math::vector3::Vector3};

pub static TABLE: abi::LivingHandDropV1 = abi::LivingHandDropV1 {
    size: size_of::<abi::LivingHandDropV1>(),
    drop: drop_hand,
};

unsafe extern "C" fn drop_hand(
    raw: WorldRef,
    owner: EntityRef,
    main_hand: bool,
    expected: Str,
    count: u8,
    position: Vec3,
    velocity: Vec3,
    pickup_delay: u8,
    extended_lifetime: bool,
) -> bool {
    // SAFETY: world and entity handles are borrowed for the active callback.
    let (Some(world), Some(owner), Some(expected)) = (
        unsafe { crate::content::world(raw) },
        unsafe { crate::content::entity(owner) },
        crate::stacks::read_stack(expected),
    ) else {
        return false;
    };
    if owner.get_player().is_some_and(|player| {
        !matches!(
            crate::interaction::transaction_hand(player),
            Ok(crate::interaction::TransactionAccess::Live)
        )
    }) {
        return false;
    }
    let owner_world = owner.get_entity().world.load_full();
    if !std::ptr::eq(world, owner_world.as_ref()) {
        return false;
    }
    owner_world.drop_living_hand(
        owner,
        HandDrop {
            hand: if main_hand { Hand::Right } else { Hand::Left },
            expected: &expected,
            count,
            position: Vector3::new(position.0[0], position.0[1], position.0[2]),
            velocity: Vector3::new(velocity.0[0], velocity.0[1], velocity.0[2]),
            pickup_delay,
            extended_lifetime,
        },
    )
}
