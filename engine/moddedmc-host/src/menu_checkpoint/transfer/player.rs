//! Authoritative inventory-file adapter. Startup may use it before players
//! join; live callers must hold the player's mutation and save fences.

use pumpkin_core::data::player_server::{PENDING_FOOD_EFFECTS, ServerPlayerData};
use pumpkin_data::item_stack::ItemStack;
use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
use pumpkin_util::math::experience;

use super::{Edit, ReplayError, Storage, Target};
use crate::menu_checkpoint::{Image, bytes, put_bytes};

/// Validate that the saved spendable balance survives vanilla player loading.
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
pub fn experience_image(nbt: &NbtCompound) -> Option<Vec<u8>> {
    let total = nbt.get_int("XpTotal")?;
    let level = nbt.get_int("XpLevel")?;
    let progress = nbt.get_float("XpP")?;
    if !(0.0..=1.0).contains(&progress)
        || !(0..=experience::total_to_level_and_points(i32::MAX).0).contains(&level)
    {
        return None;
    }
    let points = (progress * experience::points_in_level(level) as f32).round() as i32;
    (experience::checked_balance(level, points) == Some(total))
        .then(|| total.to_le_bytes().to_vec())
}

pub fn write_experience(nbt: &mut NbtCompound, total: i32) -> Option<()> {
    if total < 0 {
        return None;
    }
    let (level, points) = experience::total_to_level_and_points(total);
    nbt.put_int("XpTotal", total);
    nbt.put_int("XpLevel", level);
    nbt.put_float("XpP", experience::progress_in_level(points, level));
    (experience_image(nbt)?.as_slice() == total.to_le_bytes()).then_some(())
}

const LOCATION_KEYS: [&str; 3] = ["Dimension", "Pos", "Rotation"];

#[derive(Clone, Copy)]
pub struct Vitals {
    pub health: f32,
    pub food: u8,
}

impl Vitals {
    pub fn read(nbt: &NbtCompound) -> Option<Self> {
        let health = nbt.get_float("Health")?;
        let food = u8::try_from(nbt.get_int("foodLevel")?).ok()?;
        (health.is_finite() && health > 0.0 && food <= 20).then_some(Self { health, food })
    }

    pub fn write(self, nbt: &mut NbtCompound) {
        nbt.put_float("Health", self.health);
        nbt.put_int("foodLevel", i32::from(self.food));
    }
}

/// Canonical player-side transfer image. The pose, inventory and XP all live
/// in one player file and reach storage together.
pub fn arrival_image(id: uuid::Uuid, nbt: &NbtCompound, vitals: bool) -> Option<Vec<u8>> {
    let mut image = NbtCompound::new();
    for key in LOCATION_KEYS {
        image.put(key, nbt.get(key)?.clone());
    }
    let balance = i32::from_le_bytes(experience_image(nbt)?.try_into().ok()?);
    image.put_int("xp", balance);
    if vitals {
        Vitals::read(nbt)?.write(&mut image);
    }
    put_bytes(
        &mut image,
        "inventory",
        &Image::from_nbt(id, nbt)?.encode()?,
    );
    Some(Nbt::from(image).write_canonical().to_vec())
}

fn write_arrival(id: uuid::Uuid, nbt: &mut NbtCompound, bytes_: &[u8], vitals: bool) -> Option<()> {
    let image = crate::content::read_nbt(bytes_)?;
    let dimension = image.get_string("Dimension")?;
    if dimension.len() > 256 || !dimension.contains(':') {
        return None;
    }
    let [NbtTag::Double(x), NbtTag::Double(y), NbtTag::Double(z)] = image.get_list("Pos")? else {
        return None;
    };
    let [NbtTag::Float(yaw), NbtTag::Float(pitch)] = image.get_list("Rotation")? else {
        return None;
    };
    if ![x, y, z]
        .into_iter()
        .all(|coordinate| coordinate.is_finite())
        || !yaw.is_finite()
        || !pitch.is_finite()
    {
        return None;
    }
    let inventory = Image::decode(id, &bytes(&image, "inventory")?)?;
    if Image::from_nbt(id, nbt)?.revision.checked_add(1) != Some(inventory.revision) {
        return None;
    }
    for key in LOCATION_KEYS {
        nbt.put(key, image.get(key)?.clone());
    }
    nbt.put_int("PortalCooldown", 0);
    write_experience(nbt, image.get_int("xp")?)?;
    if vitals {
        Vitals::read(&image)?.write(nbt);
    }
    inventory.write_nbt(nbt)?;
    (arrival_image(id, nbt, vitals)?.as_slice() == bytes_).then_some(())
}

const POTION_FIELDS: [&str; 4] = ["Health", "AbsorptionAmount", "attributes", "active_effects"];

pub fn potion_image(nbt: &NbtCompound) -> NbtCompound {
    let mut image = NbtCompound::new();
    for key in POTION_FIELDS {
        if let Some(value) = nbt.get(key) {
            image.put(key, value.clone());
        }
    }
    if let Some(effects) = image.get_list("active_effects") {
        let mut effects = effects.to_vec();
        effects.sort_by_cached_key(|tag| {
            tag.extract_compound()
                .map(|tag| Nbt::from(tag.clone()).write_canonical())
        });
        image.put_list("active_effects", effects);
    }
    image
}

pub fn write_potion_image(nbt: &mut NbtCompound, image: &NbtCompound) {
    for key in POTION_FIELDS {
        if let Some(value) = image.get(key) {
            nbt.put(key, value.clone());
        } else {
            nbt.child_tags.remove(key);
        }
    }
}

pub fn vitals_image(nbt: &NbtCompound) -> NbtCompound {
    let mut image = potion_image(nbt);
    if let Some(cooldown) = nbt.get("invulnerable_time") {
        image.put("invulnerable_time", cooldown.clone());
    }
    image
}

pub fn write_vitals_image(nbt: &mut NbtCompound, image: &NbtCompound) {
    write_potion_image(nbt, image);
    if let Some(cooldown) = image.get("invulnerable_time") {
        nbt.put("invulnerable_time", cooldown.clone());
    } else {
        nbt.child_tags.remove("invulnerable_time");
    }
}

/// Canonical food and inventory participant. Unrelated player NBT is preserved.
pub fn food_image(id: uuid::Uuid, nbt: &NbtCompound) -> Option<Vec<u8>> {
    let mut image = NbtCompound::new();
    let level = nbt.get_int("foodLevel")?;
    let saturation = nbt.get_float("foodSaturationLevel")?;
    if !(0..=20).contains(&level) || !(0.0..=20.0).contains(&saturation) {
        return None;
    }
    image.put_int("foodLevel", level);
    image.put_float("foodSaturationLevel", saturation);
    if let Some(pending) = nbt.get(PENDING_FOOD_EFFECTS) {
        let stack = ItemStack::read_item_stack(pending.extract_compound()?)?;
        if stack.item_count != 1 {
            return None;
        }
        image.put_compound(PENDING_FOOD_EFFECTS, stack.to_nbt()?);
    }
    put_bytes(
        &mut image,
        "inventory",
        &Image::from_nbt(id, nbt)?.encode()?,
    );
    Some(Nbt::from(image).write_canonical().to_vec())
}

fn write_food(id: uuid::Uuid, nbt: &mut NbtCompound, encoded: &[u8]) -> Option<()> {
    let image = crate::content::read_nbt(encoded)?;
    let inventory = Image::decode(id, &bytes(&image, "inventory")?)?;
    if Image::from_nbt(id, nbt)?.revision.checked_add(1) != Some(inventory.revision) {
        return None;
    }
    nbt.put_int("foodLevel", image.get_int("foodLevel")?);
    nbt.put_float(
        "foodSaturationLevel",
        image.get_float("foodSaturationLevel")?,
    );
    if let Some(pending) = image.get_compound(PENDING_FOOD_EFFECTS) {
        nbt.put_compound(PENDING_FOOD_EFFECTS, pending.clone());
    } else {
        nbt.child_tags.remove(PENDING_FOOD_EFFECTS);
    }
    inventory.write_nbt(nbt)?;
    (food_image(id, nbt)?.as_slice() == encoded).then_some(())
}

const FOOD_FIELDS: [&str; 2] = ["foodLevel", "foodSaturationLevel"];

pub fn consumption_image(nbt: &NbtCompound, food: bool) -> Option<NbtCompound> {
    let mut image = potion_image(nbt);
    if food {
        let level = nbt.get_int("foodLevel")?;
        let saturation = nbt.get_float("foodSaturationLevel")?;
        if !(0..=20).contains(&level) || !saturation.is_finite() || saturation < 0.0 {
            return None;
        }
        image.put_int("foodLevel", level);
        image.put_float("foodSaturationLevel", saturation);
    }
    Some(image)
}

fn consumption_bytes(nbt: &NbtCompound, target: &Target) -> Option<Vec<u8>> {
    let image = if matches!(target, Target::PlayerVitals(_)) {
        vitals_image(nbt)
    } else {
        consumption_image(nbt, matches!(target, Target::PlayerConsumption(_)))?
    };
    Some(Nbt::from(image).write_canonical().to_vec())
}

const MEAL_LOCATION: [&str; 4] = ["Dimension", "Pos", "fall_distance", "RootVehicle"];

pub fn meal_image(id: uuid::Uuid, nbt: &NbtCompound) -> Option<Vec<u8>> {
    let mut image = NbtCompound::new();
    put_bytes(&mut image, "food", &food_image(id, nbt)?);
    image.put_compound("living", vitals_image(nbt));
    for key in MEAL_LOCATION {
        if let Some(value) = nbt.get(key) {
            image.put(key, value.clone());
        }
    }
    Some(Nbt::from(image).write_canonical().to_vec())
}

fn write_meal(id: uuid::Uuid, nbt: &mut NbtCompound, encoded: &[u8]) -> Option<()> {
    let image = crate::content::read_nbt(encoded)?;
    if image.get("Dimension") != nbt.get("Dimension") {
        return None;
    }
    let [NbtTag::Double(x), NbtTag::Double(y), NbtTag::Double(z)] = image.get_list("Pos")? else {
        return None;
    };
    if ![x, y, z].into_iter().all(|value| value.is_finite()) {
        return None;
    }
    write_food(id, nbt, &bytes(&image, "food")?)?;
    write_vitals_image(nbt, image.get_compound("living")?);
    for key in MEAL_LOCATION {
        if let Some(value) = image.get(key) {
            nbt.put(key, value.clone());
        } else {
            nbt.child_tags.remove(key);
        }
    }
    (meal_image(id, nbt)?.as_slice() == encoded).then_some(())
}

pub fn combine_inventory_experience(mut inventory: Vec<u8>, experience: i32) -> Vec<u8> {
    inventory.extend_from_slice(&experience.to_le_bytes());
    inventory
}

fn inventory_image(id: uuid::Uuid, nbt: &NbtCompound, include_experience: bool) -> Option<Vec<u8>> {
    let mut inventory = Image::from_nbt(id, nbt)?.encode()?;
    if include_experience {
        inventory.extend_from_slice(&experience_image(nbt)?);
    }
    Some(inventory)
}

fn read_inventory_image(
    id: uuid::Uuid,
    bytes: &[u8],
    include_experience: bool,
) -> Option<(Image, Option<i32>)> {
    if include_experience {
        let (inventory, experience) = bytes.split_last_chunk::<4>()?;
        Some((
            Image::decode(id, inventory)?,
            Some(i32::from_le_bytes(*experience)),
        ))
    } else {
        Some((Image::decode(id, bytes)?, None))
    }
}

pub struct PlayerStorage<'a>(pub &'a ServerPlayerData);

impl PlayerStorage<'_> {
    fn apply_consumption(&self, id: &uuid::Uuid, edit: &Edit) -> Result<(), ReplayError> {
        let mut nbt = self
            .0
            .load_persisted_data(id)
            .map_err(|_| ReplayError::Unavailable)?
            .ok_or(ReplayError::Stale)?;
        if edit.before != consumption_bytes(&nbt, &edit.target) {
            return Err(ReplayError::Stale);
        }
        let after = edit.after.as_deref().ok_or(ReplayError::Stale)?;
        let image = crate::content::read_nbt(after).ok_or(ReplayError::Stale)?;
        if consumption_bytes(&image, &edit.target).as_deref() != Some(after) {
            return Err(ReplayError::Stale);
        }
        if matches!(edit.target, Target::PlayerVitals(_)) {
            write_vitals_image(&mut nbt, &image);
        } else {
            write_potion_image(&mut nbt, &image);
        }
        if matches!(edit.target, Target::PlayerConsumption(_)) {
            for name in FOOD_FIELDS {
                nbt.put(name, image.get(name).cloned().ok_or(ReplayError::Stale)?);
            }
        }
        let saved = self
            .0
            .save_menu_snapshot(id, None, nbt)
            .map_err(|_| ReplayError::Unavailable)?;
        (consumption_bytes(&saved, &edit.target).as_deref() == Some(after))
            .then_some(())
            .ok_or(ReplayError::Unavailable)
    }

    fn apply_experience(&self, id: &uuid::Uuid, edit: &Edit) -> Result<(), ReplayError> {
        let mut nbt = self
            .0
            .load_persisted_data(id)
            .map_err(|_| ReplayError::Unavailable)?
            .ok_or(ReplayError::Stale)?;
        let before = experience_image(&nbt).ok_or(ReplayError::Stale)?;
        if Some(before) != edit.before {
            return Err(ReplayError::Stale);
        }
        let bytes = edit.after.as_deref().ok_or(ReplayError::Stale)?;
        let total = i32::from_le_bytes(bytes.try_into().map_err(|_| ReplayError::Stale)?);
        write_experience(&mut nbt, total).ok_or(ReplayError::Stale)?;
        let saved = self
            .0
            .save_menu_snapshot(id, None, nbt)
            .map_err(|_| ReplayError::Unavailable)?;
        if experience_image(&saved) != edit.after {
            return Err(ReplayError::Unavailable);
        }
        Ok(())
    }
}

impl Storage for PlayerStorage<'_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        if let Target::PlayerLiving(id) | Target::PlayerConsumption(id) | Target::PlayerVitals(id) =
            target
        {
            return self
                .0
                .load_persisted_data(id)
                .map_err(|_| ReplayError::Unavailable)
                .map(|nbt| {
                    nbt.map(|nbt| consumption_bytes(&nbt, target).ok_or(ReplayError::Stale))
                        .transpose()
                })?;
        }
        if let Target::PlayerFood(id) | Target::PlayerMeal(id) = target {
            let image = if matches!(target, Target::PlayerMeal(_)) {
                meal_image
            } else {
                food_image
            };
            return self
                .0
                .load_persisted_data(id)
                .map_err(|_| ReplayError::Unavailable)?
                .map(|nbt| image(*id, &nbt).ok_or(ReplayError::Stale))
                .transpose();
        }
        if let Target::PlayerArrival(id) | Target::PlayerArrivalVitals(id) = target {
            let vitals = matches!(target, Target::PlayerArrivalVitals(_));
            return self
                .0
                .load_persisted_data(id)
                .map_err(|_| ReplayError::Unavailable)?
                .map(|nbt| arrival_image(*id, &nbt, vitals).ok_or(ReplayError::Stale))
                .transpose();
        }
        if let Target::PlayerExperience(id) = target {
            return self
                .0
                .load_persisted_data(id)
                .map_err(|_| ReplayError::Unavailable)?
                .map(|nbt| experience_image(&nbt).ok_or(ReplayError::Stale))
                .transpose();
        }
        let (id, include_experience) = match target {
            Target::Player(id) => (id, false),
            Target::PlayerInventoryExperience(id) => (id, true),
            _ => return Err(ReplayError::Unavailable),
        };
        self.0
            .load_persisted_data(id)
            .map_err(|_| ReplayError::Unavailable)?
            .map(|nbt| inventory_image(*id, &nbt, include_experience).ok_or(ReplayError::Stale))
            .transpose()
    }

    #[expect(
        clippy::too_many_lines,
        reason = "keep journal target checks with the durable write"
    )]
    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        if let Target::PlayerLiving(id) | Target::PlayerConsumption(id) | Target::PlayerVitals(id) =
            &edit.target
        {
            return self.apply_consumption(id, edit);
        }
        if let Target::PlayerFood(id) | Target::PlayerMeal(id) = &edit.target {
            type ReadImage = fn(uuid::Uuid, &NbtCompound) -> Option<Vec<u8>>;
            type WriteImage = fn(uuid::Uuid, &mut NbtCompound, &[u8]) -> Option<()>;
            let (image, write): (ReadImage, WriteImage) =
                if matches!(&edit.target, Target::PlayerMeal(_)) {
                    (meal_image, write_meal)
                } else {
                    (food_image, write_food)
                };
            let mut nbt = self
                .0
                .load_persisted_data(id)
                .map_err(|_| ReplayError::Unavailable)?
                .ok_or(ReplayError::Stale)?;
            if image(*id, &nbt) != edit.before {
                return Err(ReplayError::Stale);
            }
            write(
                *id,
                &mut nbt,
                edit.after.as_deref().ok_or(ReplayError::Stale)?,
            )
            .ok_or(ReplayError::Stale)?;
            let saved = self
                .0
                .save_menu_snapshot(id, None, nbt)
                .map_err(|_| ReplayError::Unavailable)?;
            return if image(*id, &saved) == edit.after {
                Ok(())
            } else {
                Err(ReplayError::Unavailable)
            };
        }
        if let Target::PlayerArrival(id) | Target::PlayerArrivalVitals(id) = &edit.target {
            let vitals = matches!(edit.target, Target::PlayerArrivalVitals(_));
            let mut nbt = self
                .0
                .load_persisted_data(id)
                .map_err(|_| ReplayError::Unavailable)?
                .ok_or(ReplayError::Stale)?;
            if arrival_image(*id, &nbt, vitals) != edit.before {
                return Err(ReplayError::Stale);
            }
            write_arrival(
                *id,
                &mut nbt,
                edit.after.as_deref().ok_or(ReplayError::Stale)?,
                vitals,
            )
            .ok_or(ReplayError::Stale)?;
            let saved = self
                .0
                .save_menu_snapshot(id, None, nbt)
                .map_err(|_| ReplayError::Unavailable)?;
            if arrival_image(*id, &saved, vitals) != edit.after {
                return Err(ReplayError::Unavailable);
            }
            return Ok(());
        }
        if let Target::PlayerExperience(id) = &edit.target {
            return self.apply_experience(id, edit);
        }
        let (id, include_experience) = match &edit.target {
            Target::Player(id) => (id, false),
            Target::PlayerInventoryExperience(id) => (id, true),
            _ => return Err(ReplayError::Unavailable),
        };
        let (before, _) = edit
            .before
            .as_deref()
            .and_then(|bytes| read_inventory_image(*id, bytes, include_experience))
            .ok_or(ReplayError::Stale)?;
        let (after, experience) = edit
            .after
            .as_deref()
            .and_then(|bytes| read_inventory_image(*id, bytes, include_experience))
            .ok_or(ReplayError::Stale)?;
        if before.revision.checked_add(1) != Some(after.revision) {
            return Err(ReplayError::Stale);
        }
        let mut nbt = self
            .0
            .load_persisted_data(id)
            .map_err(|_| ReplayError::Unavailable)?
            .ok_or(ReplayError::Stale)?;
        if inventory_image(*id, &nbt, include_experience) != edit.before {
            return Err(ReplayError::Stale);
        }
        after.write_nbt(&mut nbt).ok_or(ReplayError::Stale)?;
        if let Some(experience) = experience {
            write_experience(&mut nbt, experience).ok_or(ReplayError::Stale)?;
        }
        let saved = self
            .0
            .save_menu_snapshot(id, None, nbt)
            .map_err(|_| ReplayError::Unavailable)?;
        if inventory_image(*id, &saved, include_experience) != edit.after {
            return Err(ReplayError::Unavailable);
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::menu_checkpoint::fixture_journal;
    use std::time::Duration;
    use uuid::Uuid;

    #[test]
    fn arrival_replay_updates_pose_xp_and_inventory_together() {
        let root = std::env::temp_dir().join(format!("mmc-player-arrival-{}", Uuid::new_v4()));
        let id = Uuid::new_v4();
        let storage = ServerPlayerData::new(
            root.join("players").join("data"),
            Duration::from_secs(60),
            true,
        );
        let (journal, mut before) = fixture_journal(id, "fixture:arrival", b"new");
        before.put_string("Dimension", "minecraft:overworld".to_owned());
        before.put_list("Pos", vec![0.5f64.into(), 64.0f64.into(), 0.5f64.into()]);
        before.put_list("Rotation", vec![0.0f32.into(), 0.0f32.into()]);
        before.put_int("Unrelated", 42);
        write_experience(&mut before, 42).unwrap();
        let mut after = before.clone();
        after.put_string("Dimension", "minecraft:the_nether".to_owned());
        after.put_list("Pos", vec![12.5f64.into(), 62.0f64.into(), 55.5f64.into()]);
        after.put_list("Rotation", vec![90.0f32.into(), 15.0f32.into()]);
        write_experience(&mut after, 30).unwrap();
        Image::decode(id, &journal.pending.after)
            .unwrap()
            .write_nbt(&mut after)
            .unwrap();
        let edit = Edit {
            target: Target::PlayerArrival(id),
            before: arrival_image(id, &before, false),
            after: arrival_image(id, &after, false),
        };
        assert!(edit.before.is_some() && edit.after.is_some() && edit.before != edit.after);
        storage.save_menu_snapshot(&id, None, before).unwrap();
        let mut adapter = PlayerStorage(&storage);
        adapter.apply(&edit).unwrap();
        assert_eq!(adapter.read(&edit.target).unwrap(), edit.after);
        assert_eq!(adapter.apply(&edit), Err(ReplayError::Stale));
        let saved = storage.load_persisted_data(&id).unwrap().unwrap();
        assert_eq!(saved.get_string("Dimension"), Some("minecraft:the_nether"));
        assert_eq!(saved.get_int("XpTotal"), Some(30));
        assert_eq!(saved.get_int("Unrelated"), Some(42));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn inventory_and_experience_share_one_player_snapshot() {
        let root = std::env::temp_dir().join(format!("mmc-player-inventory-xp-{}", Uuid::new_v4()));
        let player = Uuid::new_v4();
        let storage = ServerPlayerData::new(
            root.join("players").join("data"),
            Duration::from_secs(60),
            true,
        );
        let (journal, mut nbt) = fixture_journal(player, "fixture:inventory_xp", b"new");
        nbt.put_int("PortalCooldown", 12);
        write_experience(&mut nbt, 42).unwrap();
        storage.save_menu_snapshot(&player, None, nbt).unwrap();
        let edit = Edit {
            target: Target::PlayerInventoryExperience(player),
            before: Some(combine_inventory_experience(journal.pending.before, 42)),
            after: Some(combine_inventory_experience(journal.pending.after, 0)),
        };
        let mut adapter = PlayerStorage(&storage);
        assert_eq!(adapter.read(&edit.target).unwrap(), edit.before);
        adapter.apply(&edit).unwrap();
        assert_eq!(adapter.read(&edit.target).unwrap(), edit.after);
        assert_eq!(adapter.apply(&edit), Err(ReplayError::Stale));
        let saved = storage.load_persisted_data(&player).unwrap().unwrap();
        assert_eq!(saved.get_int("XpTotal"), Some(0));
        assert_eq!(saved.get_int("PortalCooldown"), Some(12));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn arrival_vitals_use_a_distinct_preimage_and_preserve_legacy_replay() {
        let id = Uuid::new_v4();
        let (journal, mut saved) = fixture_journal(id, "fixture:vitals", b"new");
        saved.put_string("Dimension", "minecraft:overworld".to_owned());
        saved.put_list("Pos", vec![0.5f64.into(), 64.0f64.into(), 0.5f64.into()]);
        saved.put_list("Rotation", vec![0.0f32.into(), 0.0f32.into()]);
        write_experience(&mut saved, 42).unwrap();
        Vitals {
            health: 19.0,
            food: 18,
        }
        .write(&mut saved);
        let legacy_before = arrival_image(id, &saved, false);
        let before = arrival_image(id, &saved, true);
        let mut after = saved.clone();
        Vitals {
            health: 16.5,
            food: 14,
        }
        .write(&mut after);
        assert_eq!(legacy_before, arrival_image(id, &after, false));
        assert_ne!(before, arrival_image(id, &after, true));
        Image::decode(id, &journal.pending.after)
            .unwrap()
            .write_nbt(&mut after)
            .unwrap();
        let image = arrival_image(id, &after, true).unwrap();
        write_arrival(id, &mut saved, &image, true).unwrap();
        assert_eq!(saved.get_float("Health"), Some(16.5));
        assert_eq!(saved.get_int("foodLevel"), Some(14));
        assert_eq!(arrival_image(id, &saved, true), Some(image));
    }

    #[test]
    fn inventory_replay_preserves_other_player_data_and_rejects_stale_images() {
        let root = std::env::temp_dir().join(format!("mmc-player-transfer-{}", Uuid::new_v4()));
        let player = Uuid::new_v4();
        let storage = ServerPlayerData::new(
            root.join("players").join("data"),
            Duration::from_secs(60),
            true,
        );
        let (journal, mut nbt) = fixture_journal(player, "fixture:inventory", b"new");
        nbt.put_int("Unrelated", 42);
        storage.save_menu_snapshot(&player, None, nbt).unwrap();
        let edit = Edit {
            target: Target::Player(player),
            before: Some(journal.pending.before),
            after: Some(journal.pending.after),
        };
        let mut adapter = PlayerStorage(&storage);
        assert_eq!(adapter.read(&edit.target).unwrap(), edit.before);
        adapter.apply(&edit).unwrap();
        assert_eq!(adapter.read(&edit.target).unwrap(), edit.after);
        assert_eq!(adapter.apply(&edit), Err(ReplayError::Stale));
        assert_eq!(
            storage
                .load_persisted_data(&player)
                .unwrap()
                .unwrap()
                .get_int("Unrelated"),
            Some(42)
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
