use serde_json::{Value, json};

#[test]
fn bullet_extends_source_vanilla_damage_tags() {
    let tags = [
        include_str!("../resources/data/minecraft/tags/damage_type/always_kills_armor_stands.json"),
        include_str!("../resources/data/minecraft/tags/damage_type/is_projectile.json"),
        include_str!(
            "../resources/data/minecraft/tags/damage_type/panic_environmental_causes.json"
        ),
    ];
    for tag in tags {
        let actual: Value = serde_json::from_str(tag).expect("valid source damage tag");
        assert_eq!(
            actual,
            json!({"replace": false, "values": ["musketmod:bullet"]})
        );
    }
}
