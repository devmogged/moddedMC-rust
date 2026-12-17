//! Storage .137 and Core 1.5.48: one container and dye slots grouped by column.
use moddedmc_api::{
    RegistrationError, Registry,
    crafting::{self, Finished, NativeRecipe},
};

use crate::{
    blocks, cooking,
    decoration::{self, DYES},
    filters,
    inventory::{Compound, decode_stack},
};

// The internal serializer is owned by the loaded .mmc id, while the
// recipe resource path retains the release namespace and public id. Third-party
// datapacks using the upstream custom type alias are not registered here.
const SERIALIZER: &str = "sophisticated-storage:storage_dye";

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    crafting::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_native_serializers_exact(
            registry,
            &[
                (SERIALIZER, None),
                (crate::barrel_material::SERIALIZER, None),
            ],
            craft,
        )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Input {
    Storage,
    Dye(i32),
    Empty,
}

fn paint_channels(inputs: &[Input], width: usize, height: usize) -> Option<(usize, [Vec<i32>; 2])> {
    if !(1..=3).contains(&width) || !(1..=3).contains(&height) || inputs.len() != width * height {
        return None;
    }
    let mut bases = inputs
        .iter()
        .enumerate()
        .filter(|(_, i)| **i == Input::Storage);
    let base = bases.next()?.0;
    if bases.next().is_some() {
        return None;
    }
    let mut channels = [Vec::new(), Vec::new()];
    for (i, input) in inputs.iter().enumerate() {
        if let Input::Dye(rgb) = *input {
            if i % width <= base % width {
                channels[0].push(rgb);
            }
            if i % width >= base % width {
                channels[1].push(rgb);
            }
        }
    }
    (!channels.iter().all(Vec::is_empty)).then_some((base, channels))
}

fn blended(previous: i32, dyes: &[i32]) -> i32 {
    if dyes.is_empty() {
        return previous;
    }
    let mut totals = [0; 3];
    let mut brightness = 0;
    let mut count = 0;
    // Core excludes its unset/default value (zero). Our saved unset is -1.
    for color in (previous > 0)
        .then_some(previous)
        .into_iter()
        .chain(dyes.iter().copied())
    {
        let channels = [16, 8, 0].map(|shift| (color >> shift) & 255);
        brightness += channels.into_iter().max().unwrap_or(0);
        for (total, channel) in totals.iter_mut().zip(channels) {
            *total += channel;
        }
        count += 1;
    }
    let averages = totals.map(|n| n / count);
    let scale = brightness as f32 / count as f32;
    let brightest = averages.into_iter().max().unwrap_or(0) as f32;
    let [red, green, blue] = averages.map(|n| (n as f32 * scale / brightest) as i32);
    // The host stores RGB in this component; the release's final ARGB alpha
    // is implicit. Zero-brightness 0/0 casts to 0 as in Java.
    (red << 16) | (green << 8) | blue
}

fn dye_color(item: &str) -> Option<i32> {
    let name = item.strip_prefix("minecraft:")?.strip_suffix("_dye")?;
    DYES.iter()
        .find_map(|(id, _, rgb)| (*id == name).then_some(*rgb))
}

fn craft(recipe: &NativeRecipe<'_>) -> Option<Finished> {
    if recipe.serializer == crate::barrel_material::SERIALIZER {
        return crate::barrel_material::craft(recipe);
    }
    if recipe.serializer != SERIALIZER {
        return None;
    }
    let tags = moddedmc_api::tags::require().ok()?;
    let mut stacks = Vec::with_capacity(recipe.grid.len());
    let mut inputs = Vec::with_capacity(recipe.grid.len());
    for raw in &recipe.grid {
        if raw.is_empty() {
            stacks.push(None);
            inputs.push(Input::Empty);
            continue;
        }
        let stack = decode_stack(raw)?;
        let id = filters::item_id(&stack)?;
        if blocks::STORAGE.iter().any(|b| b.id == id) {
            // This matcher handles only dye ingredients.
            // Do not reinterpret a color-looking foreign stack as a dye.
            inputs.push(Input::Storage);
        } else {
            if !tags.contains("item", "c:dyes", id) {
                return None;
            }
            inputs.push(Input::Dye(dye_color(id)?));
        }
        stacks.push(Some(stack));
    }
    let (slot, [main, accent]) =
        paint_channels(&inputs, recipe.width.into(), recipe.height.into())?;
    let mut result: Compound = stacks.get_mut(slot)?.take()?;
    let old = decoration::item_colors(&result)?;
    decoration::tint_item(
        &mut result,
        [blended(old[0], &main), blended(old[1], &accent)],
    )?;
    Some(Finished {
        result: cooking::bytes(&result)?,
        remainders: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packaged_recipe_uses_the_module_owned_serializer() {
        let recipe: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/sophisticatedstorage/recipe/storage_dye.json"
        ))
        .unwrap();
        assert_eq!(recipe["type"].as_str(), Some(SERIALIZER));
        assert!(SERIALIZER.starts_with("sophisticated-storage:"));
    }

    #[test]
    fn dye_column_checks_cover_center_overlap_and_grid_padding() {
        let [r, g, b] = [0xb02e26, 0x5e7c16, 0x3c44aa];
        let grid = [
            Input::Dye(r),
            Input::Empty,
            Input::Dye(b),
            Input::Empty,
            Input::Storage,
            Input::Empty,
            Input::Empty,
            Input::Dye(g),
            Input::Empty,
        ];
        assert_eq!(
            paint_channels(&grid, 3, 3),
            Some((4, [vec![r, g], vec![b, g]]))
        );
        assert_eq!(
            paint_channels(&[Input::Dye(r), Input::Storage], 2, 1),
            Some((1, [vec![r], vec![]]))
        );
        assert!(paint_channels(&[Input::Storage, Input::Storage, Input::Dye(g)], 3, 1).is_none());
        assert!(paint_channels(&[Input::Storage], 1, 1).is_none());
    }

    #[test]
    fn mixing_preserves_default_and_brightness_with_truncated_channel_averages() {
        assert_eq!(blended(-1, &[0xb02e26]), 0xb02e26);
        assert_eq!(blended(0x3c44aa, &[]), 0x3c44aa);
        assert_eq!(blended(-1, &[0, 0]), 0);
        assert_eq!(blended(0xff0000, &[0x0000ff]), 0xff00ff);
        assert_eq!(blended(-1, &[0x010105, 0x010100]), 0x010103);
    }
}
