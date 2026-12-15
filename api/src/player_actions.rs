//! Server-defined, rebindable client key actions.
use std::{
    collections::HashMap,
    sync::{OnceLock, RwLock},
};

use crate::{
    InterfacePrefix, InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{self, World},
    entities::{self, Entity},
    guard,
};

pub use abi::{ACTION_HELD, ACTION_PRESSED, ACTION_RELEASED};
pub const MOUNTED_ATTACK: &str = "moddedmc:mounted_attack";
pub const MOUNTED_USE: &str = "moddedmc:mounted_use";
pub const MOUNTED_INVENTORY: &str = "moddedmc:mounted_inventory";
pub const DOUBLE_TAP_FORWARD: &str = "moddedmc:double_tap/forward";
pub const DOUBLE_TAP_BACK: &str = "moddedmc:double_tap/back";
pub const DOUBLE_TAP_LEFT: &str = "moddedmc:double_tap/left";
pub const DOUBLE_TAP_RIGHT: &str = "moddedmc:double_tap/right";
pub type Action = fn(World<'_>, Entity<'_>, &str, u8);
static CALLBACKS: OnceLock<RwLock<HashMap<String, Action>>> = OnceLock::new();
pub type TargetAction = fn(World<'_>, Entity<'_>, Entity<'_>, &str, u8);
static TARGET_CALLBACKS: OnceLock<RwLock<HashMap<String, TargetAction>>> = OnceLock::new();
pub type MountedPointer = fn(World<'_>, Entity<'_>, &str, [f32; 2], i8);
static POINTER_CALLBACKS: OnceLock<RwLock<HashMap<String, MountedPointer>>> = OnceLock::new();
pub type InventoryHover =
    fn(World<'_>, Entity<'_>, &str, Option<crate::inventory_menu::MenuKind>, u64, u32, &[u8]);
static HOVER_CALLBACKS: OnceLock<RwLock<HashMap<String, InventoryHover>>> = OnceLock::new();

fn insert<T: Copy>(table: &OnceLock<RwLock<HashMap<String, T>>>, id: &str, callback: T) {
    table
        .get_or_init(|| RwLock::new(HashMap::new()))
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id.to_owned(), callback);
}

fn lookup<T: Copy>(table: &OnceLock<RwLock<HashMap<String, T>>>, id: &str) -> Option<T> {
    table
        .get()?
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(id)
        .copied()
}

#[derive(Clone, Copy)]
pub struct PlayerActions(InterfacePrefix<abi::PlayerActionsV1>);

pub fn require() -> Result<PlayerActions, InterfaceUnavailable> {
    content::require()?;
    entities::require()?;
    // SAFETY: this is the published table layout.
    unsafe {
        InterfacePrefix::require(
            abi::PLAYER_ACTIONS,
            1,
            std::mem::offset_of!(abi::PlayerActionsV1, subscribe),
        )
    }
    .map(PlayerActions)
}

impl PlayerActions {
    /// Add a binding with a server-validated current inventory slot.
    #[allow(clippy::too_many_arguments)]
    pub fn add_hover(
        self,
        reg: &mut Registry<'_>,
        id: &str,
        translation: &str,
        key: &str,
        phases: u8,
        action: Action,
        hover: InventoryHover,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the v2 table is an append-only extension of v1.
        let api = unsafe {
            InterfacePrefix::<abi::PlayerActionsV2>::require(
                abi::PLAYER_ACTIONS,
                2,
                size_of::<abi::PlayerActionsV2>(),
            )
        }
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        // SAFETY: the table and all call arguments are valid for this call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api.ptr).add_hover).read())(
                reg.reg,
                id.into(),
                translation.into(),
                key.into(),
                phases,
                dispatch,
                dispatch_hover,
            )
        })?;
        insert(&CALLBACKS, id, action);
        insert(&HOVER_CALLBACKS, id, hover);
        Ok(())
    }
    /// A mounted-view lease for this action may capture mouse movement and wheel input.
    #[allow(clippy::too_many_arguments)]
    pub fn add_mounted_pointer(
        self,
        reg: &mut Registry<'_>,
        id: &str,
        translation: &str,
        key: &str,
        phases: u8,
        action: Action,
        pointer: MountedPointer,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::PlayerActionsV1,
            add_mounted_pointer
        )) else {
            return self.add(reg, id, translation, key, phases, action);
        };
        // SAFETY: the size check includes the appended field and the arguments are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).add_mounted_pointer).read())(
                reg.reg,
                id.into(),
                translation.into(),
                key.into(),
                phases,
                dispatch,
                dispatch_pointer,
            )
        })?;
        insert(&CALLBACKS, id, action);
        insert(&POINTER_CALLBACKS, id, pointer);
        Ok(())
    }

    pub fn require_target(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::PlayerActionsV1, add_target))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:player_actions.add_target",
                version: 1,
            })
    }

    pub fn add_target(
        self,
        reg: &mut Registry<'_>,
        id: &str,
        translation: &str,
        key: &str,
        phases: u8,
        callback: TargetAction,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::PlayerActionsV1, add_target))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        // SAFETY: the checked extension includes add_target; all arguments are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).add_target).read())(
                reg.reg,
                id.into(),
                translation.into(),
                key.into(),
                phases,
                dispatch_target,
            )
        })?;
        insert(&TARGET_CALLBACKS, id, callback);
        Ok(())
    }

    pub fn add(
        self,
        reg: &mut Registry<'_>,
        id: &str,
        translation: &str,
        key: &str,
        phases: u8,
        callback: Action,
    ) -> Result<(), RegistrationError> {
        // SAFETY: all strings and registration are borrowed for this call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).add).read())(
                reg.reg,
                id.into(),
                translation.into(),
                key.into(),
                phases,
                dispatch,
            )
        })?;
        insert(&CALLBACKS, id, callback);
        Ok(())
    }

    pub fn require_mounted(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::PlayerActionsV1, subscribe))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:player_actions.subscribe",
                version: 1,
            })
    }

    pub fn subscribe(
        self,
        reg: &mut Registry<'_>,
        id: &str,
        phases: u8,
        callback: Action,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::PlayerActionsV1, subscribe))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        // SAFETY: the checked extension includes subscribe, and id is borrowed for this call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).subscribe).read())(reg.reg, id.into(), phases, dispatch)
        })?;
        insert(&CALLBACKS, id, callback);
        Ok(())
    }
}

unsafe extern "C" fn dispatch_hover(
    world: abi::WorldRef,
    player: abi::EntityRef,
    id: abi::Str,
    kind: u64,
    inventory: u64,
    slot: u32,
    stack: abi::Str,
) {
    guard("inventory hover", (), || {
        // SAFETY: the host borrows the action identifier for this callback.
        let id = unsafe { id.str() };
        if let (Some(world), Some(player), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(player),
            lookup(&HOVER_CALLBACKS, id),
        ) {
            callback(
                world,
                player,
                id,
                (kind != 0).then_some(crate::inventory_menu::MenuKind(kind)),
                inventory,
                slot,
                // SAFETY: the host borrows the stack bytes for this callback.
                unsafe { stack.bytes() },
            );
        }
    });
}

unsafe extern "C" fn dispatch_pointer(
    world: abi::WorldRef,
    player: abi::EntityRef,
    id: abi::Str,
    x: f32,
    y: f32,
    wheel: i8,
) {
    guard("mounted pointer", (), || {
        // SAFETY: the action ID is borrowed for the callback.
        let id = unsafe { id.str() };
        if let (Some(world), Some(player), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(player),
            lookup(&POINTER_CALLBACKS, id),
        ) {
            callback(world, player, id, [x, y], wheel);
        }
    });
}

unsafe extern "C" fn dispatch_target(
    world: abi::WorldRef,
    player: abi::EntityRef,
    target: abi::EntityRef,
    id: abi::Str,
    phase: u8,
) {
    guard("target action", (), || {
        // SAFETY: the host borrows the registered id for the callback.
        let id = unsafe { id.str() };
        if let (Some(world), Some(player), Some(target), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(player),
            Entity::borrowed(target),
            lookup(&TARGET_CALLBACKS, id),
        ) {
            callback(world, player, target, id, phase);
        }
    });
}

unsafe extern "C" fn dispatch(
    world: abi::WorldRef,
    player: abi::EntityRef,
    id: abi::Str,
    phase: u8,
) {
    guard("player action", (), || {
        // SAFETY: the host borrows the registered id for the callback.
        let id = unsafe { id.str() };
        if let (Some(world), Some(player), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(player),
            lookup(&CALLBACKS, id),
        ) {
            callback(world, player, id, phase);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first_handler(_: World<'_>, _: Entity<'_>, _: &str, _: u8) {}
    fn second_handler(_: World<'_>, _: Entity<'_>, _: &str, _: u8) {}

    #[test]
    fn distinct_function_pointers_dispatch_independently_by_action_id() {
        let table: OnceLock<RwLock<HashMap<String, Action>>> = OnceLock::new();
        insert(&table, "quark:back", first_handler);
        insert(&table, "quark:auto_walk", second_handler);

        assert!(lookup(&table, "quark:back").is_some());
        assert!(lookup(&table, "quark:auto_walk").is_some());
        assert!(lookup(&table, "quark:missing").is_none());
    }
}
