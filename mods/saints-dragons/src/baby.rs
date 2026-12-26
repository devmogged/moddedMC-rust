//! `DragonBabyComponent` from 0.9.88: food taming for a wild juvenile, growth from feeding a
//! tamed one, and stunting a tamed juvenile's growth with raw moop.

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use moddedmc_api::{
    interaction::{UseMob, UseResult},
    tick_count,
};

use crate::{MOBS, TAGS, ai::random, eggs, taming};

const STUNTING_FOOD: &str = "saintsdragons:raw_moop";
/// `applyBabyGrowth(…, 2400, 4800)`, the same for every species.
const GROWTH: (i32, i32) = (2400, 4800);
const TAMED_COOLDOWN: u64 = 22;
const NULLJAW: &str = "saintsdragons:nulljaw";
const NULLJAW_COOLDOWN: u64 = 24;
const NULLJAW_TAME_DENOMINATOR: u64 = 5;

// Transient eating animation and feeding cooldowns for species without saved counters.
static FED: Mutex<Option<HashMap<i32, (u64, u64)>>> = Mutex::new(None);

const RAEVYX_FEEDING: &str = "saintsdragons:raevyx_feeding";
const CINDERVANE_FEEDING: &str = "saintsdragons:cindervane_feeding";

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct SavedFeeding {
    remaining: i32,
}

impl SavedFeeding {
    fn load(mob: moddedmc_api::entities::Entity<'_>, key: &str) -> Self {
        mob.data(key)
            .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
            .unwrap_or_default()
    }

    fn save(&self, mob: moddedmc_api::entities::Entity<'_>, key: &str) {
        if let Ok(bytes) = fastnbt::to_bytes(self) {
            mob.set_data(key, &bytes);
        }
    }

    fn start(&mut self, ticks: u64) -> bool {
        if self.remaining > 0 {
            return false;
        }
        self.remaining = ticks.min(i32::MAX as u64) as i32;
        true
    }

    fn tick(&mut self) -> bool {
        if self.remaining <= 0 {
            return false;
        }
        self.remaining -= 1;
        true
    }
}

// 0.9.88 saves FeedingCooldownTicks independently of taming and stun
// state. Use the existing per-entity counter; runtime IDs and wall-clock
// deadlines cannot represent the remaining loaded ticks across a restart.
// Volitans and Varasuchus keep this field in their own saved combat data.
// Nulljaw has no corresponding save field in this release.
fn saved_feeding_key(kind: &str) -> Option<&'static str> {
    Some(match kind {
        crate::CINDERVANE => CINDERVANE_FEEDING,
        "saintsdragons:raevyx" => RAEVYX_FEEDING,
        "saintsdragons:ignivorus" => "saintsdragons:ignivorus_feeding",
        "saintsdragons:atroxiia" => "saintsdragons:atroxiia_feeding",
        "saintsdragons:stegonaut" => "saintsdragons:stegonaut_feeding",
        _ => return None,
    })
}

pub(crate) fn tick_roster_feeding(mob: moddedmc_api::entities::Entity<'_>, kind: &str) {
    if let Some(key) = saved_feeding_key(kind) {
        tick_saved_feeding(mob, key);
    }
}

pub(crate) fn tick_cindervane_feeding(mob: moddedmc_api::entities::Entity<'_>) {
    tick_saved_feeding(mob, CINDERVANE_FEEDING);
}

fn tick_saved_feeding(mob: moddedmc_api::entities::Entity<'_>, key: &str) {
    let mut feeding = SavedFeeding::load(mob, key);
    if feeding.tick() {
        feeding.save(mob, key);
    }
}

fn display(species: &str) -> String {
    let mut name = species.to_owned();
    if let Some(first) = name.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    name
}

/// The wild juvenile's taming chance in percent and the cooldown its handler sets.
fn wild_chance(kind: &str, item: &str) -> Option<(f64, u64)> {
    let hearty = item == taming::HEARTY_MEAL;
    match kind {
        crate::CINDERVANE => Some((
            crate::dragon_config::cindervane_food_chance(item),
            taming::CINDERVANE_FEED_COOLDOWN,
        )),
        "saintsdragons:stegonaut" => Some((
            crate::dragon_config::food_chance(kind, if hearty { "hearty" } else { "base" }, 100.0),
            0,
        )),
        "saintsdragons:varasuchus" => Some((
            match item {
                _ if hearty => (crate::dragon_config::extra(kind, "taming_chance", 16.6667) * 2.0)
                    .clamp(0.0, 100.0),
                "minecraft:tropical_fish" => {
                    crate::dragon_config::food_chance(kind, "tropical", 25.0)
                }
                "minecraft:beef" => crate::dragon_config::food_chance(kind, "beef", 16.6667),
                _ => crate::dragon_config::extra(kind, "taming_chance", 16.6667).clamp(0.0, 100.0),
            },
            50,
        )),
        "saintsdragons:ignivorus" => {
            crate::stun::taming_chance(kind, item).map(|(chance, _)| (chance, 61))
        }
        _ => crate::stun::taming_chance(kind, item),
    }
}

/// Starts the feeding cooldown, or returns false while the dragon is still eating.
/// A zero duration only checks whether the dragon can feed.
pub(crate) fn start_eating(mob: moddedmc_api::entities::Entity<'_>, cooldown: u64) -> bool {
    let mut fed = FED.lock().unwrap_or_else(PoisonError::into_inner);
    let kind = MOBS.get().and_then(|mobs| mobs.kind(mob));
    if let Some(key) = kind.and_then(saved_feeding_key) {
        let mut feeding = SavedFeeding::load(mob, key);
        if !feeding.start(cooldown) {
            return false;
        }
        if cooldown > 0 {
            feeding.save(mob, key);
            let now = tick_count();
            let all = fed.get_or_insert_default();
            all.retain(|_, (_, until)| *until > now);
            all.insert(mob.id(), (now, now + cooldown));
        }
        return true;
    }
    if kind == Some("saintsdragons:volitans") {
        return crate::combat_volitans::start_eating(mob, cooldown);
    }
    if kind == Some(crate::wild::VARASUCHUS) {
        if !crate::combat_varasuchus::start_eating(mob, cooldown) {
            return false;
        }
        if cooldown > 0 {
            let now = tick_count();
            let all = fed.get_or_insert_default();
            all.retain(|_, (_, until)| *until > now);
            all.insert(mob.id(), (now, now + 40));
        }
        return true;
    }
    start_eating_at(
        fed.get_or_insert_default(),
        mob.id(),
        tick_count(),
        cooldown,
    )
}

fn start_eating_at(fed: &mut HashMap<i32, (u64, u64)>, id: i32, now: u64, cooldown: u64) -> bool {
    fed.retain(|_, (_, until)| *until > now);
    if fed.contains_key(&id) {
        return false;
    }
    if cooldown > 0 {
        fed.insert(id, (now, now + cooldown));
    }
    true
}

/// The Varasuchus eating clip lasts two seconds, independently of the feeding cooldown.
pub fn eating_clip(id: i32) -> Option<&'static str> {
    let fed = FED.lock().unwrap_or_else(PoisonError::into_inner);
    let (started, _) = fed.as_ref()?.get(&id)?;
    (tick_count().saturating_sub(*started) < 40).then_some("eat")
}

/// Both adult and baby Cindervane eat clips last 1.6667 seconds.
pub(crate) fn cindervane_eating_clip(id: i32) -> Option<&'static str> {
    let fed = FED.lock().unwrap_or_else(PoisonError::into_inner);
    let (started, _) = fed.as_ref()?.get(&id)?;
    cindervane_eat_at(*started, tick_count())
}

fn cindervane_eat_at(started: u64, now: u64) -> Option<&'static str> {
    (now.saturating_sub(started) < 34).then_some("eat")
}

/// Nulljaw.mobInteract: chorus fruit is ordinary food, and wild feeding rolls
/// one in five without starting a cooldown or applying feeding hunger.
fn nulljaw_wild_tame(roll: u64) -> bool {
    roll == 0
}

pub fn interact(click: &mut UseMob<'_>, item: &str) -> Option<UseResult> {
    let (player, mob, mobs) = (click.player?, click.mob?, MOBS.get()?);
    if !eggs::is_juvenile(mob) {
        return None;
    }
    let kind = mobs.kind(mob)?;
    let species = kind.strip_prefix("saintsdragons:")?;
    let nulljaw = kind == NULLJAW;
    let name = if nulljaw {
        crate::binders::saved_name(mob).unwrap_or_else(|| display(species))
    } else {
        display(species)
    };
    let tamed = taming::is_tamed(mob);
    let uuid = mobs.uuid(player)?;
    let tamed_cooldown = if nulljaw {
        NULLJAW_COOLDOWN
    } else if kind == crate::wild::VARASUCHUS {
        crate::wild::VARASUCHUS_FEED_COOLDOWN
    } else if species == "cindervane" {
        taming::CINDERVANE_FEED_COOLDOWN
    } else if species == "stegonaut" {
        44
    } else if species == "volitans" {
        24
    } else if species == "ignivorus" {
        23
    } else if species == "atroxiia" {
        40
    } else {
        TAMED_COOLDOWN
    };
    if nulljaw && player.vehicle() == Some(mob.id()) {
        return Some(UseResult::Pass);
    }
    if item == STUNTING_FOOD {
        // `tryStuntGrowth`: only the owner of a tamed juvenile.
        if !tamed || taming::owner(mob) != Some(uuid) {
            return None;
        }
        if eggs::is_stunted(mob) {
            mobs.message(player, &format!("{name} is not growing anymore"), true);
            return Some(UseResult::Success);
        }
        if !start_eating(mob, tamed_cooldown) {
            mobs.message(player, &format!("{name} is still eating..."), true);
            return Some(UseResult::Consume);
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        crate::audio::eat(click.world, mob, item);
        eggs::stunt(mob);
        crate::hunger::feed(mob, false);
        taming::feed_particles(click.world, mob, true);
        mobs.message(player, &format!("{name} will stay small forever"), true);
        return Some(UseResult::Success);
    }
    // 0.9.88 isFood uses each dragon's effective item tag. The shipped
    // hearty membership is data, so a higher-priority pack may remove it.
    let food = TAGS
        .get()?
        .contains("item", &format!("saintsdragons:foods/{species}"), item);
    if !food
        || (tamed
            && matches!(
                species,
                "nulljaw"
                    | "stegonaut"
                    | "volitans"
                    | "ignivorus"
                    | "atroxiia"
                    | "raevyx"
                    | "cindervane"
            )
            && mobs.game_mode(player) == Some(3))
        || (tamed && species == "stegonaut" && click.sneaking)
        || (kind == crate::wild::VARASUCHUS
            && tamed
            && (click.sneaking || mobs.game_mode(player) == Some(3)))
    {
        return None;
    }
    if nulljaw {
        if !tamed {
            if !click.creative {
                click.stack.shrink(1);
            }
            crate::audio::eat(click.world, mob, item);
            let success = nulljaw_wild_tame(random(NULLJAW_TAME_DENOMINATOR))
                && taming::tame(click.world, mob, uuid);
            taming::feed_particles(click.world, mob, success);
            return Some(UseResult::Success);
        }
        if mobs.game_mode(player) == Some(3) {
            return Some(UseResult::Pass);
        }
        if click.sneaking {
            if !start_eating(mob, 0) {
                mobs.message(player, &format!("{name} is still eating..."), true);
                return Some(UseResult::Consume);
            }
            mobs.message(player, &format!("{name} is too young to breed"), true);
            return Some(UseResult::Success);
        }
    }
    let hearty = !nulljaw && item == taming::HEARTY_MEAL;
    let wild = if tamed {
        None
    } else {
        Some(wild_chance(kind, item)?)
    };
    let cooldown = wild.map_or(tamed_cooldown, |(_, cooldown)| cooldown);
    // Stegonaut's normal feeding never calls canFeed or setFeedingCooldown.
    if species != "stegonaut" && !start_eating(mob, cooldown) {
        mobs.message(player, &format!("{name} is still eating..."), true);
        return Some(UseResult::Consume);
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    let hearty = hearty_after_payment(species, tamed, hearty, click.stack.count());
    crate::audio::eat(click.world, mob, item);
    if feeding_regeneration(species, tamed, hearty) {
        mob.add_effect("minecraft:regeneration", 200, 1, false, true);
    }
    crate::hunger::feed(mob, hearty);
    if let Some((chance, _)) = wild {
        // `handleBabyFoodTaming`.
        let roll = random(1_000_000) as f64 / 10_000.0;
        let tamed = roll < chance && taming::tame(click.world, mob, uuid);
        taming::feed_particles(click.world, mob, tamed);
        if tamed && species == "stegonaut" {
            mobs.message(player, "Stegonaut has been tamed!", true);
        }
        return Some(UseResult::Success);
    }
    // `applyBabyGrowth`.
    let growth = eggs::feed_growth(
        click.world,
        mob,
        species,
        if hearty { GROWTH.1 } else { GROWTH.0 },
    );
    let message = match growth {
        None => format!("{name} is not growing anymore"),
        Some(true) if species == "nulljaw" => format!("{name} has grown into an adult!"),
        Some(true) => format!("{name} has fully grown!"),
        Some(false) if matches!(species, "raevyx" | "ignivorus" | "nulljaw") => {
            format!("{name} is growing stronger!")
        }
        Some(false) => format!("{name} grows a bit stronger!"),
    };
    let (smoke, hearts) = growth_particles(species, growth);
    if smoke {
        taming::feed_particles(click.world, mob, false);
    }
    if hearts {
        taming::feed_particles(click.world, mob, true);
    }
    mobs.message(player, &message, true);
    Some(UseResult::Success)
}

/// In 0.9.88, these tamed-feeding handlers inspect the item after shrinking
/// it. A last Survival meal is an empty Java ItemStack at that point.
/// Atroxiia and the wild-juvenile taming helper capture the meal before
/// consuming it instead. Creative feeding leaves the count unchanged.
fn hearty_after_payment(species: &str, tamed: bool, hearty: bool, remaining: u32) -> bool {
    hearty
        && (!tamed
            || remaining != 0
            || !matches!(
                species,
                "cindervane" | "ignivorus" | "raevyx" | "stegonaut" | "varasuchus" | "volitans"
            ))
}

fn feeding_regeneration(species: &str, tamed: bool, hearty: bool) -> bool {
    hearty
        && !(tamed
            && matches!(
                species,
                "stegonaut" | "volitans" | "ignivorus" | "atroxiia" | "cindervane" | "varasuchus"
            ))
}

fn growth_particles(species: &str, growth: Option<bool>) -> (bool, bool) {
    (species == "raevyx", growth.is_some())
}

pub fn forget(id: i32) {
    if let Some(fed) = FED.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
        fed.remove(&id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn juvenile_food_tag_fixture_excludes_only_the_selected_hearty_members()
    -> Result<(), Box<dyn std::error::Error>> {
        macro_rules! stock {
            ($species:literal) => {
                include_str!(concat!(
                    "../resources/data/saintsdragons/tags/item/foods/",
                    $species,
                    ".json"
                ))
            };
        }
        macro_rules! replaced {
            ($species:literal) => {
                include_str!(concat!(
                    "../../../tests/fixtures/saints-dragons-juvenile-food-pack/data/saintsdragons/tags/item/foods/",
                    $species,
                    ".json"
                ))
            };
        }
        for (source, fixture) in [
            (stock!("atroxiia"), replaced!("atroxiia")),
            (stock!("cindervane"), replaced!("cindervane")),
            (stock!("ignivorus"), replaced!("ignivorus")),
            (stock!("raevyx"), replaced!("raevyx")),
            (stock!("varasuchus"), replaced!("varasuchus")),
            (stock!("volitans"), replaced!("volitans")),
        ] {
            let original: serde_json::Value = serde_json::from_str(source)?;
            let replacement: serde_json::Value = serde_json::from_str(fixture)?;
            let values = original["values"]
                .as_array()
                .ok_or("missing stock food values")?;
            assert_eq!(
                values
                    .iter()
                    .filter(|v| v.as_str() == Some(taming::HEARTY_MEAL))
                    .count(),
                1
            );
            assert_eq!(replacement["replace"], true);
            let ordinary: Vec<_> = values
                .iter()
                .filter(|value| value.as_str() != Some(taming::HEARTY_MEAL))
                .cloned()
                .collect();
            assert_eq!(replacement["values"], serde_json::Value::Array(ordinary));
            assert!(
                values
                    .iter()
                    .any(|value| value.as_str() == Some("minecraft:cod"))
            );
        }
        let stegonaut: serde_json::Value = serde_json::from_str(stock!("stegonaut"))?;
        assert!(
            stegonaut["values"]
                .as_array()
                .ok_or("missing Stegonaut foods")?
                .iter()
                .any(|value| value.as_str() == Some(taming::HEARTY_MEAL))
        );
        let nulljaw: serde_json::Value = serde_json::from_str(stock!("nulljaw"))?;
        assert!(
            !nulljaw["values"]
                .as_array()
                .ok_or("missing Nulljaw foods")?
                .iter()
                .any(|value| value.as_str() == Some(taming::HEARTY_MEAL))
        );
        Ok(())
    }

    #[test]
    fn juvenile_hearty_meal_uses_each_handler_payment_order() {
        for species in [
            "cindervane",
            "ignivorus",
            "raevyx",
            "stegonaut",
            "varasuchus",
            "volitans",
        ] {
            // One Survival item was consumed into an empty stack.
            assert!(!hearty_after_payment(species, true, true, 0));
            // Two Survival items or one Creative item leave a hearty meal.
            assert!(hearty_after_payment(species, true, true, 1));
            assert!(hearty_after_payment(species, true, true, 2));
            // The wild taming helper captured the meal before consumption.
            assert!(hearty_after_payment(species, false, true, 0));
            assert!(!hearty_after_payment(species, true, false, 1));
        }
        // Atroxiia's tamed handler captures the item before payment too.
        assert!(hearty_after_payment("atroxiia", true, true, 0));
        assert!(!hearty_after_payment("atroxiia", true, false, 0));
        // Nulljaw's caller never classifies a food as hearty.
        assert!(!hearty_after_payment("nulljaw", true, false, 0));
        // Raevyx's regeneration checks the same post-payment classification.
        assert!(!feeding_regeneration(
            "raevyx",
            true,
            hearty_after_payment("raevyx", true, true, 0)
        ));
        assert!(feeding_regeneration(
            "raevyx",
            true,
            hearty_after_payment("raevyx", true, true, 1)
        ));
    }

    #[test]
    fn saved_meal_remains_busy_until_the_last_loaded_tick() {
        for (species, duration) in [("ignivorus", 23), ("atroxiia", 40), ("stegonaut", 44)] {
            let kind = format!("saintsdragons:{species}");
            assert_eq!(
                saved_feeding_key(&kind),
                Some(format!("{kind}_feeding").as_str())
            );
            let mut meal = SavedFeeding::default();
            assert!(meal.start(duration));
            for _ in 0..10 {
                assert!(meal.tick());
            }
            let nbt = fastnbt::to_bytes(&meal).unwrap();
            let mut restored: SavedFeeding = fastnbt::from_bytes(&nbt).unwrap();
            for expected in (1..=duration - 10).rev() {
                assert!(!restored.start(0));
                assert!(!restored.start(duration));
                assert_eq!(restored.remaining, expected as i32);
                assert!(restored.tick());
            }
            assert!(!restored.tick());
            assert!(restored.start(0));
            assert!(restored.start(duration));
        }
        for separate in ["nulljaw", "volitans", "varasuchus"] {
            assert!(saved_feeding_key(&format!("saintsdragons:{separate}")).is_none());
        }
    }
}
