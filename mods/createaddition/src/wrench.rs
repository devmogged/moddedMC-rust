//! Released IWrenchable rotation for stationary non-motor blocks.
use fastnbt::Value;
use moddedmc_api::{
    content::{self, BlockUpdate, Content},
    interaction::{BlockUseResult, UseBlock},
};
use std::collections::HashMap;

const FACES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];

fn rotated(description: &str, face: u8) -> Option<String> {
    if face >= 6 {
        return None;
    }
    let block = description.split('[').next()?;
    let horizontal = match block {
        "createaddition:portable_energy_interface" | "createaddition:tesla_coil" => false,
        "createaddition:rolling_mill"
        | "createaddition:barbed_wire"
        | "createaddition:liquid_blaze_burner" => true,
        "createaddition:modular_accumulator" | "createaddition:digital_adapter" => {
            return Some(description.to_owned());
        }
        _ => return None,
    };
    if horizontal && face >= 2 {
        return Some(description.to_owned());
    }
    let start = description.find("facing=")? + "facing=".len();
    let end = start + description[start..].find([',', ']'])?;
    let facing = FACES.iter().position(|&f| f == &description[start..end])? as u8;
    let next = crate::servo::clockwise(facing, face);
    if horizontal && next < 2 {
        return None;
    }
    let mut result = description.to_owned();
    result.replace_range(start..end, FACES[next as usize]);
    Some(result)
}

pub(crate) fn is_wrench(args: &UseBlock<'_>) -> bool {
    args.stack
        .read()
        .and_then(|raw| fastnbt::from_bytes::<HashMap<String, Value>>(&raw).ok())
        .is_some_and(
            |data| matches!(data.get("id"), Some(Value::String(id)) if id == "create:wrench"),
        )
}

pub(crate) fn use_block(api: Content, args: &UseBlock<'_>) -> Option<BlockUseResult> {
    let description = api.describe_state(args.state)?;
    let next = rotated(&description, args.face)?;
    if !is_wrench(args) {
        return None;
    }
    if args.sneaking || !args.player.is_some_and(|p| p.may_build()) {
        // Let the Create wrench's shared pickup handle sneak-use, not the
        // rolling mill's ordinary inventory extraction or burner fuel path.
        return Some(BlockUseResult::Pass);
    }
    let Some(state) = api.state(&next) else {
        return Some(BlockUseResult::Fail);
    };
    if state != args.state
        && args.world.write(&[BlockUpdate {
            position: args.position,
            state,
            flags: content::UPDATE_ALL,
        }]) != 1
    {
        return Some(BlockUseResult::Fail);
    }
    Some(BlockUseResult::Success)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn released_rotation_preserves_other_properties() {
        assert_eq!(
            rotated("createaddition:tesla_coil[facing=north,powered=true]", 1).as_deref(),
            Some("createaddition:tesla_coil[facing=east,powered=true]")
        );
        assert_eq!(
            rotated("createaddition:portable_energy_interface[facing=up]", 2).as_deref(),
            Some("createaddition:portable_energy_interface[facing=east]")
        );
        let wire = "createaddition:barbed_wire[facing=west,vertical=true,waterlogged=true]";
        assert_eq!(
            rotated(wire, 1).as_deref(),
            Some("createaddition:barbed_wire[facing=north,vertical=true,waterlogged=true]")
        );
        assert_eq!(rotated(wire, 3).as_deref(), Some(wire));
        let acc = "createaddition:modular_accumulator[bottom=true,top=false]";
        assert_eq!(rotated(acc, 1).as_deref(), Some(acc));
        assert_eq!(rotated("minecraft:stone", 1), None);
    }
}
