//! Durable menu drop plans and exact entity record validation.

use moddedmc_api::abi::{MAX_STACK_BYTES, Str};
use pumpkin_core::{
    entity::{EntityBase, experience_orb::ExperienceOrbEntity, player::Player},
    world::{DURABLE_ENTITY_MARKER, World},
};
use pumpkin_data::item_stack::ItemStack;
use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{digest, same_stack};

/// The item entity's identity and full native record are decided before
/// either the archive or the player inventory changes.
#[derive(Clone)]
pub struct DropPlan {
    pub dimension: String,
    pub record: NbtCompound,
}

pub fn dimension_key(world: &World) -> Option<String> {
    let folder = &world.level.level_folder;
    let relative = folder.dim_folder.strip_prefix(&folder.root_folder).ok()?;
    relative
        .components()
        .map(|part| match part {
            std::path::Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .map(|parts| parts.join("/"))
}

pub(super) fn drop_id(player: Uuid, revision: i64, index: usize) -> Uuid {
    let mut hasher = Sha256::new();
    hasher.update(b"moddedmc:menu-drop-v1");
    hasher.update(player.as_bytes());
    hasher.update(revision.to_le_bytes());
    hasher.update((index as u64).to_le_bytes());
    let hash = hasher.finalize();
    let mut id = [0; 16];
    id.copy_from_slice(&hash[..16]);
    id[6] = (id[6] & 0x0f) | 0x80;
    id[8] = (id[8] & 0x3f) | 0x80;
    Uuid::from_bytes(id)
}

impl DropPlan {
    pub(super) fn capture(
        player: &Player,
        revision: i64,
        index: usize,
        stack: &ItemStack,
        ground: bool,
    ) -> Option<Self> {
        let world = player.world();
        // A plugin cancellation cannot safely be replayed after the source
        // transaction commits, and plugin callbacks may re-enter inventories.
        // Keep this path fail-closed when such an external participant exists.
        if world.server.upgrade()?.plugin_manager.has_handlers::<pumpkin_core::plugin::api::events::entity::entity_spawn::EntitySpawnEvent>() {
            return None;
        }
        let id = drop_id(player.gameprofile.id, revision, index);
        let entity = if ground {
            use pumpkin_core::entity::{Entity, item::ItemEntity};
            use pumpkin_core::plugin::api::events::entity::item_spawn::ItemSpawnEvent;
            use pumpkin_data::entity::EntityType;
            if world
                .server
                .upgrade()?
                .plugin_manager
                .has_handlers::<ItemSpawnEvent>()
            {
                return None;
            }
            let at = player.living_entity.entity.block_pos.load().0.to_f64();
            let item = ItemEntity::new(
                Entity::from_uuid(id, world.clone(), at, &EntityType::ITEM),
                stack.clone(),
            );
            item.set_pickup_delay(0);
            item
        } else {
            player.prepare_drop_entity(id, stack.clone())
        };
        let mut record = NbtCompound::new();
        entity.write_nbt(&mut record);
        record.put_bool(DURABLE_ENTITY_MARKER, true);
        let plan = Self {
            dimension: dimension_key(&world)?,
            record,
        };
        plan.validates(id, Some(stack)).then_some(plan)
    }

    pub(super) fn is_experience(&self) -> bool {
        ExperienceOrbEntity::is_durable_record(&self.record)
    }

    pub fn id(&self) -> Option<Uuid> {
        self.record.get_uuid("UUID")
    }

    pub(super) fn validates(&self, id: Uuid, expected: Option<&ItemStack>) -> bool {
        if self.dimension.len() > 512
            || (!self.dimension.is_empty() && self.dimension.split('/').any(|part| {
                part.is_empty() || part == "." || part == ".." || part.contains(['\\', ':'])
            }))
            || self.id() != Some(id)
            || self.record.get_bool(DURABLE_ENTITY_MARKER) != Some(true)
            || self.record.get_list("Pos").is_none_or(|pos| {
                pos.len() != 3 || pos.iter().enumerate().any(|(axis, tag)| !matches!(tag, NbtTag::Double(v) if v.is_finite() && v.abs() <= if axis == 1 { 20_000_000.0 } else { 30_000_000.0 }))
            })
            || self.record.get("Passengers").is_some()
        {
            return false;
        }
        if self.record.get_string("id") == Some("minecraft:falling_block") {
            return expected.is_none()
                && pumpkin_core::entity::falling::FallingEntity::is_journaled_content_record(
                    &self.record,
                )
                && self
                    .record
                    .get_compound("TileEntityData")
                    .is_some_and(|data| {
                        Nbt::from(data.clone()).write_canonical().len()
                            <= moddedmc_api::abi::MAX_BLOCK_ENTITY_BYTES
                    });
        }
        if self.record.get_string("id") == Some("minecraft:interaction") {
            if pumpkin_core::entity::interaction::InteractionEntity::is_queued_consumption_record(
                &self.record,
            ) {
                return expected.is_none();
            }
            let Some(actor) = self
                .record
                .get_compound("data")
                .and_then(|data| data.get_compound("moddedmc"))
            else {
                return false;
            };
            return expected.is_none()
                && actor
                    .get_string("native_actor")
                    .is_some_and(|owner| !owner.is_empty())
                && matches!(actor.get("native_actor_physics"), Some(NbtTag::Byte(0 | 1)))
                && matches!(actor.get("native_actor_data"), Some(NbtTag::ByteArray(bytes)) if !bytes.is_empty() && bytes.len() <= moddedmc_api::abi::MAX_ENTITY_DATA_BYTES)
                && self
                    .record
                    .get_float("width")
                    .is_some_and(|width| (0.001..=16.0).contains(&width))
                && self
                    .record
                    .get_float("height")
                    .is_some_and(|height| (0.001..=16.0).contains(&height));
        }
        if matches!(
            self.record.get_string("id"),
            Some("minecraft:minecart" | "minecraft:chest_minecart" | "minecraft:furnace_minecart")
        ) {
            return expected.is_none()
                && pumpkin_core::entity::vehicle::minecart::mounted::matches_record(
                    &self.record,
                    None,
                );
        }
        if self.is_experience()
            || pumpkin_core::world::is_durable_controlled_projectile(&self.record)
            || pumpkin_core::world::is_durable_native_projectile(&self.record)
            || pumpkin_core::entity::projectile::firework_rocket::FireworkRocketEntity::is_durable_machine_record(&self.record)
            || pumpkin_core::entity::projectile::mounted_payload::is_durable_mounted_record(&self.record)
        {
            return expected.is_none();
        }
        if self.record.get_string("id") == Some("minecraft:splash_potion") {
            return expected.is_none()
                && pumpkin_core::entity::projectile::splash_potion::SplashPotionEntity::is_fixed_impact_record(
                    &self.record,
                );
        }
        if self.record.get_string("id") != Some("minecraft:item") {
            return expected.is_none() && self.living_record();
        }
        let Some(item) = self.record.get_compound("Item") else {
            return false;
        };
        let bytes = Nbt::from(item.clone()).write_canonical();
        bytes.len() <= MAX_STACK_BYTES
            && crate::stacks::read_stack(Str::new(&bytes)).is_some_and(|stack| {
                !stack.is_empty()
                    && stack.item_count <= stack.get_max_stack_size()
                    && expected.is_none_or(|expected| same_stack(&stack, expected))
                    && stack
                        .to_nbt()
                        .is_some_and(|nbt| Nbt::from(nbt).write_canonical() == bytes)
            })
    }

    fn living_record(&self) -> bool {
        use pumpkin_data::entity::EntityType;
        self.record
            .get_string("id")
            .and_then(|id| EntityType::from_name(id.strip_prefix("minecraft:")?))
            .is_some_and(|ty| ty.saveable && ty != &EntityType::PLAYER && !ty.attributes.is_empty())
            && self
                .record
                .get_float("Health")
                .is_some_and(|health| health.is_finite() && health > 0.0)
    }

    pub(super) fn compound(&self) -> NbtCompound {
        let mut nbt = NbtCompound::new();
        nbt.put_string("dimension", self.dimension.clone());
        nbt.put_compound("entity", self.record.clone());
        nbt
    }

    pub(super) fn from_compound(nbt: &NbtCompound) -> Option<Self> {
        if nbt.child_tags.len() != 2 {
            return None;
        }
        Some(Self {
            dimension: nbt.get_string("dimension")?.to_owned(),
            record: nbt.get_compound("entity")?.clone(),
        })
    }

    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut bytes = Nbt::from(self.compound()).write_canonical().to_vec();
        bytes.extend_from_slice(&digest(&bytes));
        (bytes.len() <= moddedmc_api::abi::MAX_SAVED_DATA_BYTES).then_some(bytes)
    }

    pub fn decode(id: Uuid, encoded: &[u8]) -> Option<Self> {
        if encoded.len() > moddedmc_api::abi::MAX_SAVED_DATA_BYTES {
            return None;
        }
        let (payload, checksum) = encoded.split_at_checked(encoded.len().checked_sub(32)?)?;
        if digest(payload).as_slice() != checksum {
            return None;
        }
        let mut cursor = std::io::Cursor::new(payload);
        let nbt = Nbt::read(&mut pumpkin_nbt::deserializer::NbtReadHelperJava::new(
            &mut cursor,
        ))
        .ok()?
        .root_tag;
        if cursor.position() != payload.len() as u64 {
            return None;
        }
        let plan = Self::from_compound(&nbt)?;
        plan.validates(id, None).then_some(plan)
    }
}

