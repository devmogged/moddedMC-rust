use moddedmc_api::{
    RegistrationError,
    services::create_contraption::{self, Offer, Replacement},
};

use super::{BLOCK_SPOUT, COOLER, cooler_effects, smithing_runtime, states};

pub(super) fn register() -> Result<(), RegistrationError> {
    let hooks = create_contraption::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for block in [COOLER, BLOCK_SPOUT, smithing_runtime::ID] {
        if !hooks.declare(block, transform, |_, _, _| {}) {
            return Err(RegistrationError::InvalidDefinition);
        }
    }
    if !hooks.declare_movement(COOLER, cooler_effects::moving) {
        return Err(RegistrationError::InvalidDefinition);
    }
    Ok(())
}

fn transform(offer: Offer<'_>) -> Option<Replacement> {
    // StructureTransform uses right-handed turns. A horizontal block flips
    // on a half roll only when the facing is perpendicular to the axis.
    let rotate = |face: usize| match (offer.axis, offer.turns) {
        (1, turns) => (face + 4 - usize::from(turns)) % 4,
        (0, 2) if face.is_multiple_of(2) => (face + 2) % 4,
        (2, 2) if !face.is_multiple_of(2) => (face + 2) % 4,
        _ => face,
    };
    let state = if let Some(&(face, heat)) = states().by_id.get(&offer.state) {
        states().lookup(rotate(face), heat)?
    } else if let Some(face) = smithing_runtime::face(offer.state) {
        smithing_runtime::state(rotate(face))?
    } else {
        // The Block Spout always points down.
        offer.state
    };
    Some(Replacement {
        state,
        nbt: offer.nbt.to_vec(),
    })
}
