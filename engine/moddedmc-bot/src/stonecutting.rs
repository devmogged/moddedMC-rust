//! Find the button in the server's 26.3 selectable recipe list, in display order.
use pumpkin_data::{data_component_impl::ItemModelImpl, item::Item, packet::CURRENT_MC_VERSION};
use pumpkin_protocol::{
    VarInt,
    codec::item_stack_seralizer::ItemStackSerializer,
    ser::{NetworkReadExt as _, ReadingError},
};

fn length(bytes: &mut &[u8], offset: i32) -> Result<usize, ReadingError> {
    // Every list element consumes at least one byte.
    bytes
        .get_var_int()?
        .0
        .checked_sub(offset)
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| *n <= bytes.len())
        .ok_or_else(|| ReadingError::Message("invalid recipe list length".into()))
}

pub fn button(
    mut bytes: &[u8],
    input: u16,
    output: &str,
    count: u8,
) -> Result<VarInt, ReadingError> {
    for _ in 0..length(&mut bytes, 0)? {
        bytes.get_str()?;
        for _ in 0..length(&mut bytes, 0)? {
            bytes.get_var_int()?;
        }
    }
    let mut index = 0;
    for _ in 0..length(&mut bytes, 0)? {
        let mut visible = false;
        // Ingredient.CONTENTS_STREAM_CODEC sends a direct holder set with size + 1.
        for _ in 0..length(&mut bytes, 1)? {
            visible |= bytes.get_var_int()?.0 == i32::from(input);
        }
        let matches = match bytes.get_var_int()?.0 {
            0 => false,
            4 => {
                let id = bytes.get_var_int()?.0;
                count == 1 && Item::from_registry_key(output).is_some_and(|i| i32::from(i.id) == id)
            }
            5 => {
                let stack = ItemStackSerializer::read_template_with_version(
                    &mut bytes,
                    &CURRENT_MC_VERSION,
                )?
                .0;
                let model = stack
                    .get_data_component::<ItemModelImpl>()
                    .filter(|model| !model.id.starts_with("minecraft:"));
                stack.item_count == count
                    && model.map_or_else(|| stack.item.has_id(output), |model| model.id == output)
            }
            kind => {
                return Err(ReadingError::Message(format!(
                    "unsupported stonecutter display {kind}"
                )));
            }
        };
        if visible {
            if matches {
                return Ok(VarInt(index));
            }
            index += 1;
        }
    }
    Err(ReadingError::Message(format!(
        "no {output} x{count} among {index} stonecutter choices"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_counts_only_matching_inputs_and_distinguishes_stack_sizes() {
        let data = [
            1, 1, b'x', 2, 1, 2, // one property set
            3, 2, 2, 5, 4, 2, 0, 0, // granite only
            2, 1, 5, 4, 1, 0, 0, // stone, wrong count
            3, 1, 2, 5, 4, 2, 0, 0, // stone or granite, two diorite
        ];
        assert!(matches!(
            button(&data, 1, "minecraft:diorite", 2),
            Ok(VarInt(1))
        ));
        assert!(button(&data[..data.len() - 1], 1, "minecraft:diorite", 2).is_err());
        assert!(button(&[0, 1, 0], 1, "minecraft:diorite", 2).is_err());
    }
}
