//! Worn-armor and held-weapon hooks: change or cancel damage a player takes or deals.
use std::sync::OnceLock;

use crate::{
    InterfacePrefix, InterfaceUnavailable, RegistrationError, Registry, abi, content::World,
    entities::Entity, guard, s,
};

#[derive(Clone, Copy)]
pub struct Equipment(InterfacePrefix<abi::EquipmentV1>);

/// The damage a player wearing `item` takes. `armor` is the head, chest, legs and feet item ids.
/// Return a negative value to cancel the hit.
pub type WornHurt = fn(
    world: World<'_>,
    item: &str,
    wearer: Entity<'_>,
    armor: [&str; 4],
    damage_type: &str,
    amount: f32,
    fall_distance: f32,
) -> f32;

/// The melee damage a player holding `item` deals to `target`, before its defenses.
pub type WeaponHit = fn(
    world: World<'_>,
    item: &str,
    attacker: Entity<'_>,
    target: Entity<'_>,
    damage_type: &str,
    amount: f32,
) -> f32;

static WORN: OnceLock<WornHurt> = OnceLock::new();
static WEAPON: OnceLock<WeaponHit> = OnceLock::new();
pub type SuccessfulWeaponHit = fn(World<'_>, &str, Entity<'_>, Entity<'_>, f32);
static SUCCESSFUL_WEAPON: OnceLock<SuccessfulWeaponHit> = OnceLock::new();
/// Main hand, feet, legs, chest, head, offhand; None retains native equipment.
pub type MobSpawnEquipment = fn(World<'_>, Entity<'_>, u8, u64) -> [Option<String>; 6];
static MOB_SPAWN: OnceLock<MobSpawnEquipment> = OnceLock::new();
pub type LivingEquipmentTick = fn(World<'_>, Entity<'_>, [&[u8]; 6]) -> [Option<Vec<u8>>; 6];
static LIVING_TICK: OnceLock<LivingEquipmentTick> = OnceLock::new();
pub struct SourceDamage<'a> {
    pub world: World<'a>,
    pub victim: Entity<'a>,
    pub direct: Option<Entity<'a>>,
    pub cause: Option<Entity<'a>>,
    pub damage_type: &'a str,
    pub main_hand: &'a [u8],
    pub amount: f32,
    pub incoming: f32,
    pub blocked: f32,
    pub roll20: u32,
}
pub type SourceDamageHandler = fn(SourceDamage<'_>);
static SOURCE_DAMAGE: OnceLock<SourceDamageHandler> = OnceLock::new();

pub fn require() -> Result<Equipment, InterfaceUnavailable> {
    // SAFETY: EquipmentV1 is the published table type; only the original prefix is required.
    unsafe {
        InterfacePrefix::require(
            abi::EQUIPMENT,
            1,
            std::mem::offset_of!(abi::EquipmentV1, worn_armor),
        )
    }
    .map(Equipment)
}

/// One handler per mod for each hook; it receives the item id.
fn same<F: Copy>(slot: &OnceLock<F>, handler: F, eq: fn(F, F) -> bool) -> bool {
    eq(*slot.get_or_init(|| handler), handler)
}

impl Equipment {
    pub fn require_source_damage(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::EquipmentV1, on_source_damage))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.on_source_damage",
                version: 1,
            })
    }

    pub fn on_source_damage(
        self,
        reg: &mut Registry<'_>,
        callback: SourceDamageHandler,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, on_source_damage))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        if SOURCE_DAMAGE.set(callback).is_err() {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: checked table extension and live registration.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_source_damage).read())(reg.reg, source_damage)
        })
    }
    pub fn require_living_equipment_tick(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::EquipmentV1,
                on_living_equipment_tick
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.on_living_equipment_tick",
                version: 1,
            })
    }

    pub fn on_living_equipment_tick(
        self,
        reg: &mut Registry<'_>,
        callback: LivingEquipmentTick,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::EquipmentV1,
            on_living_equipment_tick
        )) else {
            return Err(RegistrationError::InvalidDefinition);
        };
        if LIVING_TICK.set(callback).is_err() {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: checked extension and live registration.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_living_equipment_tick).read())(reg.reg, living_equipment_tick)
        })
    }
    pub fn require_mob_spawn_equipment(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::EquipmentV1,
                on_mob_spawn_equipment
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.on_mob_spawn_equipment",
                version: 1,
            })
    }

    pub fn on_mob_spawn_equipment(
        self,
        reg: &mut Registry<'_>,
        callback: MobSpawnEquipment,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::EquipmentV1,
            on_mob_spawn_equipment
        )) else {
            return Err(RegistrationError::InvalidDefinition);
        };
        if MOB_SPAWN.set(callback).is_err() {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: the table field exists, and registration and trampoline are live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_mob_spawn_equipment).read())(reg.reg, mob_spawn_equipment)
        })
    }
    pub fn require_successful_weapon_hit(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::EquipmentV1,
                on_successful_weapon_hit
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.on_successful_weapon_hit",
                version: 1,
            })
    }

    pub fn on_successful_weapon_hit(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        handler: SuccessfulWeaponHit,
    ) -> Result<(), RegistrationError> {
        if !same(&SUCCESSFUL_WEAPON, handler, std::ptr::fn_addr_eq) {
            return Err(RegistrationError::InvalidDefinition);
        }
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::EquipmentV1,
            on_successful_weapon_hit
        )) else {
            return Err(RegistrationError::InvalidDefinition);
        };
        // SAFETY: registration and item are borrowed; the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_successful_weapon_hit).read())(
                reg.reg,
                s(item),
                successful_weapon,
            )
        })
    }

    pub fn on_worn_hurt(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        handler: WornHurt,
    ) -> Result<(), RegistrationError> {
        if !same(&WORN, handler, std::ptr::fn_addr_eq) {
            return Err(RegistrationError::InvalidDefinition);
        }
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, on_worn_hurt))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        // SAFETY: the field is present, registration and item id are borrowed, trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_worn_hurt).read())(reg.reg, s(item), worn)
        })
    }

    pub fn on_weapon_hit(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        handler: WeaponHit,
    ) -> Result<(), RegistrationError> {
        if !same(&WEAPON, handler, std::ptr::fn_addr_eq) {
            return Err(RegistrationError::InvalidDefinition);
        }
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, on_weapon_hit))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        // SAFETY: the field is present, registration and item id are borrowed, trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_weapon_hit).read())(reg.reg, s(item), weapon)
        })
    }

    /// Read the head, chest, legs and feet item IDs (minecraft:air for empty slots).
    /// None for non-players or hosts without the appended call.
    pub fn worn_armor(self, player: Entity<'_>) -> Option<[String; 4]> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, worn_armor))?;
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the field is present, the entity is live and the sink collects synchronously.
        if !unsafe { ((&raw const (*api).worn_armor).read())(player.raw(), sink) } {
            return None;
        }
        decode_armor(&data)
    }

    /// Require the appended query for all living entities.
    pub fn require_living_armor(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::EquipmentV1, living_armor))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.living_armor",
                version: 1,
            })
    }

    /// Read head, chest, legs and feet IDs; None for nonliving entities or older hosts.
    pub fn living_armor(self, entity: Entity<'_>) -> Option<[String; 4]> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, living_armor))?;
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the field is present, the entity is live and the sink collects synchronously.
        if !unsafe { ((&raw const (*api).living_armor).read())(entity.raw(), sink) } {
            return None;
        }
        decode_armor(&data)
    }

    pub fn require_stack_slot(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::EquipmentV1, stack_slot))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.stack_slot",
                version: 1,
            })
    }

    /// Preferred slot of a saved stack, including effective component overrides.
    pub fn stack_slot(self, stack: &[u8]) -> Option<Slot> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, stack_slot))?;
        // SAFETY: the checked table contains this field; the stack is borrowed.
        let index = unsafe { ((&raw const (*api).stack_slot).read())(abi::Str::new(stack)) };
        Slot::from_index(index)
    }

    pub fn require_armor_change(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::EquipmentV1,
                stack_prevents_armor_change
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.stack_prevents_armor_change",
                version: 1,
            })
    }

    /// Whether the stack's effective enchantment effects prevent armor removal.
    pub fn stack_prevents_armor_change(self, stack: &[u8]) -> Option<bool> {
        let api = self.0.upto(std::mem::offset_of!(
            abi::EquipmentV1,
            stack_prevents_armor_change
        ))?;
        // SAFETY: the checked table contains the field, and the stack is borrowed.
        match unsafe {
            ((&raw const (*api).stack_prevents_armor_change).read())(abi::Str::new(stack))
        } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
}

unsafe extern "C" fn mob_spawn_equipment(
    world: abi::WorldRef,
    entity: abi::EntityRef,
    difficulty: u8,
    seed: u64,
    out: abi::Sink,
) {
    guard("mob spawn equipment", (), || {
        let (Some(callback), Some(world), Some(entity)) = (
            MOB_SPAWN.get(),
            World::borrowed(world),
            Entity::borrowed(entity),
        ) else {
            return;
        };
        for (slot, item) in callback(world, entity, difficulty, seed)
            .into_iter()
            .enumerate()
        {
            if let Some(item) = item {
                // SAFETY: sink copies the borrowed string synchronously.
                unsafe { (out.put)(out.ctx, slot as u64, s(&item)) };
            }
        }
    });
}

unsafe extern "C" fn living_equipment_tick(
    world: abi::WorldRef,
    entity: abi::EntityRef,
    stacks: *const [abi::Str; 6],
    out: abi::Sink,
) {
    guard("living equipment tick", (), || {
        // SAFETY: host borrows the six stack views for the callback.
        let (Some(callback), Some(world), Some(entity), Some(stacks)) = (
            LIVING_TICK.get(),
            World::borrowed(world),
            Entity::borrowed(entity),
            unsafe { stacks.as_ref() },
        ) else {
            return;
        };
        // SAFETY: stack contents are borrowed until the callback returns.
        let views = stacks.map(|stack| unsafe { stack.bytes() });
        for (slot, replacement) in callback(world, entity, views).into_iter().enumerate() {
            if let Some(replacement) = replacement {
                // SAFETY: sink copies the proposed bytes synchronously.
                unsafe { (out.put)(out.ctx, slot as u64, abi::Str::new(&replacement)) };
            }
        }
    });
}

unsafe extern "C" fn source_damage(raw: *const abi::SourceDamageContext) {
    guard("source damage", (), || {
        // SAFETY: the host borrows the context and its handles for this call.
        let Some(raw) = (unsafe { raw.as_ref() }) else {
            return;
        };
        let (Some(callback), Some(world), Some(victim)) = (
            SOURCE_DAMAGE.get(),
            World::borrowed(raw.world),
            Entity::borrowed(raw.victim),
        ) else {
            return;
        };
        callback(SourceDamage {
            world,
            victim,
            direct: Entity::borrowed(raw.direct),
            cause: Entity::borrowed(raw.cause),
            // SAFETY: the host borrows both strings throughout this callback.
            damage_type: unsafe { raw.damage_type.str() },
            // SAFETY: the saved stack bytes are borrowed for this call.
            main_hand: unsafe { raw.main_hand.bytes() },
            amount: raw.amount,
            incoming: raw.incoming,
            blocked: raw.blocked,
            roll20: raw.roll20,
        });
    });
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Slot {
    MainHand,
    Feet,
    Legs,
    Chest,
    Head,
    OffHand,
    Body,
    Saddle,
}

impl Slot {
    fn from_index(index: i32) -> Option<Self> {
        Some(match index {
            0 => Self::MainHand,
            1 => Self::Feet,
            2 => Self::Legs,
            3 => Self::Chest,
            4 => Self::Head,
            5 => Self::OffHand,
            6 => Self::Body,
            7 => Self::Saddle,
            _ => return None,
        })
    }
}

fn decode_armor(data: &[u8]) -> Option<[String; 4]> {
    let mut ids = std::str::from_utf8(data).ok()?.split('\n');
    let armor = [ids.next()?, ids.next()?, ids.next()?, ids.next()?];
    if ids.next().is_some() || armor.contains(&"") {
        return None;
    }
    Some(armor.map(str::to_owned))
}

unsafe extern "C" fn worn(
    world: abi::WorldRef,
    item: abi::Str,
    wearer: abi::EntityRef,
    armor: *const [abi::Str; 4],
    damage_type: abi::Str,
    amount: f32,
    fall_distance: f32,
) -> f32 {
    guard("worn item hurt", amount, || {
        // SAFETY: the host borrows the four ids for this call.
        let (Some(handler), Some(world), Some(wearer), Some(armor)) = (
            WORN.get(),
            World::borrowed(world),
            Entity::borrowed(wearer),
            unsafe { armor.as_ref() },
        ) else {
            return amount;
        };
        // SAFETY: the host borrows every id for this call.
        let (item, damage_type, armor) = unsafe {
            (
                item.str(),
                damage_type.str(),
                [
                    armor[0].str(),
                    armor[1].str(),
                    armor[2].str(),
                    armor[3].str(),
                ],
            )
        };
        handler(
            world,
            item,
            wearer,
            armor,
            damage_type,
            amount,
            fall_distance,
        )
    })
}

unsafe extern "C" fn weapon(
    world: abi::WorldRef,
    item: abi::Str,
    attacker: abi::EntityRef,
    target: abi::EntityRef,
    damage_type: abi::Str,
    amount: f32,
) -> f32 {
    guard("weapon hit", amount, || {
        let (Some(handler), Some(world), Some(attacker), Some(target)) = (
            WEAPON.get(),
            World::borrowed(world),
            Entity::borrowed(attacker),
            Entity::borrowed(target),
        ) else {
            return amount;
        };
        // SAFETY: the host borrows both ids for this call.
        let (item, damage_type) = unsafe { (item.str(), damage_type.str()) };
        handler(world, item, attacker, target, damage_type, amount)
    })
}

unsafe extern "C" fn successful_weapon(
    world: abi::WorldRef,
    item: abi::Str,
    attacker: abi::EntityRef,
    target: abi::EntityRef,
    amount: f32,
) {
    guard("successful weapon hit", (), || {
        let (Some(handler), Some(world), Some(attacker), Some(target)) = (
            SUCCESSFUL_WEAPON.get(),
            World::borrowed(world),
            Entity::borrowed(attacker),
            Entity::borrowed(target),
        ) else {
            return;
        };
        // SAFETY: the host borrows the item id for the call.
        handler(world, unsafe { item.str() }, attacker, target, amount);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn armor_order_and_invalid_payloads() {
        assert_eq!(
            decode_armor(b"minecraft:air\nmod:chest\nminecraft:iron_leggings\nmod:boots"),
            Some(
                [
                    "minecraft:air",
                    "mod:chest",
                    "minecraft:iron_leggings",
                    "mod:boots"
                ]
                .map(str::to_owned)
            )
        );
        assert_eq!(decode_armor(b"a\nb\nc"), None);
        assert_eq!(decode_armor(b"a\nb\nc\nd\ne"), None);
        assert_eq!(decode_armor(b"a\n\nc\nd"), None);
        assert_eq!(decode_armor(&[255]), None);
    }

    #[test]
    fn original_prefix_has_hooks_but_no_armor_read() {
        let prefix = InterfacePrefix::<abi::EquipmentV1> {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::EquipmentV1, worn_armor),
        };
        assert!(
            prefix
                .upto(std::mem::offset_of!(abi::EquipmentV1, on_worn_hurt))
                .is_some()
        );
        assert!(
            prefix
                .upto(std::mem::offset_of!(abi::EquipmentV1, on_weapon_hit))
                .is_some()
        );
        assert!(
            prefix
                .upto(std::mem::offset_of!(abi::EquipmentV1, worn_armor))
                .is_none()
        );
    }

    #[test]
    fn older_equipment_prefix_rejects_living_armor() {
        let prefix = InterfacePrefix::<abi::EquipmentV1> {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::EquipmentV1, living_armor),
        };
        let equipment = Equipment(prefix);
        assert!(equipment.require_successful_weapon_hit().is_ok());
        assert!(equipment.require_living_armor().is_err());
    }

    #[test]
    fn stack_slot_extension_is_size_checked_and_indices_are_stable() {
        let equipment = Equipment(InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::EquipmentV1, stack_slot),
        });
        assert!(equipment.require_living_armor().is_ok());
        assert!(equipment.require_stack_slot().is_err());
        assert!(equipment.require_armor_change().is_err());
        assert!(equipment.require_mob_spawn_equipment().is_err());
        assert!(equipment.require_living_equipment_tick().is_err());
        assert!(equipment.require_source_damage().is_err());
        assert_eq!(equipment.stack_slot(b"invalid"), None);
        assert_eq!(equipment.stack_prevents_armor_change(b"invalid"), None);
        assert_eq!(Slot::from_index(0), Some(Slot::MainHand));
        assert_eq!(Slot::from_index(4), Some(Slot::Head));
        assert_eq!(Slot::from_index(7), Some(Slot::Saddle));
        assert_eq!(Slot::from_index(-1), None);
        assert_eq!(Slot::from_index(8), None);
    }
}
