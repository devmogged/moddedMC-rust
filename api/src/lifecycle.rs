//! Server shutdown, player join and configuration reload hooks.

use std::sync::OnceLock;

use crate::{
    InterfacePrefix, InterfaceUnavailable, Player, RegistrationError, Registry, abi,
    content::{self, World},
    guard, s,
};

#[derive(Clone, Copy)]
pub struct Lifecycle(InterfacePrefix<abi::LifecycleV1>);

pub fn require() -> Result<Lifecycle, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:lifecycle v1.
    unsafe {
        InterfacePrefix::require(
            abi::LIFECYCLE,
            1,
            std::mem::offset_of!(abi::LifecycleV1, on_player_join),
        )
    }
    .map(Lifecycle)
}

static STOP: OnceLock<fn()> = OnceLock::new();
static STARTED: OnceLock<fn()> = OnceLock::new();
static CONFIG_RELOAD: OnceLock<fn() -> bool> = OnceLock::new();

unsafe extern "C" fn reloading_config() -> bool {
    CONFIG_RELOAD
        .get()
        .is_some_and(|callback| guard("config reload", false, callback))
}
type Join = fn(World<'_>, Player<'_>, [u8; 16]);
static JOIN: OnceLock<Join> = OnceLock::new();

unsafe extern "C" fn joining(world: abi::WorldRef, player: abi::PlayerRef, uuid: *const [u8; 16]) {
    guard("player join", (), || {
        // SAFETY: the host lends the UUID for the duration of this call.
        let Some(uuid) = (unsafe { uuid.as_ref() }) else {
            return;
        };
        if let (Some(world), Some(player), Some(callback)) =
            (World::borrowed(world), Player::new(player), JOIN.get())
        {
            callback(world, player, *uuid);
        }
    });
}

unsafe extern "C" fn stopping() {
    if let Some(callback) = STOP.get() {
        guard("server stopping", (), callback);
    }
}

unsafe extern "C" fn started() {
    if let Some(callback) = STARTED.get() {
        guard("server started", (), callback);
    }
}

impl Lifecycle {
    pub fn on_started(
        self,
        registry: &mut Registry<'_>,
        callback: fn(),
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::LifecycleV1, on_started))
            .ok_or(RegistrationError::InvalidDefinition)?;
        STARTED
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the field is present, registration is live and the mod stays loaded.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).on_started).read())(registry.reg, started)
        })
    }

    /// Require the configuration reload extension at startup.
    pub fn require_config_reload(self) -> Result<Self, InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::LifecycleV1, on_config_reload))
            .ok_or(InterfaceUnavailable {
                name: abi::LIFECYCLE,
                version: 1,
            })?;
        Ok(self)
    }

    /// Register one callback per mod. Validate a complete candidate before publishing it;
    /// return false to report a rejected reload. Other mod callbacks may run concurrently.
    pub fn on_config_reload(
        self,
        registry: &mut Registry<'_>,
        callback: fn() -> bool,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::LifecycleV1, on_config_reload))
            .ok_or(RegistrationError::InvalidDefinition)?;
        CONFIG_RELOAD
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the field is present, registration is live and the mod stays loaded.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).on_config_reload).read())(registry.reg, reloading_config)
        })
    }

    /// Require the player join extension and initialize borrowed content worlds.
    pub fn require_player_join(self) -> Result<Self, InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::LifecycleV1, on_player_join))
            .ok_or(InterfaceUnavailable {
                name: abi::LIFECYCLE,
                version: 1,
            })?;
        content::require()?;
        Ok(self)
    }

    /// Require the styled component extension at startup.
    pub fn require_components(self) -> Result<Self, InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::LifecycleV1, send_component))
            .ok_or(InterfaceUnavailable {
                name: abi::LIFECYCLE,
                version: 1,
            })?;
        Ok(self)
    }

    /// Register one callback per mod, invoked once after each successful login.
    pub fn on_player_join(
        self,
        registry: &mut Registry<'_>,
        callback: Join,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::LifecycleV1, on_player_join))
            .ok_or(RegistrationError::InvalidDefinition)?;
        JOIN.set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the field is present, registration is live, and the mod stays loaded.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).on_player_join).read())(registry.reg, joining)
        })
    }

    /// Send a JSON text component to a borrowed player. False if unsupported or invalid.
    pub fn send_component(self, player: Player<'_>, component: &str, action_bar: bool) -> bool {
        let Some(table) = self
            .0
            .upto(std::mem::offset_of!(abi::LifecycleV1, send_component))
        else {
            return false;
        };
        // SAFETY: the field is present and the player and string are borrowed for this call.
        unsafe {
            ((&raw const (*table).send_component).read())(player.raw, s(component), action_bar)
        }
    }

    /// Register one callback per mod. The host waits for it before saving the worlds.
    pub fn on_stopping(
        self,
        registry: &mut Registry<'_>,
        callback: fn(),
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::LifecycleV1, on_stopping))
            .ok_or(RegistrationError::InvalidDefinition)?;
        STOP.set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the registration is live and the module stays loaded.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).on_stopping).read())(registry.reg, stopping)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_reload_requires_complete_callback_field() {
        let reload_size = std::mem::offset_of!(abi::LifecycleV1, on_started);
        for size in [
            std::mem::offset_of!(abi::LifecycleV1, on_config_reload),
            reload_size - 1,
        ] {
            let lifecycle = Lifecycle(InterfacePrefix {
                ptr: std::ptr::null(),
                size,
            });
            assert!(lifecycle.require_components().is_ok());
            assert!(lifecycle.require_config_reload().is_err());
        }
        let lifecycle = Lifecycle(InterfacePrefix {
            ptr: std::ptr::null(),
            size: reload_size,
        });
        assert!(lifecycle.require_config_reload().is_ok());
        assert!(lifecycle.0.upto(reload_size).is_none());
    }
}
