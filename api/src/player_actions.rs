//! Server-defined, rebindable client key actions.
use std::sync::OnceLock;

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
static CALLBACK: OnceLock<Action> = OnceLock::new();
pub type TargetAction = fn(World<'_>, Entity<'_>, Entity<'_>, &str, u8);
static TARGET_CALLBACK: OnceLock<TargetAction> = OnceLock::new();
pub type MountedPointer = fn(World<'_>, Entity<'_>, &str, [f32; 2], i8);
static POINTER_CALLBACK: OnceLock<MountedPointer> = OnceLock::new();
pub type InventoryHover =
    fn(World<'_>, Entity<'_>, &str, Option<crate::inventory_menu::MenuKind>, u64, u32, &[u8]);
static HOVER_CALLBACK: OnceLock<InventoryHover> = OnceLock::new();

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
        if !std::ptr::fn_addr_eq(*CALLBACK.get_or_init(|| action), action)
            || !std::ptr::fn_addr_eq(*HOVER_CALLBACK.get_or_init(|| hover), hover)
        {
            return Err(RegistrationError::InvalidDefinition);
        }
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
        })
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
        if !std::ptr::fn_addr_eq(*CALLBACK.get_or_init(|| action), action)
            || !std::ptr::fn_addr_eq(*POINTER_CALLBACK.get_or_init(|| pointer), pointer)
        {
            return Err(RegistrationError::InvalidDefinition);
        }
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
        })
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
        if !std::ptr::fn_addr_eq(*TARGET_CALLBACK.get_or_init(|| callback), callback) {
            return Err(RegistrationError::InvalidDefinition);
        }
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
        })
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
        let installed = CALLBACK.get_or_init(|| callback);
        if !std::ptr::fn_addr_eq(*installed, callback) {
            return Err(RegistrationError::InvalidDefinition);
        }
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
        })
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
        if !std::ptr::fn_addr_eq(*CALLBACK.get_or_init(|| callback), callback) {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: the checked extension includes subscribe, and id is borrowed for this call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).subscribe).read())(reg.reg, id.into(), phases, dispatch)
        })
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
        if let (Some(world), Some(player), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(player),
            HOVER_CALLBACK.get(),
        ) {
            callback(
                world,
                player,
                // SAFETY: the host borrows the action identifier for this callback.
                unsafe { id.str() },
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
        if let (Some(world), Some(player), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(player),
            POINTER_CALLBACK.get(),
        ) {
            // SAFETY: the action ID is borrowed for the callback.
            callback(world, player, unsafe { id.str() }, [x, y], wheel);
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
        if let (Some(world), Some(player), Some(target), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(player),
            Entity::borrowed(target),
            TARGET_CALLBACK.get(),
        ) {
            // SAFETY: the host borrows the registered id for the callback.
            callback(world, player, target, unsafe { id.str() }, phase);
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
        if let (Some(world), Some(player), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(player),
            CALLBACK.get(),
        ) {
            // SAFETY: the host borrows the registered id for the callback.
            callback(world, player, unsafe { id.str() }, phase);
        }
    });
}
