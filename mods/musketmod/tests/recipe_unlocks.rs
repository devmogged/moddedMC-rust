use serde_json::{Value, json};

#[test]
#[expect(clippy::unwrap_used, reason = "bundled advancement fixture")]
fn source_recipe_unlocks_use_inventory_or_existing_recipe() {
    for (name, criterion, ingredient, definition) in [
        (
            "blunderbuss",
            "has_flint_and_steel",
            "minecraft:flint_and_steel",
            include_str!("../resources/data/musketmod/advancement/recipes/blunderbuss.json"),
        ),
        (
            "musket",
            "has_flint_and_steel",
            "minecraft:flint_and_steel",
            include_str!("../resources/data/musketmod/advancement/recipes/musket.json"),
        ),
        (
            "pistol",
            "has_flint_and_steel",
            "minecraft:flint_and_steel",
            include_str!("../resources/data/musketmod/advancement/recipes/pistol.json"),
        ),
        (
            "cartridge",
            "has_gunpowder",
            "minecraft:gunpowder",
            include_str!("../resources/data/musketmod/advancement/recipes/cartridge.json"),
        ),
        (
            "musket_upgrade_smithing_template",
            "has_smithing_template",
            "musketmod:musket_upgrade_smithing_template",
            include_str!(
                "../resources/data/musketmod/advancement/recipes/musket_upgrade_smithing_template.json"
            ),
        ),
    ] {
        let recipe = format!("musketmod:{name}");
        let advancement: Value = serde_json::from_str(definition).unwrap();
        assert_eq!(advancement["parent"], "minecraft:recipes/root");
        assert_eq!(
            advancement["criteria"][criterion],
            json!({
                "trigger": "minecraft:inventory_changed",
                "conditions": {"items": [{"items": ingredient}]},
            }),
        );
        assert_eq!(
            advancement["criteria"]["has_the_recipe"],
            json!({
                "trigger": "minecraft:recipe_unlocked",
                "conditions": {"recipe": recipe},
            }),
        );
        assert_eq!(
            advancement["requirements"],
            json!([[criterion, "has_the_recipe"]])
        );
        assert_eq!(advancement["rewards"]["recipes"], json!([recipe]));
    }
}
