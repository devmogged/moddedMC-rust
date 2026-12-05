//! Authoritative inventory-file adapter. Startup may use it before players
//! join; live callers must hold the player's mutation and save fences.

use pumpkin_core::data::player_server::ServerPlayerData;
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_util::math::experience;

use super::{Edit, ReplayError, Storage, Target};
use crate::menu_checkpoint::Image;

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

pub struct PlayerStorage<'a>(pub &'a ServerPlayerData);

impl Storage for PlayerStorage<'_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        if let Target::PlayerExperience(id) = target {
            return self
                .0
                .load_persisted_data(id)
                .map_err(|_| ReplayError::Unavailable)?
                .map(|nbt| experience_image(&nbt).ok_or(ReplayError::Stale))
                .transpose();
        }
        let Target::Player(id) = target else {
            return Err(ReplayError::Unavailable);
        };
        self.0
            .load_persisted_data(id)
            .map_err(|_| ReplayError::Unavailable)?
            .map(|nbt| {
                Image::from_nbt(*id, &nbt)
                    .and_then(|image| image.encode())
                    .ok_or(ReplayError::Stale)
            })
            .transpose()
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        if let Target::PlayerExperience(id) = &edit.target {
            let mut nbt = self
                .0
                .load_persisted_data(id)
                .map_err(|_| ReplayError::Unavailable)?
                .ok_or(ReplayError::Stale)?;
            if experience_image(&nbt).is_none() || experience_image(&nbt) != edit.before {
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
            return Ok(());
        }
        let Target::Player(id) = &edit.target else {
            return Err(ReplayError::Unavailable);
        };
        let before = edit
            .before
            .as_deref()
            .and_then(|bytes| Image::decode(*id, bytes))
            .ok_or(ReplayError::Stale)?;
        let after = edit
            .after
            .as_deref()
            .and_then(|bytes| Image::decode(*id, bytes))
            .ok_or(ReplayError::Stale)?;
        if before.revision.checked_add(1) != Some(after.revision) {
            return Err(ReplayError::Stale);
        }
        let mut nbt = self
            .0
            .load_persisted_data(id)
            .map_err(|_| ReplayError::Unavailable)?
            .ok_or(ReplayError::Stale)?;
        if Image::from_nbt(*id, &nbt).and_then(|image| image.encode()) != edit.before {
            return Err(ReplayError::Stale);
        }
        after.write_nbt(&mut nbt).ok_or(ReplayError::Stale)?;
        let saved = self
            .0
            .save_menu_snapshot(id, None, nbt)
            .map_err(|_| ReplayError::Unavailable)?;
        if Image::from_nbt(*id, &saved).and_then(|image| image.encode()) != edit.after {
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
