pub(super) const TRACKS: &[(&str, &str)] = &[
    ("acacia", "Acacia"),
    ("bamboo", "Bamboo"),
    ("birch", "Birch"),
    ("blackstone", "Blackstone"),
    ("cherry", "Cherry"),
    ("crimson", "Crimson"),
    ("dark_oak", "Dark Oak"),
    ("ender", "Ender"),
    ("jungle", "Jungle"),
    ("mangrove", "Mangrove"),
    ("oak", "Oak"),
    ("spruce", "Spruce"),
    ("stripped_bamboo", "Stripped Bamboo"),
    ("tieless", "Tieless"),
    ("warped", "Warped"),
    ("create_andesite", "Andesite"),
];

pub(super) fn is_track(key: &str) -> bool {
    if matches!(key, "monorail" | "phantom") {
        return true;
    }
    let gauged = key
        .strip_suffix("_narrow")
        .or_else(|| key.strip_suffix("_wide"));
    let base = gauged.unwrap_or(key);
    ((base != "create_andesite" || gauged.is_some())
        && TRACKS.iter().any(|&(material, _)| material == base))
        || super::compat_tracks::has_material(key)
}
