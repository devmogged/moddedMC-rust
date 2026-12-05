use serde_json::{Value, json};

const TAG_ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/resources/data");

fn tag(namespace: &str, path: &str) -> Value {
    let file = format!("{TAG_ROOT}/{namespace}/tags/item/{path}.json");
    serde_json::from_str(&std::fs::read_to_string(&file).expect(&file)).expect(&file)
}

#[test]
fn durability_extends_vanilla_for_all_five_guns_only() {
    assert_eq!(
        tag("minecraft", "enchantable/durability"),
        json!({"replace": false, "values": ["#musketmod:guns"]})
    );
    assert_eq!(
        tag("musketmod", "guns")["values"],
        json!(["#musketmod:two_handed", "musketmod:pistol"])
    );
    assert_eq!(
        tag("musketmod", "two_handed")["values"],
        json!([
            "musketmod:musket",
            "musketmod:musket_with_bayonet",
            "musketmod:musket_with_scope",
            "musketmod:blunderbuss"
        ])
    );
}

#[test]
fn source_per_enchantment_tags_preserve_admission_and_exclusions() {
    // VanillaHelper.canEnchant and the NeoForge GunItemMixin use these
    // exact per-enchantment tags for both supported and primary items.
    // Empty source tags are intentional, not missing data.
    let bayonet = &["musketmod:musket_with_bayonet"][..];
    for (name, expected) in [
        ("bane_of_arthropods", bayonet),
        ("sharpness", bayonet),
        ("smite", bayonet),
        ("flame", &["musketmod:blunderbuss"]),
        (
            "knockback",
            &["musketmod:musket", "musketmod:musket_with_scope"],
        ),
        ("quick_charge", &["musketmod:pistol"]),
        ("fire_aspect", &[]),
        ("infinity", &[]),
        ("looting", &[]),
        ("power", &[]),
    ] {
        assert_eq!(
            tag("musketmod", &format!("enchantable/{name}"))["values"],
            json!(expected),
            "{name}"
        );
    }
}
