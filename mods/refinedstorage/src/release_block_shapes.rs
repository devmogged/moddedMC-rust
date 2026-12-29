// Generated from released literal block boxes by scripts/port_blocks.py.
use moddedmc_api::content::CollisionBox;

pub(crate) const PORTABLE_GRID_EAST: CollisionBox = CollisionBox {
    min: [0.0, 0.0, 0.0],
    max: [0.825, 1.0, 1.0],
};
pub(crate) const PORTABLE_GRID_HORIZONTAL: CollisionBox = CollisionBox {
    min: [0.0, 0.0, 0.0],
    max: [1.0, 0.825, 1.0],
};
pub(crate) const PORTABLE_GRID_NORTH: CollisionBox = CollisionBox {
    min: [0.0, 0.0, 0.17500000000000004],
    max: [1.0, 1.0, 1.0],
};
pub(crate) const PORTABLE_GRID_SOUTH: CollisionBox = CollisionBox {
    min: [0.0, 0.0, 0.0],
    max: [1.0, 1.0, 0.825],
};
pub(crate) const PORTABLE_GRID_WEST: CollisionBox = CollisionBox {
    min: [0.17500000000000004, 0.0, 0.0],
    max: [1.0, 1.0, 1.0],
};
