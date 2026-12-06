//! Release stack multipliers and capacity checks, independent of wire stack size.
use super::*;
use std::{collections::HashSet, sync::RwLock};

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    non_stackable_items: Option<HashSet<String>>,
}

static CONFIG: LazyLock<RwLock<Config>> = LazyLock::new(|| RwLock::new(Config::default()));

fn read_config() -> Option<Config> {
    match std::fs::read(moddedmc_api::data_dir().join("stack.json")) {
        Ok(bytes) => {
            let config: Config = serde_json::from_slice(&bytes).ok()?;
            config
                .non_stackable_items
                .as_ref()
                .is_none_or(|items| items.iter().all(|id| storage_config::valid_id(id)))
                .then_some(config)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(Config::default()),
        Err(_) => None,
    }
}

pub(super) fn configure() {
    let Some(next) = read_config() else {
        moddedmc_api::warn("Backpacks: invalid or unreadable stack.json; using release defaults");
        return;
    };
    if let Ok(mut config) = CONFIG.write() {
        *config = next;
    }
}

pub(super) fn reload() -> bool {
    let Some(next) = read_config() else {
        return false;
    };
    let (Ok(_store), Ok(mut views)) = (STORE_LOCK.try_lock(), ACTIVE.try_lock()) else {
        return false;
    };
    let Ok(mut config) = CONFIG.write() else {
        return false;
    };
    if config.non_stackable_items != next.non_stackable_items {
        // Wide projections cache admission limits. Retire them before switching
        // to the new rules so existing stacks stay withdrawable.
        views.clear();
        *config = next;
    }
    true
}

fn multiplier(id: &str) -> f64 {
    match id.strip_prefix(NS).unwrap_or_default() {
        "stack_upgrade_starter_tier" => 1.5,
        "stack_upgrade_tier_1" => 2.0,
        "stack_upgrade_tier_2" => 4.0,
        "stack_upgrade_tier_3" => 8.0,
        "stack_upgrade_tier_4" => 16.0,
        "stack_upgrade_omega_tier" => f64::from(i32::MAX),
        "stack_downgrade_tier_1" => 0.125,
        "stack_downgrade_tier_2" => 0.0625,
        "stack_downgrade_tier_3" => 0.03125,
        _ => 1.0,
    }
}

pub(super) fn base_limit(upgrades: &[Stack]) -> u32 {
    let mut product = 1.0;
    for id in upgrades
        .iter()
        .flatten()
        .filter_map(|raw| single_item_id(raw))
    {
        let factor = multiplier(&id);
        if f64::from(i32::MAX) / factor < product {
            return i32::MAX as u32;
        }
        product *= factor;
    }
    (product * 64.0).clamp(1.0, f64::from(i32::MAX)) as u32
}

fn default_excluded(id: &str) -> bool {
    id == "minecraft:bundle"
        || id
            .strip_prefix("minecraft:")
            .is_some_and(|s| s == "shulker_box" || s.ends_with("_shulker_box"))
}

pub(super) fn limit(id: &str, native: u32, base: u32) -> u32 {
    let config = CONFIG.read().ok();
    limit_with_exclusions(
        id,
        native,
        base,
        config
            .as_ref()
            .and_then(|config| config.non_stackable_items.as_ref()),
    )
}

fn limit_with_exclusions(
    id: &str,
    native: u32,
    base: u32,
    exclusions: Option<&HashSet<String>>,
) -> u32 {
    if tier(id).is_some()
        || exclusions.map_or_else(|| default_excluded(id), |items| items.contains(id))
    {
        return native;
    }
    ((u64::from(native) * u64::from(base)) / 64).clamp(1, i32::MAX as u64) as u32
}

pub(super) fn capacity(context: &[u8], slot: u8, stack: &[u8], native: u32) -> u32 {
    #[derive(Deserialize)]
    struct Cap {
        page: u8,
        slots: usize,
        base_slot_limit: u32,
    }
    let Ok(ctx) = serde_json::from_slice::<Cap>(context) else {
        return 0;
    };
    if usize::from(slot) >= ctx.slots || ctx.page > UPGRADES {
        return 0;
    }
    if ctx.page == UPGRADES {
        return 1;
    }
    item_id(stack).map_or(0, |id| limit(&id, native, ctx.base_slot_limit))
}

fn exact_count_and_template(raw: &[u8]) -> Option<(u32, Vec<u8>)> {
    let mut fields = stack_fields(raw)?;
    let count = match fields.get("count")? {
        Value::Int(n) => u32::try_from(*n).ok()?,
        Value::Long(n) => u32::try_from(*n).ok()?,
        _ => return None,
    };
    if count == 0 {
        return None;
    }
    fields.insert("count".into(), Value::Int(1));
    Some((count, fastnbt::to_bytes(&fields).ok()?))
}

fn number(value: &Value) -> Option<u64> {
    match value {
        Value::Int(n) => u64::try_from(*n).ok(),
        Value::Long(n) => u64::try_from(*n).ok(),
        _ => None,
    }
}

// The released tank and battery report ceil(contents / base capacity).
// Preserve opaque components and fail closed on malformed known fields.
fn contents_fit(raw: &[u8], rows: u64, base: u32) -> bool {
    let Some(id) = single_item_id(raw) else {
        return false;
    };
    let Some(kind) = id.strip_prefix(NS) else {
        return true;
    };
    if !matches!(kind, "tank_upgrade" | "battery_upgrade") {
        return true;
    }
    if kind == "tank_upgrade" {
        match tank::field(raw, "sophisticatedbackpacks:tank") {
            None => return false,
            Some(Some(_)) => {
                return tank::Tank::decode(raw)
                    .is_some_and(|state| tank::fits(rows, base, state.amount));
            }
            Some(None) => {}
        }
    }
    if kind == "battery_upgrade" {
        match tank::field(raw, "sophisticatedbackpacks:battery") {
            None => return false,
            Some(Some(_)) => {
                return battery::Battery::decode(raw)
                    .is_some_and(|state| state.stored <= battery::capacity_for(rows, base));
            }
            Some(None) => {}
        }
    }
    let Some(fields) = stack_fields(raw) else {
        return false;
    };
    let components = match fields.get("components") {
        None => return true,
        Some(Value::Compound(components)) => components,
        _ => return false,
    };
    if kind == "battery_upgrade" {
        return components
            .get("sophisticatedcore:energy_stored")
            .map_or(Some(0), number)
            .is_some_and(|amount| amount <= u64::from(battery::capacity_for(rows, base)));
    }
    let (amount, capacity) = {
        let amount = match components.get("sophisticatedcore:fluid_contents") {
            None => Some(0),
            Some(Value::Compound(fluid)) => fluid.get("amount").and_then(number),
            _ => None,
        };
        (amount, rows * 4_000)
    };
    amount.is_some_and(|amount| {
        amount == 0 || u128::from(amount.div_ceil(capacity.max(1))) * 64 <= u128::from(base)
    })
}

pub(super) fn permits_upgrade_change(
    bag: &Bag,
    proposed: &[Stack],
    native_max: impl Fn(&[u8]) -> Option<u32>,
) -> bool {
    let old = base_limit(&bag.upgrades);
    let new = base_limit(proposed);
    let columns = if bag.items.len() <= 81 { 9 } else { 12 };
    let rows = bag.items.len().div_ceil(columns) as u64;
    // An imported filled tank or battery cannot be installed in a smaller bag, even
    // when the stack multiplier stays unchanged.
    if proposed.iter().zip(&bag.upgrades).any(|(next, previous)| {
        !same_stack(next, previous)
            && next.as_deref().is_some_and(|raw| {
                matches!(single_item_id(raw).as_deref(), Some(tank::ID | battery::ID))
                    && !contents_fit(raw, rows, new)
            })
    }) {
        return false;
    }
    if new >= old {
        return true;
    }
    let fits = bag.items.iter().flatten().all(|raw| {
        let Some((count, template)) = exact_count_and_template(raw) else {
            return false;
        };
        if count <= 1 {
            return true;
        }
        let Some(max) = native_max(&template) else {
            return false;
        };
        let Some(id) = item_id(&template) else {
            return false;
        };
        // Source removal compares count/native to the effective multiplier.
        // Keep the stronger check for excluded container items.
        u64::from(count) * 64 <= u64::from(max) * u64::from(new) && count <= limit(&id, max, new)
    });
    fits && proposed
        .iter()
        .flatten()
        .all(|raw| contents_fit(raw, rows, new))
}

/// Released conversion items replace exactly the specified installed tier.
/// The output is a fresh target upgrade, not the old component patch.
pub(super) fn conversion(old: &[u8], token: &[u8]) -> Stack {
    let old = single_item_id(old)?;
    let token = item_id(token)?;
    let suffix = token.strip_prefix(NS)?;
    if !CONVERSION_ITEMS.contains(&suffix) {
        return None;
    }
    let pair = suffix
        .strip_prefix("stack_upgrade_")?
        .strip_suffix("_conversion")?;
    let (source, target) = pair.split_once("_to_")?;
    if old != format!("{NS}stack_upgrade_{source}") {
        return None;
    }
    marker(&format!("{NS}stack_upgrade_{target}"))
}

pub(super) fn convert_click(context: &[u8], slot: u8, old: &[u8], token: &[u8]) -> Stack {
    let ctx: Context = serde_json::from_slice(context).ok()?;
    if ctx.page != UPGRADES || usize::from(slot) >= ctx.slots {
        return None;
    }
    conversion(old, token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_products_scale_native_max_and_cap() {
        let upgrade = |s: &str| marker(&format!("{NS}stack_upgrade_{s}"));
        assert_eq!(
            base_limit(&[upgrade("starter_tier"), upgrade("tier_4")]),
            1536
        );
        assert_eq!(limit("minecraft:ender_pearl", 16, 1536), 384);
        assert_eq!(limit("minecraft:diamond_sword", 1, 1536), 24);
        assert_eq!(limit("minecraft:bundle", 1, 1536), 1);
        assert_eq!(base_limit(&[upgrade("omega_tier")]), i32::MAX as u32);
        assert_eq!(
            limit("minecraft:diamond", 64, i32::MAX as u32),
            i32::MAX as u32
        );
        assert_eq!(
            base_limit(&[(); 3].map(|()| marker(&format!("{NS}stack_downgrade_tier_3")))),
            1
        );
        assert_eq!(limit("minecraft:ender_pearl", 16, 1), 1);
    }

    #[test]
    fn configured_stack_exclusions_preserve_native_limits() {
        let config: Config =
            serde_json::from_str(r#"{"nonStackableItems":["minecraft:ender_pearl"]}"#).unwrap();
        let exclusions = config.non_stackable_items.as_ref();
        assert_eq!(
            limit_with_exclusions("minecraft:ender_pearl", 16, 128, exclusions),
            16
        );
        assert_eq!(
            limit_with_exclusions("minecraft:ender_pearl", 16, 8, exclusions),
            16
        );
        assert_eq!(
            limit_with_exclusions("minecraft:diamond", 64, 128, exclusions),
            128
        );
        assert_eq!(
            limit_with_exclusions("minecraft:bundle", 1, 128, exclusions),
            2
        );
        assert_eq!(
            limit_with_exclusions("sophisticatedbackpacks:backpack", 1, 128, exclusions),
            1
        );
    }

    #[test]
    fn configured_stack_exclusions_replace_release_defaults() {
        let defaults: Config = serde_json::from_str("{}").unwrap();
        let empty: Config = serde_json::from_str(r#"{"nonStackableItems":[]}"#).unwrap();
        for id in ["minecraft:bundle", "minecraft:red_shulker_box"] {
            assert_eq!(
                limit_with_exclusions(id, 1, 128, defaults.non_stackable_items.as_ref()),
                1
            );
            assert_eq!(
                limit_with_exclusions(id, 1, 128, empty.non_stackable_items.as_ref()),
                2
            );
        }
        assert_eq!(
            limit_with_exclusions(
                "sophisticatedbackpacks:backpack",
                1,
                128,
                empty.non_stackable_items.as_ref()
            ),
            1
        );
    }

    #[test]
    fn downgrade_checks_all_pages_and_native_components() {
        let mut bag = Bag::new(5);
        bag.upgrades[0] = marker(&format!("{NS}stack_upgrade_tier_4"));
        bag.items[119] = Some(
            fastnbt::to_bytes(&HashMap::from([
                ("id", Value::String("minecraft:ender_pearl".into())),
                ("count", Value::Int(17)),
            ]))
            .unwrap(),
        );
        assert!(!permits_upgrade_change(&bag, &[const { None }; 7], |_| {
            Some(16)
        }));
        assert!(permits_upgrade_change(
            &bag,
            &[marker(&format!("{NS}stack_upgrade_tier_1"))],
            |_| Some(16)
        ));
    }

    #[test]
    fn all_ten_conversion_pairs_match_only_their_source() {
        for name in CONVERSION_ITEMS {
            let pair = name
                .strip_prefix("stack_upgrade_")
                .unwrap()
                .strip_suffix("_conversion")
                .unwrap();
            let (source, target) = pair.split_once("_to_").unwrap();
            let old = marker(&format!("{NS}stack_upgrade_{source}")).unwrap();
            let token = marker(&format!("{NS}{name}")).unwrap();
            assert!(same_stack(
                &conversion(&old, &token),
                &marker(&format!("{NS}stack_upgrade_{target}"))
            ));
            assert!(
                conversion(
                    &marker(&format!("{NS}stack_upgrade_omega_tier")).unwrap(),
                    &token
                )
                .is_none()
            );
        }
    }

    #[test]
    fn stored_upgrade_contents_prevent_downgrade() {
        let mut bag = Bag::new(5);
        bag.upgrades[0] = marker(&format!("{NS}stack_upgrade_tier_4"));
        let mut battery = stack_fields(&marker(&format!("{NS}battery_upgrade")).unwrap()).unwrap();
        battery.insert(
            "components".into(),
            Value::Compound(HashMap::from([(
                "sophisticatedcore:energy_stored".into(),
                Value::Int(150_001),
            )])),
        );
        let battery = Some(fastnbt::to_bytes(&battery).unwrap());
        bag.upgrades[1] = battery.clone();
        assert!(!permits_upgrade_change(
            &bag,
            &[None, battery.clone()],
            |_| Some(64)
        ));
        assert!(!permits_upgrade_change(
            &bag,
            &[
                marker(&format!("{NS}stack_upgrade_starter_tier")),
                battery.clone()
            ],
            |_| Some(64)
        ));
        assert!(permits_upgrade_change(
            &bag,
            &[marker(&format!("{NS}stack_upgrade_tier_1")), battery],
            |_| Some(64)
        ));
    }
}
