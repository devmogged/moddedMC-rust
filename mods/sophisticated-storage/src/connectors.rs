use moddedmc_api::{
    RegistrationError, Registry,
    content::{Block, BlockMaterial, Content, State},
};

use crate::{API, wood};

const SUFFIX: &str = "_storage_connector";

pub(crate) fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for wood in wood::TYPES {
        let id = format!("sophisticatedstorage:{wood}{SUFFIX}");
        let model = format!("sophisticatedstorage:block/{wood}{SUFFIX}");
        let planks = format!("minecraft:{wood}_planks");
        let wood_name = wood
            .split('_')
            .map(|word| {
                let mut letters = word.chars();
                let first = letters
                    .next()
                    .map_or(String::new(), |first| first.to_uppercase().to_string());
                first + letters.as_str()
            })
            .collect::<Vec<_>>()
            .join(" ");
        content.add_block(
            reg,
            &Block {
                id: &id,
                display_name: &format!("{wood_name} Storage Connector"),
                entity: &id,
                item_model: &model,
                states: &[State {
                    properties: "opaque=true",
                    physical: &planks,
                    model: &model,
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape: &[],
                }],
            },
            None,
        )?;
        content.set_block_material(
            reg,
            &id,
            &BlockMaterial {
                template: &planks,
                hardness: Some(2.5),
                map_color: Some("wood"),
            },
        )?;
    }
    Ok(())
}

pub(crate) fn is_connector(state: u32) -> bool {
    API.get()
        .and_then(|api| api.content.describe_state(state))
        .is_some_and(|selector| {
            selector
                .strip_prefix("sophisticatedstorage:")
                .and_then(|path| path.split_once('['))
                .and_then(|(path, _)| path.strip_suffix(SUFFIX))
                .is_some_and(|wood| wood::TYPES.contains(&wood))
        })
}
