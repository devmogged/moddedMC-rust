//! Release 2.0.2 Gummy Bear color and Candicorn variant, ordinary births only.
//! The biological variant is distinct from the native carrier's appearance.
use moddedmc_api::{
    abi::vanilla_spawn_reason as reason,
    content::World,
    entities::Entity,
    equipment::SpawnRandom,
    mobs,
};

const BEAR_KEY: &str = "alexscaves:gummy_bear_color";
const CANDICORN_KEY: &str = "alexscaves:candicorn_variant";
const FISH: [&str; 5] = [
    "alexscaves:sweetish_fish_red",
    "alexscaves:sweetish_fish_green",
    "alexscaves:sweetish_fish_yellow",
    "alexscaves:sweetish_fish_blue",
    "alexscaves:sweetish_fish_pink",
];

#[derive(serde::Deserialize, serde::Serialize)]
struct BearColor {
    #[serde(rename = "GummyColor")]
    color: i32,
}
#[derive(serde::Deserialize, serde::Serialize)]
struct CandicornVariant {
    #[serde(rename = "Variant")]
    variant: i32,
}

fn key(kind: &str) -> Option<&'static str> {
    match kind {
        super::GUMMY_BEAR => Some(BEAR_KEY),
        super::CANDICORN => Some(CANDICORN_KEY),
        _ => None,
    }
}

fn decode(kind: &str, raw: &[u8]) -> Option<i32> {
    match kind {
        super::GUMMY_BEAR => {
            // GummyColors.fromOrdinal clamps the saved integer.
            Some(fastnbt::from_bytes::<BearColor>(raw).ok()?.color.clamp(0, 4))
        }
        super::CANDICORN => {
            let value = fastnbt::from_bytes::<CandicornVariant>(raw).ok()?.variant;
            (0..5).contains(&value).then_some(value)
        }
        _ => None,
    }
}

fn read(mob: Entity<'_>, kind: &str) -> Option<i32> {
    // Both release constructors default to zero. An absent native key is
    // that default; a malformed existing compound is not a new random roll.
    match mob.data(key(kind)?) {
        Some(raw) => decode(kind, &raw),
        None => Some(0),
    }
}

fn write(mob: Entity<'_>, kind: &str, variant: i32) -> Option<bool> {
    let raw = match kind {
        super::GUMMY_BEAR => fastnbt::to_bytes(&BearColor { color: variant }).ok()?,
        super::CANDICORN => fastnbt::to_bytes(&CandicornVariant { variant }).ok()?,
        _ => return None,
    };
    Some(mob.set_data(key(kind)?, &raw))
}

fn fish_for(color: i32, item: &str) -> bool {
    usize::try_from(color)
        .ok()
        .and_then(|index| FISH.get(index))
        .is_some_and(|expected| *expected == item)
}

pub(crate) fn matching_fish(bear: Entity<'_>, item: &str) -> bool {
    read(bear, super::GUMMY_BEAR).is_some_and(|color| fish_for(color, item))
}

pub(super) fn spawned(_: World<'_>, mob: Entity<'_>, why: u32, mut random: SpawnRandom<'_>) {
    if !matches!(
        why,
        reason::NATURAL | reason::CHUNK_GENERATION | reason::SPAWN_ITEM_USE | reason::DISPENSER
    ) {
        // A command-loaded, bred, transferred or cold actor is not a new roll.
        return;
    }
    let Some(kind) = mobs::require().ok().and_then(|native| native.kind(mob)) else {
        return;
    };
    let Some(data_key) = key(kind) else {
        return;
    };
    if mob.data(data_key).is_some() {
        return;
    }
    // Both released finalizeSpawn methods draw from all five values.
    if let Some(value) = random.below(5).and_then(|v| i32::try_from(v).ok()) {
        let _ = write(mob, kind, value);
    }
}

pub(super) fn bred(_: World<'_>, parent: Entity<'_>, mate: Entity<'_>, baby: Entity<'_>) {
    let Ok(native) = mobs::require() else {
        return;
    };
    let Some(kind) = native.kind(baby) else {
        return;
    };
    if key(kind).is_none() || native.kind(parent) != Some(kind) || native.kind(mate) != Some(kind) {
        return;
    }
    // getBreedOffspring copies the initiating parent, not the carrier variant
    // or an independent random draw. The existing native birth owns payment,
    // age, cooldown and the actual insertion.
    if let Some(variant) = read(parent, kind) {
        let _ = write(baby, kind, variant);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bear_ordinal_and_exact_fish_are_release_bound() {
        for (index, fish) in FISH.iter().enumerate() {
            let index = i32::try_from(index).unwrap();
            let raw = fastnbt::to_bytes(&BearColor { color: index }).unwrap();
            assert_eq!(decode(super::super::GUMMY_BEAR, &raw), Some(index));
            for other in FISH {
                assert_eq!(fish_for(index, other), other == *fish);
            }
        }
        for (raw, clamped) in [(-5, 0), (9, 4)] {
            let nbt = fastnbt::to_bytes(&BearColor { color: raw }).unwrap();
            assert_eq!(decode(super::super::GUMMY_BEAR, &nbt), Some(clamped));
        }
        assert!(!fish_for(2, "minecraft:cod"));
        assert!(!fish_for(2, "alexscaves:sweetish_fish_yellow_bucket"));
    }

    #[test]
    fn ordinary_candicorn_variant_has_its_own_saved_field() {
        for variant in 0..5 {
            let raw = fastnbt::to_bytes(&CandicornVariant { variant }).unwrap();
            assert_eq!(decode(super::super::CANDICORN, &raw), Some(variant));
            assert_eq!(decode(super::super::GUMMY_BEAR, &raw), None);
        }
        let raw = fastnbt::to_bytes(&CandicornVariant { variant: 5 }).unwrap();
        assert_eq!(decode(super::super::CANDICORN, &raw), None);
    }
}
