// Generated from released literal block boxes by scripts/port_blocks.py.
use moddedmc_api::content::CollisionBox;

pub(crate) const TUBE_STRAIGHT: CollisionBox = CollisionBox {
    min: [0.25, 0.0, 0.25],
    max: [0.75, 1.0, 0.75],
};
pub(crate) const TUBE_TURN_EAST: CollisionBox = CollisionBox {
    min: [0.25, 0.0, 0.25],
    max: [1.0, 0.5, 0.75],
};
pub(crate) const TUBE_TURN_NORTH: CollisionBox = CollisionBox {
    min: [0.25, 0.0, 0.0],
    max: [0.75, 0.5, 0.75],
};
pub(crate) const TUBE_TURN_SOUTH: CollisionBox = CollisionBox {
    min: [0.25, 0.0, 0.25],
    max: [0.75, 0.5, 1.0],
};
pub(crate) const TUBE_TURN_WEST: CollisionBox = CollisionBox {
    min: [0.0, 0.0, 0.25],
    max: [0.75, 0.5, 0.75],
};
