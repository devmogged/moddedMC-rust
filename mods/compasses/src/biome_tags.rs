//! Nature's Compass 3.3.1 BiomeUtils.getBiomeTags, used by TagsSorting.

/// The dialog API has no client's language table. Use the release's readable
/// fallback until translated biome/category names can be resolved per player.
pub(super) fn label(memberships: &[String]) -> String {
    let mut names = Vec::new();
    for tag in memberships {
        let Some((_, path)) = tag.split_once(':') else {
            continue;
        };
        let Some(category) = path.strip_prefix("is_") else {
            continue;
        };
        if path == "is_overworld" {
            continue;
        }
        let name = category.split('/').next().unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        // Minecraft identifiers are lowercase ASCII. As in WordUtils.capitalize,
        // underscores separate words, but dots and hyphens do not.
        let mut display = String::with_capacity(name.len());
        let mut first = true;
        for ch in name.chars() {
            display.push(match ch {
                '_' => ' ',
                _ if first => ch.to_ascii_uppercase(),
                _ => ch,
            });
            first = ch == '_';
        }
        names.push(display);
    }
    if names.is_empty() {
        return "None".into();
    }
    names.sort_unstable();
    names.dedup();
    names.join(", ")
}

#[cfg(test)]
mod tests {
    use super::label;

    #[test]
    fn collapse_nested_categories_across_namespaces_before_sorting() {
        let tags = [
            "minecraft:is_forest",
            "c:is_amber_grove/high",
            "extra:is_amber_grove/low",
            "extra:is_forest",
            "c:is_temperate/overworld",
            "extra:has_structure/hut",
            "c:is_overworld",
        ];
        assert_eq!(
            label(&tags.map(String::from)),
            "Amber Grove, Forest, Temperate"
        );
    }

    #[test]
    fn non_categories_do_not_become_names() {
        let tags = [
            "c:is_overworld",
            "c:has_structure/hut",
            "c:ocean/is_icy",
            "c:is_",
        ];
        assert_eq!(label(&tags.map(String::from)), "None");
        assert_eq!(label(&[]), "None");
    }
}
