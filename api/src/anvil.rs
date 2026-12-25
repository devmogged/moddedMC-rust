//! Two-input recipes, repair material overrides and wear exemptions for the vanilla anvil.

use crate::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    crafting::AnvilResult,
    entities::{self, Entity},
    guard, require_interface, s,
};

#[derive(Clone, Copy)]
pub struct AnvilRecipes(&'static abi::AnvilRecipesV1);

pub fn require_recipes() -> Result<AnvilRecipes, InterfaceUnavailable> {
    entities::require()?;
    // SAFETY: this is the published version-one table.
    unsafe { require_interface(abi::ANVIL_RECIPES, 1) }.map(AnvilRecipes)
}

pub trait AnvilRecipe {
    /// Compute an output without side effects. None lets the next rule or vanilla run.
    /// The output must be one item and the base must be consumed in full.
    fn preview(base: &[u8], addition: &[u8], name: Option<&str>) -> Option<AnvilResult>;

    /// Observe a completed two-input operation, including vanilla combinations.
    /// The menu is locked. Do not access the player's inventory from this callback.
    fn taken(_player: Entity<'_>, _base: &[u8], _addition: &[u8], _output: &[u8]) {}
}

impl AnvilRecipes {
    pub fn register<T: AnvilRecipe>(self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        unsafe extern "C" fn preview<T: AnvilRecipe>(
            base: abi::Str,
            addition: abi::Str,
            rename: bool,
            name: abi::Str,
            ctx: *mut std::ffi::c_void,
            emit: abi::AnvilCommitFn,
        ) {
            guard("anvil preview", (), || {
                // SAFETY: the host lends both stacks and the validated name for this call.
                let (base, addition, name) =
                    unsafe { (base.bytes(), addition.bytes(), name.str()) };
                if let Some(recipe) = T::preview(base, addition, rename.then_some(name)) {
                    // SAFETY: the host copies the stack before returning.
                    unsafe {
                        emit(
                            ctx,
                            abi::Str::new(&recipe.result),
                            recipe.levels,
                            recipe.base_count,
                            recipe.addition_count,
                        );
                    }
                }
            });
        }
        unsafe extern "C" fn taken<T: AnvilRecipe>(
            player: abi::EntityRef,
            base: abi::Str,
            addition: abi::Str,
            output: abi::Str,
        ) {
            guard("anvil result taken", (), || {
                if let Some(player) = Entity::borrowed(player) {
                    // SAFETY: the host lends the player and three stacks for this call.
                    unsafe { T::taken(player, base.bytes(), addition.bytes(), output.bytes()) }
                }
            });
        }
        // SAFETY: both trampolines live for the process and the registry is borrowed.
        RegistrationError::from_code(unsafe {
            (self.0.register)(reg.reg, preview::<T>, taken::<T>)
        })
    }
}

pub struct AnvilRules(&'static abi::AnvilRulesV1);

pub fn require() -> Result<AnvilRules, InterfaceUnavailable> {
    // SAFETY: this is the published version-one table.
    unsafe { require_interface(abi::ANVIL_RULES, 1) }.map(AnvilRules)
}

impl AnvilRules {
    /// Add a replacement repair ingredient. The first recognized ingredient replaces vanilla's
    /// material choices. None disables material repairs and takes precedence over ingredients.
    pub fn repair_material(
        &self,
        reg: &mut Registry<'_>,
        item: &str,
        material: Option<&str>,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registrar and IDs are borrowed for the call.
        RegistrationError::from_code(unsafe {
            (self.0.repair_material)(reg.reg, s(item), s(material.unwrap_or_default()))
        })
    }

    /// Direct modded ingredients cannot be resolved in an item prototype while the
    /// mod is still staging its other items. Register those by logical identity;
    /// known vanilla ingredients and real tag selectors can stay on the prototype.
    pub fn defer_mod_material(
        &self,
        reg: &mut Registry<'_>,
        item: &str,
        material: &str,
    ) -> Result<bool, RegistrationError> {
        if material.starts_with('#') || material.starts_with("minecraft:") {
            return Ok(false);
        }
        self.repair_material(reg, item, Some(material))?;
        Ok(true)
    }

    /// Suppress anvil block wear when the right input belongs to this item tag.
    /// None applies to empty right inputs.
    pub fn prevent_wear(
        &self,
        reg: &mut Registry<'_>,
        right_item_tag: Option<&str>,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registrar and ID are borrowed for the call.
        RegistrationError::from_code(unsafe {
            (self.0.prevent_wear)(reg.reg, s(right_item_tag.unwrap_or_default()))
        })
    }
}
