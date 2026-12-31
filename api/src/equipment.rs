//! Worn-armor and held-weapon hooks: change or cancel damage a player takes or deals.
use std::{
    any::TypeId,
    collections::{BTreeMap, btree_map::Entry},
    sync::{Mutex, OnceLock},
};

use crate::{
    InterfacePrefix, InterfaceUnavailable, RegistrationError, Registry, abi, content::World,
    entities::Entity, guard, s,
};

#[derive(Clone, Copy)]
pub struct Equipment(InterfacePrefix<abi::EquipmentV1>);

#[derive(Clone, Copy)]
pub struct HandWear(&'static abi::PlayerHandWearV1);

pub fn require_hand_wear() -> Result<HandWear, InterfaceUnavailable> {
    // SAFETY: this is the published table type for player_hand_wear v1.
    unsafe { crate::require_interface(abi::PLAYER_HAND_WEAR, 1) }.map(HandWear)
}

impl HandWear {
    /// Damage the hand only if it still holds the exact canonical stack seen by the caller.
    /// Returns true if the stack changed, including when it broke.
    pub fn damage(self, player: Entity<'_>, main_hand: bool, expected: &[u8], amount: u32) -> bool {
        // SAFETY: the entity and snapshot remain live for the synchronous call.
        unsafe { (self.0.damage)(player.raw(), main_hand, abi::Str::new(expected), amount) }
    }
}

/// Pure armor admission policy. The profile is taken from the server's player,
/// not from an inventory packet; an absent player must be handled explicitly.
pub type PlayerEquipmentAdmission = fn(Option<(&str, [u8; 16])>, &[u8], i32) -> bool;
static PLAYER_EQUIPMENT_ADMISSION: OnceLock<PlayerEquipmentAdmission> = OnceLock::new();

unsafe extern "C" fn player_equipment_admission(
    name: abi::Str,
    uuid: *const [u8; 16],
    stack: abi::Str,
    slot: i32,
) -> bool {
    guard("player equipment admission", false, || {
        let Some(handler) = PLAYER_EQUIPMENT_ADMISSION.get() else {
            return false;
        };
        // SAFETY: the profile and complete stack are borrowed for this call.
        let profile = unsafe { uuid.as_ref().map(|uuid| (name.str(), *uuid)) };
        // SAFETY: the host lends the complete stack bytes until the callback returns.
        handler(profile, unsafe { stack.bytes() }, slot)
    })
}

pub type EquipmentConversionHandler = fn(World<'_>, Entity<'_>, Entity<'_>, &[u8]);
static EQUIPMENT_CONVERSION: OnceLock<EquipmentConversionHandler> = OnceLock::new();

unsafe extern "C" fn equipment_converted(
    world: abi::WorldRef,
    source: abi::EntityRef,
    target: abi::EntityRef,
    stack: abi::Str,
) {
    guard("equipment conversion", (), || {
        if let (Some(world), Some(source), Some(target), Some(handler)) = (
            World::borrowed(world),
            Entity::borrowed(source),
            Entity::borrowed(target),
            EQUIPMENT_CONVERSION.get(),
        ) {
            // SAFETY: the host lends complete saved equipment bytes synchronously.
            handler(world, source, target, unsafe { stack.bytes() });
        }
    });
}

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

pub struct BlockingHit<'a> {
    pub defender: Entity<'a>,
    pub attacker: Option<Entity<'a>>,
    pub direct: Option<Entity<'a>>,
    pub item: &'a str,
    pub damage_type: &'a str,
    pub incoming: f32,
    pub blocked: f32,
    pub wear: i32,
    pub disable_ticks: i32,
    pub main_hand: bool,
}

pub type BlockingHitFn = fn(&BlockingHit<'_>) -> abi::BlockingResolution;
static BLOCKING_HIT: OnceLock<BlockingHitFn> = OnceLock::new();

unsafe extern "C" fn blocking_hit(hit: *const abi::BlockingHit, out: *mut abi::BlockingResolution) {
    guard("equipment blocking hit", (), || {
        // SAFETY: the context and writable result are borrowed by the host.
        let (Some(hit), Some(out), Some(handler)) = (
            unsafe { hit.as_ref() },
            unsafe { out.as_mut() },
            BLOCKING_HIT.get(),
        ) else {
            return;
        };
        if let Some(hit) = borrow_blocking_hit(hit) {
            *out = handler(&hit);
        }
    });
}

fn borrow_blocking_hit(hit: &abi::BlockingHit) -> Option<BlockingHit<'_>> {
    Some(BlockingHit {
        defender: Entity::borrowed(hit.defender)?,
        attacker: Entity::borrowed(hit.attacker),
        direct: Entity::borrowed(hit.direct),
        // SAFETY: both strings live for the synchronous callback.
        item: unsafe { hit.item.str() },
        // SAFETY: same lifetime as the blocking hit.
        damage_type: unsafe { hit.damage_type.str() },
        incoming: hit.incoming,
        blocked: hit.blocked,
        wear: hit.wear,
        disable_ticks: hit.disable_ticks,
        main_hand: hit.main_hand,
    })
}

pub struct BlockingDamage {
    pub block: abi::BlockingResolution,
    pub secondary: Option<(&'static str, f32)>,
}

pub type BlockingDamageFn = fn(&BlockingHit<'_>) -> BlockingDamage;
static BLOCKING_DAMAGE: OnceLock<BlockingDamageFn> = OnceLock::new();

unsafe extern "C" fn blocking_damage(
    hit: *const abi::BlockingHit,
    out: *mut abi::BlockingResolutionWithDamage,
) {
    guard("equipment blocking damage", (), || {
        // SAFETY: context and writable result are borrowed by the host.
        let (Some(hit), Some(out), Some(handler)) = (
            unsafe { hit.as_ref() },
            unsafe { out.as_mut() },
            BLOCKING_DAMAGE.get(),
        ) else {
            return;
        };
        if let Some(hit) = borrow_blocking_hit(hit) {
            let result = handler(&hit);
            let (key, amount) = result.secondary.unwrap_or(("", 0.0));
            *out = abi::BlockingResolutionWithDamage {
                block: result.block,
                secondary_type: s(key),
                secondary_amount: amount,
            };
        }
    });
}

static WORN: OnceLock<WornHurt> = OnceLock::new();
static WEAPON: OnceLock<WeaponHit> = OnceLock::new();
static CAUSING_WEAPON: OnceLock<WeaponHit> = OnceLock::new();
pub type SuccessfulWeaponHit = fn(World<'_>, &str, Entity<'_>, Entity<'_>, f32);
static SUCCESSFUL_WEAPON: OnceLock<SuccessfulWeaponHit> = OnceLock::new();

/// An accepted living weapon hit, including the original multipart phase.
pub enum PostMeleeWear<'a> {
    /// The exact surviving direct weapon, not a later hand item.
    Surviving(&'a [u8]),
    Broken,
    Unavailable,
    /// An accepted multipart region at the original pre-wear point.
    /// No surviving or broken stack is implied by this phase.
    LegacyRegion,
}

pub type SuccessfulWeaponWear = fn(World<'_>, &str, Entity<'_>, Entity<'_>, f32, PostMeleeWear<'_>);
static SUCCESSFUL_WEAPON_WEAR: Mutex<BTreeMap<String, SuccessfulWeaponWear>> =
    Mutex::new(BTreeMap::new());

const fn valid_post_melee_wear_bytes(stack: abi::Str) -> bool {
    stack.len <= abi::MAX_STACK_BYTES && (stack.len == 0 || !stack.ptr.is_null())
}

fn decode_post_melee_wear(outcome: u8, stack: &[u8]) -> Option<PostMeleeWear<'_>> {
    match outcome {
        abi::MELEE_WEAR_SURVIVING if (1..=abi::MAX_STACK_BYTES).contains(&stack.len()) => {
            Some(PostMeleeWear::Surviving(stack))
        }
        abi::MELEE_WEAR_BROKEN if stack.is_empty() => Some(PostMeleeWear::Broken),
        abi::MELEE_WEAR_UNAVAILABLE if stack.is_empty() => Some(PostMeleeWear::Unavailable),
        abi::MELEE_WEAR_LEGACY_REGION if stack.is_empty() => Some(PostMeleeWear::LegacyRegion),
        _ => None,
    }
}

pub type BlockingHurt = fn(World<'_>, &str, Entity<'_>, Option<Entity<'_>>, bool, &str, f32) -> i32;
static BLOCKING: OnceLock<BlockingHurt> = OnceLock::new();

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
    pub fn require_player_equipment_admission(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::EquipmentV1,
                on_player_equipment_admission
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.on_player_equipment_admission",
                version: 1,
            })
    }

    /// Restrict an owned item in humanoid armor slots without changing its
    /// normal eligibility or preventing ordinary hand/storage use.
    pub fn on_player_equipment_admission(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        handler: PlayerEquipmentAdmission,
    ) -> Result<(), RegistrationError> {
        if !same(&PLAYER_EQUIPMENT_ADMISSION, handler, std::ptr::fn_addr_eq) {
            return Err(RegistrationError::InvalidDefinition);
        }
        let api = self
            .0
            .upto(std::mem::offset_of!(
                abi::EquipmentV1,
                on_player_equipment_admission
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: checked table, borrowed registry and item, static trampoline.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_player_equipment_admission).read())(
                reg.reg,
                s(item),
                player_equipment_admission,
            )
        })
    }

    pub fn require_powder_snow_boot_marker(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::EquipmentV1,
                powder_snow_boot_marker
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.powder_snow_boot_marker",
                version: 1,
            })
    }

    /// Give any living wearer's boots native powder-snow footing when their
    /// custom-data compound contains the given true byte.
    pub fn powder_snow_boot_marker(
        self,
        registry: &mut Registry<'_>,
        marker: &str,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(
                abi::EquipmentV1,
                powder_snow_boot_marker
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the field is present and the registry and marker are borrowed for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).powder_snow_boot_marker).read())(registry.reg, s(marker))
        })
    }

    pub fn require_player_stack_cooldown(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::EquipmentV1,
                player_stack_cooldown
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.player_stack_cooldown",
                version: 1,
            })
    }

    /// With no duration, return whether the stack can be used. With a duration,
    /// replace its cooldown using its native cooldown group.
    pub fn player_stack_cooldown(self, player: Entity<'_>, slot: u32, ticks: Option<u32>) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::EquipmentV1,
            player_stack_cooldown
        )) else {
            return false;
        };
        let ticks = match ticks {
            Some(ticks) => match i32::try_from(ticks) {
                Ok(ticks) => ticks,
                Err(_) => return false,
            },
            None => -1,
        };
        // SAFETY: table size checked; player is borrowed for this call.
        unsafe { ((&raw const (*api).player_stack_cooldown).read())(player.raw(), slot, ticks) }
    }

    pub fn require_player_attack_aimed(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::EquipmentV1, player_attack_aimed))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.player_attack_aimed",
                version: 1,
            })
    }

    /// Perform a native melee attack on a living target in the player's view.
    /// Reach is the bonus above 4.5 blocks (5 in creative mode).
    pub fn player_attack_aimed(self, player: Entity<'_>, bonus_reach: f32) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, player_attack_aimed))
        else {
            return false;
        };
        // SAFETY: size-checked table and borrowed player.
        unsafe { ((&raw const (*api).player_attack_aimed).read())(player.raw(), bonus_reach) }
    }

    pub fn require_blocking_use_duration(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::EquipmentV1,
                blocking_use_duration
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.blocking_use_duration",
                version: 1,
            })
    }

    /// Set the maximum native blocking duration, in ticks, for a registered item.
    pub fn blocking_use_duration(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        ticks: i32,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::EquipmentV1,
            blocking_use_duration
        )) else {
            return Err(RegistrationError::InvalidDefinition);
        };
        // SAFETY: checked table and borrowed registration and item id.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).blocking_use_duration).read())(reg.reg, s(item), ticks)
        })
    }

    pub fn require_causing_weapon_hurt(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::EquipmentV1,
                on_causing_weapon_hurt
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.on_causing_weapon_hurt",
                version: 1,
            })
    }

    /// Incoming damage from a living attacker with this main-hand item,
    /// including mobs and indirect damage. Return the adjusted raw damage.
    pub fn on_causing_weapon_hurt(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        handler: WeaponHit,
    ) -> Result<(), RegistrationError> {
        if !same(&CAUSING_WEAPON, handler, std::ptr::fn_addr_eq) {
            return Err(RegistrationError::InvalidDefinition);
        }
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::EquipmentV1,
            on_causing_weapon_hurt
        )) else {
            return Err(RegistrationError::InvalidDefinition);
        };
        // SAFETY: checked table, borrowed registration and static callback.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_causing_weapon_hurt).read())(reg.reg, s(item), causing_weapon)
        })
    }

    pub fn require_blocking_hurt(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::EquipmentV1, on_blocking_hurt))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.on_blocking_hurt",
                version: 1,
            })
    }

    /// Observe incoming damage while a living entity is using this item to block.
    /// Return additional active-item durability damage.
    pub fn on_blocking_hurt(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        handler: BlockingHurt,
    ) -> Result<(), RegistrationError> {
        if !same(&BLOCKING, handler, std::ptr::fn_addr_eq) {
            return Err(RegistrationError::InvalidDefinition);
        }
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, on_blocking_hurt))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        // SAFETY: checked table, borrowed registration and static callback.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_blocking_hurt).read())(reg.reg, s(item), blocking_hurt)
        })
    }

    /// Require native source-aware combat mitigation and absorption consumption.
    pub fn require_damage_after_absorb(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::EquipmentV1, damage_after_absorb))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.damage_after_absorb",
                version: 1,
            })
    }

    /// Native armor, enchantments, resistance and absorption for this source.
    /// Does not hurt health or armor. Consumes absorption and returns
    /// (remaining damage, remaining absorption).
    pub fn damage_after_absorb(
        self,
        target: Entity<'_>,
        attacker: Option<Entity<'_>>,
        damage_type: &str,
        damage: f32,
    ) -> Option<(f32, f32)> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, damage_after_absorb))?;
        let mut absorption = 0.0;
        // SAFETY: table field is size checked; both handles and output are borrowed.
        let remaining = unsafe {
            ((&raw const (*api).damage_after_absorb).read())(
                target.raw(),
                attacker.map_or(std::ptr::null(), Entity::raw),
                s(damage_type),
                damage,
                &raw mut absorption,
            )
        };
        remaining.is_finite().then_some((remaining, absorption))
    }

    /// Require the native melee recovery query.
    pub fn require_player_attack_strength(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::EquipmentV1, attack_strength))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.player_attack_strength",
                version: 1,
            })
    }

    /// Native player attack strength at partial tick zero, in 0..=1.
    /// None for a non-player, invalid handle or older host.
    pub fn player_attack_strength(self, player: Entity<'_>) -> Option<f64> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, attack_strength))?;
        // SAFETY: the checked prefix contains this field and the entity is borrowed.
        let strength = unsafe { ((&raw const (*api).attack_strength).read())(player.raw()) };
        (strength.is_finite() && (0.0..=1.0).contains(&strength)).then_some(strength)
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

    /// Require the optional post-wear phase, without extending the original equipment prefix.
    pub fn require_successful_weapon_wear(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::EquipmentV1,
                on_successful_weapon_wear
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.on_successful_weapon_wear",
                version: 1,
            })
    }

    /// Register the owned item's one accepted-hit observation.
    /// Direct hits are post-wear; multipart regions retain the original pre-wear phase.
    /// Do not register the legacy observer for the same item.
    pub fn on_successful_weapon_wear(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        handler: SuccessfulWeaponWear,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::EquipmentV1,
            on_successful_weapon_wear
        )) else {
            return Err(RegistrationError::InvalidDefinition);
        };
        let mut callbacks = SUCCESSFUL_WEAPON_WEAR
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Entry::Vacant(entry) = callbacks.entry(item.to_owned()) else {
            return Err(RegistrationError::DuplicateId);
        };
        // SAFETY: the checked suffix, registration and item id are borrowed for this call.
        // The host only stages the static trampoline; it does not dispatch gameplay here.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_successful_weapon_wear).read())(
                reg.reg,
                s(item),
                successful_weapon_wear,
            )
        })?;
        entry.insert(handler);
        Ok(())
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

    /// Require both appended living hand queries.
    pub fn require_living_hands(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::EquipmentV1, living_held_stack))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.living_hands",
                version: 1,
            })
    }

    /// Read the item ID in the main hand (true) or offhand (false).
    /// None for an empty hand, nonliving entity or older host.
    pub fn living_held_item(self, entity: Entity<'_>, main_hand: bool) -> Option<String> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, living_held_item))?;
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the field is size checked and the entity and sink are borrowed.
        if !unsafe { ((&raw const (*api).living_held_item).read())(entity.raw(), main_hand, sink) }
        {
            return None;
        }
        String::from_utf8(data).ok()
    }

    /// Read the complete saved stack in the main hand (true) or offhand (false).
    /// None for an empty hand, nonliving entity or older host.
    pub fn living_held_stack(self, entity: Entity<'_>, main_hand: bool) -> Option<Vec<u8>> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, living_held_stack))?;
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the field is size checked and the entity and sink are borrowed.
        unsafe { ((&raw const (*api).living_held_stack).read())(entity.raw(), main_hand, sink) }
            .then_some(data)
    }

    /// Require both the canonical living-slot reader and native guarded armor wear.
    pub fn require_living_slot_wear(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::EquipmentV1, wear_armor_slot))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.wear_armor_slot",
                version: 1,
            })
    }

    /// Canonical bytes of the actual occupied slot; no inference from a visual carrier.
    /// An empty, unsupported, or absent slot returns None.
    pub fn living_slot_stack(self, entity: Entity<'_>, slot: Slot) -> Option<Vec<u8>> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, living_slot_stack))?;
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the size-checked table and synchronous sink borrow regular live inputs.
        unsafe { ((&raw const (*api).living_slot_stack).read())(entity.raw(), slot as i32, sink) }
            .then_some(data)
    }

    /// Attempt normal durability once on a head, chest, legs, or feet stack.
    /// A false result (including Unbreaking/Creative or a changed slot) must not be retried.
    pub fn wear_armor_slot(
        self,
        entity: Entity<'_>,
        slot: Slot,
        expected: &[u8],
        amount: u32,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, wear_armor_slot))
        else {
            return false;
        };
        // SAFETY: the field is size checked and the exact stack is borrowed for this call.
        unsafe {
            ((&raw const (*api).wear_armor_slot).read())(
                entity.raw(),
                slot as i32,
                abi::Str::new(expected),
                amount,
            )
        }
    }

    /// Require non-player equipment writes, item use and swing operations.
    pub fn require_living_actions(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::EquipmentV1, living_use_state))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.living_actions",
                version: 1,
            })
    }

    /// Replace or clear a non-player's native equipment. Suppress its native drop
    /// when the mod owns the inventory and handles dropping the item itself.
    pub fn set_living_equipment(
        self,
        entity: Entity<'_>,
        slot: Slot,
        stack: Option<&[u8]>,
        suppress_drop: bool,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, set_living_equipment))
        else {
            return false;
        };
        // SAFETY: the field is size checked and the entity and stack are borrowed.
        unsafe {
            ((&raw const (*api).set_living_equipment).read())(
                entity.raw(),
                slot as i32,
                abi::Str::new(stack.unwrap_or_default()),
                suppress_drop,
            )
        }
    }

    /// Start native use of a non-player's held item. Zero uses its native duration.
    /// Repeated starts with the same active hand leave its elapsed use intact.
    pub fn start_living_use(self, entity: Entity<'_>, main_hand: bool, ticks: i32) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, start_living_use))
        else {
            return false;
        };
        // SAFETY: the field is size checked and the entity is borrowed.
        unsafe { ((&raw const (*api).start_living_use).read())(entity.raw(), main_hand, ticks) }
    }

    /// Stop a non-player's active item use without invoking a release action.
    pub fn stop_living_use(self, entity: Entity<'_>) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, stop_living_use))
        else {
            return false;
        };
        // SAFETY: the field is size checked and the entity is borrowed.
        unsafe { ((&raw const (*api).stop_living_use).read())(entity.raw()) }
    }

    /// Broadcast a non-player arm swing in the selected hand.
    pub fn swing_living_arm(self, entity: Entity<'_>, main_hand: bool) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, swing_living_arm))
        else {
            return false;
        };
        // SAFETY: the field is size checked and the entity is borrowed.
        unsafe { ((&raw const (*api).swing_living_arm).read())(entity.raw(), main_hand) }
    }

    /// Read native active-hand and shield state, including for players.
    pub fn living_use_state(self, entity: Entity<'_>) -> Option<LivingUseState> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, living_use_state))?;
        // SAFETY: the field is size checked and the entity is borrowed.
        let state = unsafe { ((&raw const (*api).living_use_state).read())(entity.raw()) };
        Some(LivingUseState {
            main_hand: match state & !4 {
                0 => None,
                1 => Some(true),
                2 => Some(false),
                _ => return None,
            },
            blocking: state & 4 != 0,
        })
    }

    /// Require use timers and dominant arm observations.
    pub fn require_living_use_details(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::EquipmentV1, living_use_details))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.living_use_details",
                version: 1,
            })
    }

    pub fn living_use_details(self, entity: Entity<'_>) -> Option<abi::LivingUseDetails> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, living_use_details))?;
        let mut details = abi::LivingUseDetails::default();
        // SAFETY: the field is size checked, and the output and entity live for the call.
        unsafe { ((&raw const (*api).living_use_details).read())(entity.raw(), &mut details) }
            .then_some(details)
    }

    pub fn require_blocking_hit(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::EquipmentV1, on_blocking_hit))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.on_blocking_hit",
                version: 1,
            })
    }

    /// Observe and adjust a native block for an owned item or defending mob.
    /// Called before wear and disable. The handler may update its own policy
    /// state, but must leave the live equipment and damage pipeline untouched.
    pub fn on_blocking_hit(
        self,
        reg: &mut Registry<'_>,
        id: &str,
        defending_mob: bool,
        handler: BlockingHitFn,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, on_blocking_hit))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        if !same(&BLOCKING_HIT, handler, std::ptr::fn_addr_eq) {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: the checked table, registration context and name live for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_blocking_hit).read())(
                reg.reg,
                s(id),
                defending_mob,
                blocking_hit,
            )
        })
    }

    pub fn require_blocking_hit_with_damage(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::EquipmentV1,
                on_blocking_hit_with_damage
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.on_blocking_hit_with_damage",
                version: 1,
            })
    }

    /// Register an owned item's block policy with an optional source-less hit.
    pub fn on_blocking_hit_with_damage(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        handler: BlockingDamageFn,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::EquipmentV1,
            on_blocking_hit_with_damage
        )) else {
            return Err(RegistrationError::InvalidDefinition);
        };
        if !same(&BLOCKING_DAMAGE, handler, std::ptr::fn_addr_eq) {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: the checked table, registration context and item live for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_blocking_hit_with_damage).read())(
                reg.reg,
                s(item),
                blocking_damage,
            )
        })
    }

    pub fn attack_strength(self, player: Entity<'_>) -> Option<f64> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, attack_strength))?;
        // SAFETY: the checked function borrows the player during this call.
        let strength = unsafe { ((&raw const (*api).attack_strength).read())(player.raw()) };
        (0.0..=1.0).contains(&strength).then_some(strength)
    }

    pub fn require_damage_active_shield(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::EquipmentV1, damage_active_shield))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.damage_active_shield",
                version: 1,
            })
    }

    /// Award the shield-use statistic and apply native durability to the active
    /// shield in either hand. Returns false if there is no matching active shield.
    pub fn damage_active_shield(self, player: Entity<'_>, amount: u32) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, damage_active_shield))
        else {
            return false;
        };
        // SAFETY: the checked function borrows the player during this call.
        unsafe { ((&raw const (*api).damage_active_shield).read())(player.raw(), amount) }
    }

    pub fn require_disable_active_shield(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::EquipmentV1,
                disable_active_shield
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.disable_active_shield",
                version: 1,
            })
    }

    /// End use of the player's live shield-capable stack in either hand,
    /// using its native cooldown group and disabled sound.
    pub fn disable_active_shield(self, player: Entity<'_>, ticks: u32) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::EquipmentV1,
            disable_active_shield
        )) else {
            return false;
        };
        // SAFETY: the field is size checked and the player is borrowed for the call.
        unsafe { ((&raw const (*api).disable_active_shield).read())(player.raw(), ticks) }
    }

    pub fn require_held_item_use_recording(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::EquipmentV1, record_held_item_use))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.record_held_item_use",
                version: 1,
            })
    }

    /// Trigger the consume-item criterion for a matching held stack. Set
    /// `award_stat` when the native interaction did not already credit item use.
    pub fn record_held_item_use(self, player: Entity<'_>, item: &str, award_stat: bool) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, record_held_item_use))
        else {
            return false;
        };
        // SAFETY: the field is size checked and the item identifier and player are borrowed.
        unsafe {
            ((&raw const (*api).record_held_item_use).read())(
                player.raw(),
                crate::s(item),
                award_stat,
            )
        }
    }

    pub fn require_spawn_equipment(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::EquipmentV1, roll_spawn_equipment))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.spawn_equipment",
                version: 1,
            })
    }

    pub fn require_vanilla_spawn(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::EquipmentV1, on_vanilla_spawn))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.vanilla_spawn",
                version: 1,
            })
    }

    /// Install a pure equipment drop decision for one of this mod's registered items.
    pub fn on_death_drop(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        handler: EquipmentDropHandler,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, on_death_drop))
            .ok_or(RegistrationError::InvalidDefinition)?;
        if !std::ptr::fn_addr_eq(*EQUIPMENT_DROP.get_or_init(|| handler), handler) {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: the table is size checked and registration borrows the item identifier.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_death_drop).read())(reg.reg, s(item), equipment_drop)
        })
    }

    pub fn regional_difficulty(self, mob: Entity<'_>) -> Option<f32> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, regional_difficulty))?;
        // SAFETY: the table is size checked and the mob handle is borrowed for this call.
        let difficulty = unsafe { ((&raw const (*api).regional_difficulty).read())(mob.raw()) };
        (difficulty >= 0.0).then_some(difficulty)
    }

    /// Observe fresh publication of one vanilla mob type, after its equipment and goals.
    pub fn on_vanilla_spawn(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        handler: VanillaSpawnHandler,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, on_vanilla_spawn))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        if !std::ptr::fn_addr_eq(*VANILLA_SPAWN.get_or_init(|| handler), handler) {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: the field is size checked and registration and kind are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_vanilla_spawn).read())(reg.reg, s(kind), vanilla_spawned)
        })
    }

    /// Register a read-only chance rule for this mod's own equipment item.
    pub fn on_equipment_drop(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        handler: EquipmentDropChanceHandler,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, on_equipment_drop))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        if !std::ptr::fn_addr_eq(*EQUIPMENT_DROP_CHANCE.get_or_init(|| handler), handler) {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: registration and item are borrowed and the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_equipment_drop).read())(reg.reg, s(item), equipment_drop_chance)
        })
    }

    /// Require the appended actual lethal actor equipment chance interface.
    pub fn require_equipment_drop_actor(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::EquipmentV1,
                on_equipment_drop_actor
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:equipment.on_equipment_drop_actor",
                version: 1,
            })
    }

    /// Register a pure chance rule with the actual lethal actor class.
    pub fn on_equipment_drop_actor<H: EquipmentDropActorChanceHandler>(
        self,
        reg: &mut Registry<'_>,
        item: &str,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::EquipmentV1,
            on_equipment_drop_actor
        )) else {
            return Err(RegistrationError::InvalidDefinition);
        };
        if !claim_equipment_drop_actor_handler::<H>(&EQUIPMENT_DROP_ACTOR_HANDLER) {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: checked table, borrowed registration and item, static trampoline.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_equipment_drop_actor).read())(
                reg.reg,
                s(item),
                equipment_drop_actor_chance::<H>,
            )
        })
    }

    /// Observe a converted mob that retained this mod's registered equipment.
    pub fn on_equipment_conversion(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        handler: EquipmentConversionHandler,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(
                abi::EquipmentV1,
                on_equipment_conversion
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        if !std::ptr::fn_addr_eq(*EQUIPMENT_CONVERSION.get_or_init(|| handler), handler) {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: the appended field and borrowed registration are valid.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_equipment_conversion).read())(
                reg.reg,
                s(item),
                equipment_converted,
            )
        })
    }

    /// Preserve a named permanent maximum-health modifier and fractional health.
    pub fn inherit_max_health(self, source: Entity<'_>, target: Entity<'_>, id: &str) -> bool {
        self.0
            .upto(std::mem::offset_of!(abi::EquipmentV1, inherit_max_health))
            .is_some_and(|api| {
                // SAFETY: both entities and the modifier identifier are borrowed.
                unsafe {
                    ((&raw const (*api).inherit_max_health).read())(
                        source.raw(),
                        target.raw(),
                        s(id),
                    )
                }
            })
    }

    /// Observe spawn equipment for a vanilla mob type. The roll is in [0, 1).
    /// The SDK uses one handler per mod for all staged types.
    pub fn on_spawn_equipment(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        handler: SpawnEquipmentHandler,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, on_spawn_equipment))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        let callback = SPAWN_EQUIPMENT.get_or_init(|| handler);
        if !std::ptr::fn_addr_eq(*callback, handler) {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: the field is size checked and registration and kind are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_spawn_equipment).read())(reg.reg, s(kind), spawned)
        })
    }

    /// Roll a loot table with the actual mob and its position as loot context.
    pub fn roll_spawn_equipment(
        self,
        world: World<'_>,
        mob: Entity<'_>,
        table: &str,
    ) -> Option<Vec<u8>> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EquipmentV1, roll_spawn_equipment))?;
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the field is size checked and the handles, name and sink are borrowed.
        unsafe {
            ((&raw const (*api).roll_spawn_equipment).read())(
                world.raw(),
                mob.raw(),
                s(table),
                sink,
            )
        }
        .then_some(data)
    }
}

pub type SpawnEquipmentHandler = fn(World<'_>, Entity<'_>, f32);
pub use abi::vanilla_spawn_reason;

pub type EquipmentDropChanceHandler = fn(&[u8], bool, u32) -> Option<f32>;
static EQUIPMENT_DROP_CHANCE: OnceLock<EquipmentDropChanceHandler> = OnceLock::new();

unsafe extern "C" fn equipment_drop_chance(
    stack: abi::Str,
    player_kill: bool,
    looting: u32,
) -> f32 {
    guard("equipment drop", f32::NAN, || {
        // SAFETY: the mod borrows the canonical stack only during this callback.
        EQUIPMENT_DROP_CHANCE
            .get()
            .and_then(|handle| handle(unsafe { stack.bytes() }, player_kill, looting))
            .unwrap_or(f32::NAN)
    })
}

/// Actual lethal actor class; not the victim's historical player-kill credit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EquipmentDropActorKind {
    NonPlayer,
    ClientBackedPlayer,
    SimulatedPlayer,
}

impl EquipmentDropActorKind {
    const fn from_abi(value: u32) -> Option<Self> {
        match value {
            abi::equipment_drop_actor::NON_PLAYER => Some(Self::NonPlayer),
            abi::equipment_drop_actor::CLIENT_BACKED_PLAYER => Some(Self::ClientBackedPlayer),
            abi::equipment_drop_actor::SIMULATED_PLAYER => Some(Self::SimulatedPlayer),
            _ => None,
        }
    }
}

/// A stateless owned-equipment policy, identified by its concrete Rust type.
/// Reuse the same policy type for every item registered by this module.
pub trait EquipmentDropActorChanceHandler: 'static {
    fn chance(raw: &[u8], actor: EquipmentDropActorKind, looting: u32) -> Option<f32>;
}

static EQUIPMENT_DROP_ACTOR_HANDLER: OnceLock<TypeId> = OnceLock::new();

fn claim_equipment_drop_actor_handler<H: EquipmentDropActorChanceHandler>(
    identity: &OnceLock<TypeId>,
) -> bool {
    let id = TypeId::of::<H>();
    *identity.get_or_init(|| id) == id
}

unsafe extern "C" fn equipment_drop_actor_chance<H: EquipmentDropActorChanceHandler>(
    stack: abi::Str,
    actor: u32,
    looting: u32,
) -> f32 {
    guard("equipment drop actor", f32::NAN, || {
        let Some(actor) = EquipmentDropActorKind::from_abi(actor) else {
            return f32::NAN;
        };
        // SAFETY: the mod borrows the canonical stack only during this callback.
        H::chance(unsafe { stack.bytes() }, actor, looting).unwrap_or(f32::NAN)
    })
}

/// Draw values from the spawning mob's native RNG, only during its callback.
pub struct SpawnRandom<'a>(pub(crate) &'a mut abi::SpawnRandom);

impl SpawnRandom<'_> {
    pub fn next_u64(&mut self) -> u64 {
        // SAFETY: the RNG context is live for this borrowed callback.
        unsafe { (self.0.next_u64)(self.0.ctx) }
    }

    /// Draw a uniform integer in 0..bound. A zero bound returns None without drawing.
    pub fn below(&mut self, bound: u32) -> Option<u32> {
        let bound = u64::from(bound);
        if bound == 0 {
            return None;
        }
        let threshold = bound.wrapping_neg() % bound;
        loop {
            let value = self.next_u64();
            if value >= threshold {
                return Some((value % bound) as u32);
            }
        }
    }

    pub fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 * (1.0 / 16_777_216.0)
    }
}

#[repr(i32)]
#[derive(Clone, Copy)]
pub enum DropDecision {
    Vanilla = -1,
    Suppress = 0,
    DropIntact = 1,
}

pub type EquipmentDropHandler = fn(&[u8], Slot, bool, u32, SpawnRandom<'_>) -> DropDecision;
static EQUIPMENT_DROP: OnceLock<EquipmentDropHandler> = OnceLock::new();

unsafe extern "C" fn equipment_drop(
    stack: abi::Str,
    slot: i32,
    caused_by_player: bool,
    looting: u32,
    mut random: abi::SpawnRandom,
) -> i32 {
    guard("equipment drop", DropDecision::Suppress as i32, || {
        let (Some(handler), Some(slot)) = (EQUIPMENT_DROP.get(), Slot::from_index(slot)) else {
            return DropDecision::Vanilla as i32;
        };
        // SAFETY: the saved stack bytes are borrowed for this synchronous call.
        handler(
            unsafe { stack.bytes() },
            slot,
            caused_by_player,
            looting,
            SpawnRandom(&mut random),
        ) as i32
    })
}

pub type VanillaSpawnHandler = fn(World<'_>, Entity<'_>, u32, SpawnRandom<'_>);
static VANILLA_SPAWN: OnceLock<VanillaSpawnHandler> = OnceLock::new();

unsafe extern "C" fn vanilla_spawned(
    world: abi::WorldRef,
    mob: abi::EntityRef,
    reason: u32,
    mut random: abi::SpawnRandom,
) {
    guard("vanilla mob spawn", (), || {
        if let (Some(handler), Some(world), Some(mob)) = (
            VANILLA_SPAWN.get(),
            World::borrowed(world),
            Entity::borrowed(mob),
        ) {
            handler(world, mob, reason, SpawnRandom(&mut random));
        }
    });
}

static SPAWN_EQUIPMENT: OnceLock<SpawnEquipmentHandler> = OnceLock::new();

unsafe extern "C" fn spawned(world: abi::WorldRef, mob: abi::EntityRef, roll: f32) {
    guard("mob spawn equipment", (), || {
        if let (Some(handler), Some(world), Some(mob)) = (
            SPAWN_EQUIPMENT.get(),
            World::borrowed(world),
            Entity::borrowed(mob),
        ) {
            handler(world, mob, roll);
        }
    });
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LivingUseState {
    /// True for main hand, false for offhand, None while idle.
    pub main_hand: Option<bool>,
    pub blocking: bool,
}

#[repr(i32)]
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

unsafe extern "C" fn causing_weapon(
    world: abi::WorldRef,
    item: abi::Str,
    attacker: abi::EntityRef,
    target: abi::EntityRef,
    damage_type: abi::Str,
    amount: f32,
) -> f32 {
    guard("causing weapon hurt", amount, || {
        let (Some(handler), Some(world), Some(attacker), Some(target)) = (
            CAUSING_WEAPON.get(),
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

unsafe extern "C" fn successful_weapon_wear(
    world: abi::WorldRef,
    item: abi::Str,
    attacker: abi::EntityRef,
    target: abi::EntityRef,
    amount: f32,
    outcome: u8,
    stack: abi::Str,
) {
    guard("successful weapon wear", (), || {
        if !valid_post_melee_wear_bytes(stack) {
            return;
        }
        // SAFETY: the host borrows the registered item id for this synchronous call.
        let item = unsafe { item.str() };
        let handler = SUCCESSFUL_WEAPON_WEAR
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(item)
            .copied();
        let (Some(handler), Some(world), Some(attacker), Some(target)) = (
            handler,
            World::borrowed(world),
            Entity::borrowed(attacker),
            Entity::borrowed(target),
        ) else {
            return;
        };
        // SAFETY: the host lends the complete surviving stack for this synchronous call.
        let Some(outcome) = decode_post_melee_wear(outcome, unsafe { stack.bytes() }) else {
            return;
        };
        handler(world, item, attacker, target, amount, outcome);
    });
}

unsafe extern "C" fn blocking_hurt(
    world: abi::WorldRef,
    item: abi::Str,
    blocker: abi::EntityRef,
    attacker: abi::EntityRef,
    direct: bool,
    damage_type: abi::Str,
    amount: f32,
) -> i32 {
    guard("blocking hurt", 0, || {
        let (Some(handler), Some(world), Some(blocker)) = (
            BLOCKING.get(),
            World::borrowed(world),
            Entity::borrowed(blocker),
        ) else {
            return 0;
        };
        // SAFETY: the host borrows the item and source ids until the callback returns.
        let (item, damage_type) = unsafe { (item.str(), damage_type.str()) };
        handler(
            world,
            item,
            blocker,
            Entity::borrowed(attacker),
            direct,
            damage_type,
            amount,
        )
    })
}

#[cfg(test)]
mod equipment_drop_actor_tests {
    use super::*;

    struct FirstPolicy;
    struct OtherPolicy;
    struct AlwaysPolicy;

    impl EquipmentDropActorChanceHandler for AlwaysPolicy {
        fn chance(_: &[u8], _: EquipmentDropActorKind, _: u32) -> Option<f32> {
            Some(1.0)
        }
    }

    fn example_chance(raw: &[u8], actor: EquipmentDropActorKind, looting: u32) -> Option<f32> {
        (raw == [1, 2, 3] && actor == EquipmentDropActorKind::SimulatedPlayer && looting == 2)
            .then_some(0.75)
    }

    impl EquipmentDropActorChanceHandler for FirstPolicy {
        fn chance(raw: &[u8], actor: EquipmentDropActorKind, looting: u32) -> Option<f32> {
            example_chance(raw, actor, looting)
        }
    }

    impl EquipmentDropActorChanceHandler for OtherPolicy {
        fn chance(raw: &[u8], actor: EquipmentDropActorKind, looting: u32) -> Option<f32> {
            example_chance(raw, actor, looting)
        }
    }

    #[test]
    fn actor_policy_type_is_idempotent_and_rejects_distinct_handler_types() {
        let identity = OnceLock::new();
        assert!(claim_equipment_drop_actor_handler::<FirstPolicy>(&identity));
        assert!(claim_equipment_drop_actor_handler::<FirstPolicy>(&identity));
        assert!(!claim_equipment_drop_actor_handler::<OtherPolicy>(
            &identity
        ));
        assert!(claim_equipment_drop_actor_handler::<FirstPolicy>(&identity));
        let opposite = OnceLock::new();
        assert!(claim_equipment_drop_actor_handler::<OtherPolicy>(&opposite));
        assert!(!claim_equipment_drop_actor_handler::<FirstPolicy>(
            &opposite
        ));
    }

    #[test]
    fn actor_policy_trampoline_preserves_exact_inputs_and_delegation() {
        let raw = [1, 2, 3];
        // SAFETY: the borrowed bytes remain live for both synchronous calls.
        let accepted = unsafe {
            equipment_drop_actor_chance::<FirstPolicy>(
                abi::Str::new(&raw),
                abi::equipment_drop_actor::SIMULATED_PLAYER,
                2,
            )
        };
        assert_eq!(accepted, 0.75);
        // SAFETY: the same borrowed bytes remain live during this call.
        let other = unsafe {
            equipment_drop_actor_chance::<FirstPolicy>(
                abi::Str::new(&raw),
                abi::equipment_drop_actor::CLIENT_BACKED_PLAYER,
                2,
            )
        };
        assert!(other.is_nan());
    }

    #[test]
    fn old_equipment_prefix_keeps_legacy_and_refuses_actor_policy() {
        let old = Equipment(InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::EquipmentV1, on_equipment_drop_actor),
        });
        assert!(old.require_equipment_drop_actor().is_err());
        assert!(old.require_successful_weapon_wear().is_ok());
        let new = Equipment(InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::size_of::<abi::EquipmentV1>(),
        });
        assert!(new.require_equipment_drop_actor().is_ok());
    }

    #[test]
    fn unknown_actor_code_cannot_become_a_player() {
        assert_eq!(
            EquipmentDropActorKind::from_abi(abi::equipment_drop_actor::NON_PLAYER),
            Some(EquipmentDropActorKind::NonPlayer)
        );
        assert_eq!(
            EquipmentDropActorKind::from_abi(abi::equipment_drop_actor::CLIENT_BACKED_PLAYER),
            Some(EquipmentDropActorKind::ClientBackedPlayer)
        );
        assert_eq!(
            EquipmentDropActorKind::from_abi(abi::equipment_drop_actor::SIMULATED_PLAYER),
            Some(EquipmentDropActorKind::SimulatedPlayer)
        );
        assert!(EquipmentDropActorKind::from_abi(u32::MAX).is_none());
        // SAFETY: the unknown discriminant is rejected before accessing the stack.
        assert!(
            unsafe { equipment_drop_actor_chance::<AlwaysPolicy>(abi::Str::EMPTY, u32::MAX, 0) }
                .is_nan()
        );
    }
}

#[cfg(test)]
mod successful_weapon_wear_tests {
    use super::*;

    #[test]
    fn previous_equipment_size_does_not_expose_post_wear() {
        let old_size = std::mem::offset_of!(abi::EquipmentV1, on_successful_weapon_wear);
        let old = Equipment(InterfacePrefix {
            ptr: std::ptr::null(),
            size: old_size,
        });
        assert!(old.require_successful_weapon_wear().is_err());
        assert!(old.require_successful_weapon_hit().is_ok());
        let new = Equipment(InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::size_of::<abi::EquipmentV1>(),
        });
        assert!(new.require_successful_weapon_wear().is_ok());
    }

    #[test]
    fn wear_discriminant_and_borrow_are_checked() {
        let bytes = [1, 2, 3];
        assert!(matches!(
            decode_post_melee_wear(abi::MELEE_WEAR_SURVIVING, &bytes),
            Some(PostMeleeWear::Surviving(value)) if value == bytes.as_slice()
        ));
        assert!(matches!(
            decode_post_melee_wear(abi::MELEE_WEAR_BROKEN, &[]),
            Some(PostMeleeWear::Broken)
        ));
        assert!(matches!(
            decode_post_melee_wear(abi::MELEE_WEAR_UNAVAILABLE, &[]),
            Some(PostMeleeWear::Unavailable)
        ));
        assert!(decode_post_melee_wear(abi::MELEE_WEAR_SURVIVING, &[]).is_none());
        assert!(decode_post_melee_wear(abi::MELEE_WEAR_BROKEN, &bytes).is_none());
        assert!(decode_post_melee_wear(abi::MELEE_WEAR_UNAVAILABLE, &bytes).is_none());
        assert!(matches!(
            decode_post_melee_wear(abi::MELEE_WEAR_LEGACY_REGION, &[]),
            Some(PostMeleeWear::LegacyRegion)
        ));
        assert!(decode_post_melee_wear(abi::MELEE_WEAR_LEGACY_REGION, &bytes).is_none());
        assert!(decode_post_melee_wear(255, &[]).is_none());
        assert!(!valid_post_melee_wear_bytes(abi::Str {
            ptr: std::ptr::null(),
            len: 1,
        }));
        assert!(valid_post_melee_wear_bytes(abi::Str::new(&bytes)));
        assert!(
            decode_post_melee_wear(
                abi::MELEE_WEAR_SURVIVING,
                &vec![0; abi::MAX_STACK_BYTES + 1],
            )
            .is_none()
        );
    }
}
