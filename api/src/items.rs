//! Items with no block: ingots, alloys, tools and the like.

use std::sync::OnceLock;

use crate::{
    InterfacePrefix, InterfaceUnavailable, RegistrationError, Registry, abi, entities::Entity,
    guard, require_interface, s,
};

/// Exact release armor material facts. Slot order is feet, legs, chest, head.
/// Durability belongs to the item factory when its material does not provide it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArmorDefaults {
    pub defense: [u16; 4],
    pub durability: Option<[u16; 4]>,
    pub enchantability: i32,
    pub toughness: f32,
    pub knockback: f32,
}

/// Human armor equipment slots in the released material array order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum ArmorSlot {
    Feet,
    Legs,
    Chest,
    Head,
}

impl ArmorSlot {
    pub const ALL: [Self; 4] = [Self::Feet, Self::Legs, Self::Chest, Self::Head];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Feet => "feet",
            Self::Legs => "legs",
            Self::Chest => "chest",
            Self::Head => "head",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArmorPieceDefaults {
    pub slot: ArmorSlot,
    pub defense: u16,
    pub durability: Option<u16>,
    pub enchantability: i32,
    pub toughness: f32,
    pub knockback: f32,
}

impl ArmorDefaults {
    #[must_use]
    pub const fn at(self, slot: ArmorSlot) -> ArmorPieceDefaults {
        let index = slot as usize;
        ArmorPieceDefaults {
            slot,
            defense: self.defense[index],
            durability: match self.durability {
                Some(wear) => Some(wear[index]),
                None => None,
            },
            enchantability: self.enchantability,
            toughness: self.toughness,
            knockback: self.knockback,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Items(InterfacePrefix<abi::ItemsV1>);

pub fn require() -> Result<Items, InterfaceUnavailable> {
    // SAFETY: the base fields are unchanged and later fields are checked before use.
    unsafe { InterfacePrefix::require(abi::ITEMS, 1, abi::ITEMS_V1_BASE_SIZE) }.map(Items)
}

#[derive(Clone, Copy)]
pub struct MiningOverflow(&'static abi::MiningOverflowV1);

pub fn require_mining_overflow() -> Result<MiningOverflow, InterfaceUnavailable> {
    // SAFETY: the complete named table is checked during lookup.
    unsafe { require_interface(abi::MINING_OVERFLOW, 1) }.map(MiningOverflow)
}

impl MiningOverflow {
    /// Store remaining native mining loot in this registered item's container
    /// component when the player's main inventory has no empty slot.
    pub fn register(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        slots: u8,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registration and ID are borrowed for this call.
        RegistrationError::from_code(unsafe { (self.0.register)(reg.reg, s(item), slots) })
    }
}

#[derive(Clone, Copy)]
pub struct ItemDefaults(&'static abi::ItemDefaultsV1);

pub fn require_defaults() -> Result<ItemDefaults, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:item_defaults v1.
    unsafe { require_interface(abi::ITEM_DEFAULTS, 1) }.map(ItemDefaults)
}

#[derive(Clone, Copy)]
pub struct BlockItemDefaults(&'static abi::ItemDefaultsV1Block);

pub fn require_block_defaults() -> Result<BlockItemDefaults, InterfaceUnavailable> {
    // SAFETY: require the full appended table, leaving the original prefix intact.
    unsafe { require_interface(abi::ITEM_DEFAULTS, 1) }.map(BlockItemDefaults)
}

#[derive(Clone, Copy)]
pub struct ItemDefaultsWithRemovals(&'static abi::ItemDefaultsV1Removals);

pub fn require_defaults_with_removals() -> Result<ItemDefaultsWithRemovals, InterfaceUnavailable> {
    // SAFETY: the appended table is required in full.
    unsafe { require_interface(abi::ITEM_DEFAULTS, 1) }.map(ItemDefaultsWithRemovals)
}

/// Registered-drink finish policy: fixed potion contents and completion-time use statistic. Does not change custody.
#[derive(Clone, Copy)]
pub struct FixedPotionFinish(&'static abi::ItemDefaultsV1FixedPotion);

pub fn require_fixed_potion_finish() -> Result<FixedPotionFinish, InterfaceUnavailable> {
    // SAFETY: require the full extended size; old hosts are refused.
    unsafe { require_interface(abi::ITEM_DEFAULTS, 1) }.map(FixedPotionFinish)
}

impl FixedPotionFinish {
    pub fn register(self, reg: &mut Registry<'_>, item: &str) -> Result<(), RegistrationError> {
        // SAFETY: the staged registration and item ID are borrowed only for this call.
        RegistrationError::from_code(unsafe { (self.0.fixed_potion)(reg.reg, s(item)) })
    }
}

/// Native completed hand-use policy for a registered food that prevents insomnia.
#[derive(Clone, Copy)]
pub struct RestResetFinish(&'static abi::ItemDefaultsV1RestReset);

pub fn require_rest_reset_finish() -> Result<RestResetFinish, InterfaceUnavailable> {
    // SAFETY: require the full extended size; earlier hosts are refused.
    unsafe { require_interface(abi::ITEM_DEFAULTS, 1) }.map(RestResetFinish)
}

impl RestResetFinish {
    /// Declare the effect on an already registered, owned food. No manual statistic mutation.
    pub fn register(self, reg: &mut Registry<'_>, item: &str) -> Result<(), RegistrationError> {
        // SAFETY: the staged registration and item ID are borrowed only for this call.
        RegistrationError::from_code(unsafe { (self.0.reset_rest)(reg.reg, s(item)) })
    }
}

impl ItemDefaultsWithRemovals {
    /// Register a standalone item with explicit default overrides and removals.
    pub fn add_item(
        self,
        reg: &mut Registry<'_>,
        item: &Item<'_>,
        defaults: &[u8],
    ) -> Result<(), RegistrationError> {
        let def = item.definition();
        // SAFETY: the definition and bytes are borrowed for the call.
        RegistrationError::from_code(unsafe {
            (self.0.add_item_with_removals)(reg.reg, &def, abi::Str::new(defaults))
        })
    }
}

impl BlockItemDefaults {
    /// Override components of an already-staged owned block item using a one-count
    /// paper stack's explicit named-root NBT components. Duplicate calls fail.
    pub fn set(
        self,
        reg: &mut Registry<'_>,
        block: &str,
        defaults: &[u8],
    ) -> Result<(), RegistrationError> {
        // SAFETY: registration and borrowed bytes are live for the call.
        RegistrationError::from_code(unsafe {
            (self.0.set_block)(reg.reg, s(block), abi::Str::new(defaults))
        })
    }
}

#[derive(Clone, Copy)]
pub struct Compostability(&'static abi::CompostabilityV1);

pub fn require_compostability() -> Result<Compostability, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:compostability v1.
    unsafe { require_interface(abi::COMPOSTABILITY, 1) }.map(Compostability)
}

impl Compostability {
    /// Register an exact server-side composting probability for a custom item or block item.
    pub fn register(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        chance: f32,
    ) -> Result<(), RegistrationError> {
        // SAFETY: registrar and item ID are borrowed during this call.
        RegistrationError::from_code(unsafe { (self.0.register)(reg.reg, s(item), chance) })
    }
}

#[derive(Clone, Copy)]
pub struct VanillaItemOverrides(InterfacePrefix<abi::VanillaItemOverridesV1Components>);

pub fn require_vanilla_overrides() -> Result<VanillaItemOverrides, InterfaceUnavailable> {
    // SAFETY: this is the published table type for vanilla_item_overrides v1.
    unsafe {
        InterfacePrefix::require(
            abi::VANILLA_ITEM_OVERRIDES,
            1,
            std::mem::size_of::<abi::VanillaItemOverridesV1>(),
        )
    }
    .map(VanillaItemOverrides)
}

impl VanillaItemOverrides {
    pub fn require_components(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::VanillaItemOverridesV1Components,
                components
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:vanilla_item_overrides.components",
                version: 1,
            })
    }

    /// Override the components changed by a saved one-count stack of the same vanilla item.
    pub fn components(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        patch: &[u8],
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(
                abi::VanillaItemOverridesV1Components,
                components
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the appended operation is size checked. Arguments are borrowed for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).components).read())(reg.reg, s(item), abi::Str::new(patch))
        })
    }

    /// Set an exact server-side compost probability for a vanilla item.
    pub fn compost(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        chance: f32,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registrar and item ID are borrowed for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).base.compost).read())(reg.reg, s(item), chance)
        })
    }

    /// Set normal furnace burn ticks; zero disables fuel use.
    pub fn fuel(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        ticks: u16,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registrar and item ID are borrowed for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).base.fuel).read())(reg.reg, s(item), ticks)
        })
    }

    /// Set a vanilla item's remainder, or explicitly suppress it with None.
    pub fn remainder(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        remainder: Option<&str>,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registrar and item IDs are borrowed for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).base.remainder).read())(
                reg.reg,
                s(item),
                s(remainder.unwrap_or_default()),
            )
        })
    }
}

impl ItemDefaults {
    pub fn add_item(
        self,
        reg: &mut Registry<'_>,
        item: &Item<'_>,
        defaults: &[u8],
    ) -> Result<(), RegistrationError> {
        let def = item.definition();
        // SAFETY: registration, definition and NBT are borrowed for this call.
        RegistrationError::from_code(unsafe {
            (self.0.add_item)(reg.reg, &def, abi::Str::new(defaults))
        })
    }
}

pub struct Item<'a> {
    pub id: &'a str,
    pub display_name: &'a str,
    /// The vanilla item it behaves like (stack size, food, tool), such as `minecraft:iron_ingot`.
    pub carrier: &'a str,
    pub model: &'a str,
}

/// Display a synchronized integer field without adding components to the item.
pub struct ItemGauge<'a> {
    pub data_key: &'a str,
    pub capacity: i32,
    pub bar_color: u32,
    pub text_color: u32,
    pub unit: &'a str,
}

/// Display an unsigned little-endian wear value from synchronized custom data.
pub struct ItemWearGauge<'a> {
    pub data_key: &'a str,
    pub prefix: &'a str,
    pub capacity: i32,
    pub offset: u16,
}

/// Read-only charge presentation using a typed long in synchronized custom data.
/// Register only when the consumer's energy requirement is enabled.
pub struct ItemEnergyGauge<'a> {
    pub data_key: &'a str,
    pub capacity: i64,
    /// Optional localization key accepting stored, capacity and percentage arguments.
    pub tooltip_key: &'a str,
}

impl Item<'_> {
    fn definition(&self) -> abi::ContentItemDefinition {
        abi::ContentItemDefinition {
            id: s(self.id),
            display_name: s(self.display_name),
            carrier: s(self.carrier),
            model: s(self.model),
        }
    }
}

impl Items {
    pub fn require_ranged_profile(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ItemsV1, ranged_profile))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::ITEMS,
                version: 1,
            })
    }

    pub fn require_item_gauge(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ItemsV1, item_gauge))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::ITEMS,
                version: 1,
            })
    }

    /// Use the native bow or crossbow behavior with this item's own draw time and speed.
    pub fn ranged_profile(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        pull_ticks: i32,
        projectile_speed: f32,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ItemsV1, ranged_profile))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the table prefix was checked; registration and item are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).ranged_profile).read())(
                reg.reg,
                s(item),
                pull_ticks,
                projectile_speed,
            )
        })
    }

    /// Register a read-only bar and compact value/capacity tooltip for an owned item.
    pub fn item_gauge(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        gauge: &ItemGauge<'_>,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ItemsV1, item_gauge))
            .ok_or(RegistrationError::InvalidDefinition)?;
        let definition = abi::ItemGaugeDefinition {
            data_key: s(gauge.data_key),
            capacity: gauge.capacity,
            bar_color: gauge.bar_color,
            text_color: gauge.text_color,
            unit: s(gauge.unit),
        };
        // SAFETY: the table prefix was checked and all arguments are borrowed for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).item_gauge).read())(reg.reg, s(item), &definition)
        })
    }

    /// Register a native-style visual wear bar backed by a versioned byte array.
    pub fn item_wear_gauge(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        gauge: &ItemWearGauge<'_>,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ItemsV1, item_wear_gauge))
            .ok_or(RegistrationError::InvalidDefinition)?;
        let definition = abi::ItemWearGaugeDefinition {
            data_key: s(gauge.data_key),
            prefix: s(gauge.prefix),
            capacity: gauge.capacity,
            offset: gauge.offset,
        };
        // SAFETY: the field is size-checked and the definition is borrowed for this call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).item_wear_gauge).read())(reg.reg, s(item), &definition)
        })
    }

    /// Check for the optional long energy presentation tail before registration.
    pub fn require_item_energy_gauge(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ItemsV1, item_energy_gauge))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::ITEMS,
                version: 1,
            })
    }

    /// Always show a charge bar while a valid long amount is present (missing is zero).
    /// Does not make the stack damageable or alter any authoritative energy value.
    pub fn item_energy_gauge(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        gauge: &ItemEnergyGauge<'_>,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ItemsV1, item_energy_gauge))
            .ok_or(RegistrationError::InvalidDefinition)?;
        let definition = abi::ItemEnergyGaugeDefinition {
            data_key: s(gauge.data_key),
            capacity: gauge.capacity,
            tooltip_key: s(gauge.tooltip_key),
        };
        // SAFETY: the complete table field is checked and all descriptors are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).item_energy_gauge).read())(reg.reg, s(item), &definition)
        })
    }

    /// Check whether the host supports explicit Creative catalog exclusion.
    pub fn require_hide_from_creative(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ItemsV1, hide_from_creative))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::ITEMS,
                version: 1,
            })
    }

    /// Keep a standalone item staged by this registrar out of the Server Mods
    /// Creative catalog, even if its plain or component-variant entry is listed.
    /// Registration, models, ordinary item access and commands remain unchanged.
    pub fn hide_from_creative(
        self,
        reg: &mut Registry<'_>,
        item: &str,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ItemsV1, hide_from_creative))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the table field is size checked and both arguments are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).hide_from_creative).read())(reg.reg, s(item))
        })
    }

    pub fn supports_item_wear_gauge(self) -> bool {
        self.0
            .upto(std::mem::offset_of!(abi::ItemsV1, item_wear_gauge))
            .is_some()
    }

    pub fn require_crafting_remainder(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ItemsV1, crafting_remainder))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::ITEMS,
                version: 1,
            })
    }

    /// Set the exact item returned after a crafting ingredient is consumed.
    pub fn crafting_remainder(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        remainder: &str,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ItemsV1, crafting_remainder))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the table size was checked and the identifiers are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).crafting_remainder).read())(reg.reg, s(item), s(remainder))
        })
    }

    /// Give a registered item a durability bar and a single-item stack limit.
    pub fn item_durability(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        max_damage: u16,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ItemsV1, item_durability))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the table size was checked and the registrar and id are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).item_durability).read())(reg.reg, s(item), max_damage)
        })
    }

    pub fn add_item(
        self,
        reg: &mut Registry<'_>,
        item: &Item<'_>,
    ) -> Result<(), RegistrationError> {
        let def = item.definition();
        // SAFETY: registration and the borrowed definition are live for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).add_item).read())(reg.reg, &def)
        })
    }
}

/// Additional behaviour for content items used in bows and crossbows.
#[derive(Clone, Copy)]
pub struct ArrowAmmo(InterfacePrefix<abi::ArrowAmmoV1>);

pub type ArrowHurt = fn(&str, Entity<'_>);
static AFTER_ARROW_HURT: OnceLock<ArrowHurt> = OnceLock::new();
pub type ArrowPostHit = fn(&str, Entity<'_>, f64, bool) -> abi::ArrowPostHit;
static ARROW_POST_HIT: OnceLock<ArrowPostHit> = OnceLock::new();

pub fn require_arrow_ammo() -> Result<ArrowAmmo, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:arrow_ammo v1.
    unsafe {
        InterfacePrefix::require(
            abi::ARROW_AMMO,
            1,
            std::mem::offset_of!(abi::ArrowAmmoV1, bind_post_hit),
        )
    }
    .map(ArrowAmmo)
}

unsafe extern "C" fn arrow_post_hit(
    item: abi::Str,
    raw: abi::EntityRef,
    base_damage: f64,
    breathes_underwater: bool,
) -> abi::ArrowPostHit {
    guard("arrow post hit", abi::ArrowPostHit::default(), || {
        if let (Some(callback), Some(target)) = (ARROW_POST_HIT.get(), Entity::borrowed(raw)) {
            // SAFETY: the host borrows the item identifier for this call.
            return callback(
                unsafe { item.str() },
                target,
                base_damage,
                breathes_underwater,
            );
        }
        abi::ArrowPostHit::default()
    })
}

unsafe extern "C" fn after_arrow_hurt(item: abi::Str, raw: abi::EntityRef) {
    guard("arrow after hurt", (), || {
        if let (Some(callback), Some(target)) = (AFTER_ARROW_HURT.get(), Entity::borrowed(raw)) {
            // SAFETY: the host borrows the item id and target for this call.
            callback(unsafe { item.str() }, target);
        }
    });
}

impl ArrowAmmo {
    pub fn require_post_hit(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ArrowAmmoV1, bind_post_hit))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:arrow_ammo.bind_post_hit",
                version: 1,
            })
    }

    /// Configure contextual damage and active blocking item wear for an already bound arrow.
    pub fn bind_post_hit(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        callback: ArrowPostHit,
    ) -> Result<(), RegistrationError> {
        self.require_post_hit()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        let first = ARROW_POST_HIT.get_or_init(|| callback);
        if !std::ptr::fn_addr_eq(*first, callback) {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: the checked table contains the appended field; the arguments are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).bind_post_hit).read())(reg.reg, s(item), arrow_post_hit)
        })
    }

    /// Bind an already-staged item with the `minecraft:arrow` carrier. The velocity
    /// multiplier must be finite and positive, and water inertia must be within 0 to 1.
    /// Mods that use the callback must require `moddedmc:entities` in `Mod::start`.
    pub fn bind(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        velocity_multiplier: f32,
        water_inertia: f64,
        after_hurt: ArrowHurt,
    ) -> Result<(), RegistrationError> {
        let first = AFTER_ARROW_HURT.get_or_init(|| after_hurt);
        if !std::ptr::fn_addr_eq(*first, after_hurt) {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: the registration and item id are borrowed and the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).bind).read())(
                reg.reg,
                s(item),
                velocity_multiplier,
                water_inertia,
                after_arrow_hurt,
            )
        })
    }
}
