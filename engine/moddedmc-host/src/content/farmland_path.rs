//! Registered states use their declared physical block, not their client display carrier.
//! Only farmland inherits a specialized path rule here. For unrelated templates the
//! existing logical shape/fluid fallback must remain unchanged.

use super::{
    Block, BlockBehaviour, BlockState, DefaultBlockBehaviour, PathComputationType, content,
};
use pumpkin_core::block::blocks::farmland::FarmlandBlock;

pub(super) fn fallback(state: &BlockState, mode: PathComputationType) -> bool {
    let template = content::physical_state(state.id).to_state();
    from_template(state, template, mode)
}

fn from_template(state: &BlockState, template: &BlockState, mode: PathComputationType) -> bool {
    if template.id.to_block() == &Block::FARMLAND {
        FarmlandBlock.is_pathfindable(template, mode)
    } else {
        DefaultBlockBehaviour.is_pathfindable(state, mode)
    }
}

#[cfg(test)]
mod tests {
    use super::from_template;
    use super::{Block, BlockBehaviour, DefaultBlockBehaviour, FarmlandBlock, PathComputationType};

    #[test]
    fn every_farmland_moisture_denies_a_route_through_the_block() {
        assert_eq!(Block::FARMLAND.states.len(), 8);
        for template in Block::FARMLAND.states {
            for mode in [
                PathComputationType::Land,
                PathComputationType::Air,
                PathComputationType::Water,
            ] {
                let actual = from_template(Block::AIR.default_state, template, mode);
                assert_eq!(actual, FarmlandBlock.is_pathfindable(template, mode));
                assert!(!actual);
            }
        }
    }

    #[test]
    fn unrelated_templates_keep_the_logical_shape_and_fluid_rule() {
        for logical in [
            Block::AIR.default_state,
            Block::STONE.default_state,
            Block::WATER.default_state,
        ] {
            for mode in [
                PathComputationType::Land,
                PathComputationType::Air,
                PathComputationType::Water,
            ] {
                assert_eq!(
                    from_template(logical, Block::DIRT.default_state, mode),
                    DefaultBlockBehaviour.is_pathfindable(logical, mode),
                );
            }
        }
    }
}
