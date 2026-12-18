//! BlockHelper.copyProperties for serialized states. The SDK provides state
//! resolution and descriptions, not the Java Property objects themselves.
use std::{collections::BTreeMap, fmt::Write};

use moddedmc_api::content::Content;

type Properties<'a> = BTreeMap<&'a str, &'a str>;

fn split(selector: &str) -> Option<(&str, Properties<'_>)> {
    let Some((block, properties)) = selector.split_once('[') else {
        return Some((selector, BTreeMap::new()));
    };
    let mut result = BTreeMap::new();
    for property in properties.strip_suffix(']')?.split(',') {
        let (name, value) = property.split_once('=')?;
        if name.is_empty() || value.is_empty() || result.insert(name, value).is_some() {
            return None;
        }
    }
    Some((block, result))
}

fn describe(block: &str, props: &Properties<'_>) -> String {
    let mut text = block.to_owned();
    if !props.is_empty() {
        text.push('[');
        for (index, (name, value)) in props.iter().enumerate() {
            if index != 0 {
                text.push(',');
            }
            let _ = write!(&mut text, "{name}={value}");
        }
        text.push(']');
    }
    text
}

fn candidates(property: &str, from: &str, to: &str) -> Option<&'static [&'static str]> {
    let values: &[_] = if [from, to]
        .into_iter()
        .all(|value| matches!(value, "true" | "false"))
    {
        &["true", "false"]
    } else {
        match property {
            "facing" => &["north", "east", "south", "west", "up", "down"],
            "axis" => &["x", "y", "z"],
            "half" => &["top", "bottom", "upper", "lower"],
            "shape" => &[
                "straight",
                "inner_left",
                "inner_right",
                "outer_left",
                "outer_right",
                "north_south",
                "east_west",
                "north_east",
                "north_west",
                "south_east",
                "south_west",
                "ascending_east",
                "ascending_west",
                "ascending_north",
                "ascending_south",
            ],
            "type" => &[
                "top", "bottom", "double", "normal", "sticky", "single", "left", "right",
            ],
            _ => return None,
        }
    };
    (values.contains(&from) && values.contains(&to)).then_some(values)
}

fn shared(
    source: &str,
    target: &str,
    accepts: impl Fn(&str, &str, &str) -> bool,
) -> Option<String> {
    let (from_block, from) = split(source)?;
    let (to_block, mut to) = split(target)?;
    if from_block == to_block {
        return Some(source.to_owned());
    }
    let mut applied = false;
    for (name, value) in &mut to {
        let Some(&old) = from.get(name) else {
            continue;
        };
        if old == *value {
            continue;
        }
        let Some(domain) = candidates(name, old, value) else {
            continue;
        };
        // A six-way facing and a horizontal facing share some values but
        // are not the same Property. Require equal supported domains.
        if accepts(to_block, name, old)
            && domain
                .iter()
                .all(|choice| accepts(from_block, name, choice) == accepts(to_block, name, choice))
        {
            *value = old;
            applied = true;
        }
    }
    applied.then(|| describe(to_block, &to))
}

pub(super) fn output_state(content: Content, source: u32, result: &str) -> Option<u32> {
    let default = content.state(result)?;
    let Some((from, to)) = content
        .describe_state(source)
        .zip(content.describe_state(default))
    else {
        return Some(default);
    };
    let accepts = |block: &str, prop: &str, value: &str| {
        let selector = format!("{block}[{prop}={value}]");
        content
            .state(&selector)
            .and_then(|id| content.describe_state(id))
            .is_some_and(|actual| {
                split(&actual)
                    .is_some_and(|(id, props)| id == block && props.get(prop) == Some(&value))
            })
    };
    let Some(wanted) = shared(&from, &to, accepts) else {
        return Some(default);
    };
    // Vanilla lookup can ignore inappropriate properties. Never install a
    // projection unless the SDK round-trips each property of the whole state.
    let projected = content.state(&wanted).filter(|state| {
        content
            .describe_state(*state)
            .is_some_and(|actual| split(&actual) == split(&wanted))
    });
    Some(projected.unwrap_or(default))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn domains(block: &str, property: &str, value: &str) -> bool {
        match (block, property) {
            ("minecraft:observer", "facing") => true,
            (_, "facing") => matches!(value, "north" | "east" | "south" | "west"),
            (_, "half") => matches!(value, "top" | "bottom"),
            (_, "waterlogged" | "powered" | "open") => matches!(value, "true" | "false"),
            _ => false,
        }
    }

    #[test]
    fn transfers_matching_domains_and_keeps_result_only_properties() {
        let source = "minecraft:oak_trapdoor[facing=east,open=true,waterlogged=true,half=top]";
        let target =
            "minecraft:spruce_stairs[half=bottom,waterlogged=false,shape=straight,facing=north]";
        assert_eq!(
            shared(source, target, domains).as_deref(),
            Some("minecraft:spruce_stairs[facing=east,half=top,shape=straight,waterlogged=true]")
        );
    }

    #[test]
    fn same_named_property_with_a_different_domain_is_not_shared() {
        let source = "minecraft:observer[facing=west,powered=true]";
        let target =
            "minecraft:spruce_stairs[facing=north,half=bottom,waterlogged=false,shape=straight]";
        assert!(shared(source, target, domains).is_none());
        assert!(
            shared(
                "minecraft:oak_trapdoor[facing=east,facing=north]",
                target,
                domains
            )
            .is_none()
        );
    }

    #[test]
    fn identical_block_retains_even_unclassified_properties() {
        let original = "example:cist[fill=tall]";
        assert_eq!(
            shared(original, "example:cist[fill=short]", |_, _, _| false).as_deref(),
            Some(original)
        );
    }
}
