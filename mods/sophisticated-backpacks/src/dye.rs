//! Pure backpack dye matching and assembly for the dynamic crafting adapter.
use fastnbt::Value;
use std::collections::HashMap;

pub const DEFAULT_MAIN: u32 = 0xffcc613a;
pub const DEFAULT_ACCENT: u32 = 0xff622e1a;
// The Java components belong to Sophisticated Core, not Backpacks. Keep
// their names inside the portable custom-data component and migrate colors
// written by older builds without touching the carrier's storage identity.
pub(super) const MAIN: &str = "sophisticatedcore:main_color";
pub(super) const ACCENT: &str = "sophisticatedcore:accent_color";
const LEGACY_MAIN: &str = "sophisticatedbackpacks:main_color";
const LEGACY_ACCENT: &str = "sophisticatedbackpacks:accent_color";
pub(super) const RECIPE_PREFIX: &str = "sophisticated-backpacks:dye_";

/// Native crafting supplies the full 2x2 or 3x3 grid and consumes the inputs.
pub(super) fn finish(name: &str, finish: &super::Finish<'_>) -> Option<super::Finished> {
    let width = match finish.grid.len() {
        4 => 2,
        9 => 3,
        _ => return None,
    };
    let expected = format!("{}{name}", super::NS);
    let result = assemble(width, &finish.grid)?;
    if super::item_id(&result).as_deref() != Some(expected.as_str())
        || super::item_id(finish.result).as_deref() != Some(expected.as_str())
    {
        return None;
    }
    Some(super::Finished {
        result,
        remainders: Vec::new(),
    })
}

pub(super) fn dye_rgb(id: &str) -> Option<u32> {
    color_rgb(id.strip_prefix("minecraft:")?.strip_suffix("_dye")?)
}

pub(super) fn color_rgb(color: &str) -> Option<u32> {
    Some(match color {
        "white" => 0xf9fffe,
        "orange" => 0xf9801d,
        "magenta" => 0xc74ebd,
        "light_blue" => 0x3ab3da,
        "yellow" => 0xfed83d,
        "lime" => 0x80c71f,
        "pink" => 0xf38baa,
        "gray" => 0x474f52,
        "light_gray" => 0x9d9d97,
        "cyan" => 0x169c9c,
        "purple" => 0x8932b8,
        "blue" => 0x3c44aa,
        "brown" => 0x835432,
        "green" => 0x5e7c16,
        "red" => 0xb02e26,
        "black" => 0x1d1d21,
        _ => return None,
    })
}

pub(super) fn blend(base: u32, default: u32, dyes: &[u32]) -> u32 {
    if dyes.is_empty() {
        return base;
    }
    let mut sums = [0; 3];
    let mut max_sum = 0;
    let mut count = 0;
    for color in (base != default)
        .then_some(base)
        .into_iter()
        .chain(dyes.iter().copied())
    {
        let rgb = [(color >> 16) & 255, (color >> 8) & 255, color & 255];
        for (sum, channel) in sums.iter_mut().zip(rgb) {
            *sum += channel;
        }
        max_sum += rgb[0].max(rgb[1]).max(rgb[2]);
        count += 1;
    }
    let avg = sums.map(|sum| sum / count);
    let max = avg[0].max(avg[1]).max(avg[2]);
    let rgb = if max == 0 {
        [0; 3]
    } else {
        let brightness = max_sum as f32 / count as f32;
        avg.map(|channel| (channel as f32 * brightness / max as f32) as u32)
    };
    0xff000000 | (rgb[0] << 16) | (rgb[1] << 8) | rgb[2]
}

pub(super) fn register_wash(reg: &mut super::Registry<'_>) -> Result<(), super::RegistrationError> {
    use moddedmc_api::interaction::{self, InteractionExtension};
    let Ok(interaction) = interaction::require() else {
        return Ok(());
    };
    // Older Hosts keep the existing placement/menu path. The new wash must
    // never approximate two independent inventory and fluid edits.
    if interaction
        .require_extension(InteractionExtension::PreUseRay)
        .is_err()
        || moddedmc_api::multi_entity_cas::require_player_cells().is_err()
    {
        return Ok(());
    }
    interaction.on_pre_use_ray(reg, |ray| super::water_wash::use_water(ray, wash))
}

fn wash(raw: &[u8]) -> super::water_wash::Wash {
    use super::water_wash::Wash;
    let Some(id) = super::item_id(raw) else {
        return Wash::Pass;
    };
    if super::tier(&id).is_none() {
        return Wash::Pass;
    }
    let reset = || {
        super::carrier(raw)?;
        let mut fields = super::stack_fields(raw)?;
        let old = existing_colors(&fields)?;
        if old == [DEFAULT_MAIN, DEFAULT_ACCENT] {
            return Some(Wash::Refuse); // released default bag has no wash
        }
        set_colors(&mut fields, DEFAULT_MAIN, DEFAULT_ACCENT)?;
        Some(Wash::Lower(fastnbt::to_bytes(&fields).ok()?))
    };
    reset().unwrap_or(Wash::Refuse)
}

fn existing_colors(fields: &HashMap<String, Value>) -> Option<[u32; 2]> {
    let Some(parts) = fields.get("components") else {
        return Some([DEFAULT_MAIN, DEFAULT_ACCENT]);
    };
    let Value::Compound(parts) = parts else {
        return None;
    };
    let Some(data) = parts.get("minecraft:custom_data") else {
        return Some([DEFAULT_MAIN, DEFAULT_ACCENT]);
    };
    let Value::Compound(data) = data else {
        return None;
    };
    let main = if data.contains_key(MAIN) {
        MAIN
    } else {
        LEGACY_MAIN
    };
    let accent = if data.contains_key(ACCENT) {
        ACCENT
    } else {
        LEGACY_ACCENT
    };
    Some([
        read_color(data, main, DEFAULT_MAIN)?,
        read_color(data, accent, DEFAULT_ACCENT)?,
    ])
}

fn read_color(data: &HashMap<String, Value>, key: &str, default: u32) -> Option<u32> {
    match data.get(key) {
        None => Some(default),
        Some(Value::Int(color)) => Some(*color as u32),
        _ => None,
    }
}

/// Assemble a valid 2x2/3x3 recipe, including the backpack's complete component
/// patch. The caller must perform native crafting consumption separately.
pub fn assemble(width: usize, grid: &[&[u8]]) -> Option<Vec<u8>> {
    if !(1..=3).contains(&width)
        || grid.is_empty()
        || grid.len() > width * 3
        || !grid.len().is_multiple_of(width)
    {
        return None;
    }
    let mut bag = None;
    let mut dyes = Vec::new();
    for (slot, raw) in grid.iter().enumerate() {
        if raw.is_empty() {
            continue;
        }
        let fields = super::stack_fields(raw)?;
        if !matches!(fields.get("count"), Some(Value::Int(count)) if *count > 0) {
            return None;
        }
        let Value::String(id) = fields.get("id")? else {
            return None;
        };
        if super::tier(id).is_some() {
            super::carrier(raw)?;
            if bag.replace((slot % width, fields)).is_some() {
                return None;
            }
        } else {
            dyes.push((slot % width, dye_rgb(id)?));
        }
    }
    let (column, mut fields) = bag?;
    if dyes.is_empty() {
        return None;
    }
    let [main, accent] = existing_colors(&fields)?;
    let main_dyes: Vec<_> = dyes
        .iter()
        .filter_map(|&(col, rgb)| (col <= column).then_some(rgb))
        .collect();
    let accent_dyes: Vec<_> = dyes
        .iter()
        .filter_map(|&(col, rgb)| (col >= column).then_some(rgb))
        .collect();
    set_colors(
        &mut fields,
        blend(main, DEFAULT_MAIN, &main_dyes),
        blend(accent, DEFAULT_ACCENT, &accent_dyes),
    )?;
    fastnbt::to_bytes(&fields).ok()
}

/// The native item-model colors are a projection of the same two owned
/// Core channels. Keep all other physical item components intact.
fn set_colors(fields: &mut HashMap<String, Value>, main: u32, accent: u32) -> Option<()> {
    let Value::Compound(components) = fields
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    components.remove("!minecraft:custom_data");
    let Value::Compound(data) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    data.remove(LEGACY_MAIN);
    data.remove(LEGACY_ACCENT);
    data.insert(MAIN.into(), Value::Int(main as i32));
    data.insert(ACCENT.into(), Value::Int(accent as i32));
    if let Some(removed) = components.get("!minecraft:custom_model_data")
        && (components.contains_key("minecraft:custom_model_data")
            || !matches!(removed, Value::Compound(fields) if fields.is_empty()))
    {
        return None;
    }
    components.remove("!minecraft:custom_model_data");
    let Value::Compound(model) = components
        .entry("minecraft:custom_model_data".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    let Value::List(colors) = model
        .entry("colors".into())
        .or_insert_with(|| Value::List(Vec::new()))
    else {
        return None;
    };
    if colors.len() < 2 {
        colors.resize(2, Value::Int(0));
    }
    colors[0] = Value::Int(main as i32);
    colors[1] = Value::Int(accent as i32);
    Some(())
}

#[cfg(test)]
mod wash_tests {
    use super::*;

    #[test]
    fn clearing_two_colors_preserves_the_marked_carrier_and_other_model_data() {
        let main = 0xff00_00ff_u32 as i32;
        let accent = 0xffff_0000_u32 as i32;
        let Value::Compound(mut bag) = fastnbt::nbt!({"id":"sophisticatedbackpacks:backpack", "count":1,
            "components":{"minecraft:custom_data":{"sophisticatedbackpacks:main_color":main,
                "sophisticatedcore:accent_color":accent,"WashMarker":7},
                "minecraft:custom_model_data":{"colors":[main,accent,73],"strings":["keep"]}}})
        else {
            panic!("compound")
        };
        let raw = fastnbt::to_bytes(&bag).unwrap();
        let super::super::water_wash::Wash::Lower(after) = wash(&raw) else {
            panic!("colored")
        };
        let fields = super::super::stack_fields(&after).unwrap();
        assert_eq!(
            existing_colors(&fields),
            Some([DEFAULT_MAIN, DEFAULT_ACCENT])
        );
        set_colors(&mut bag, DEFAULT_MAIN, DEFAULT_ACCENT).unwrap();
        assert_eq!(fields, bag);
        assert!(matches!(
            wash(&after),
            super::super::water_wash::Wash::Refuse
        ));
    }
}
