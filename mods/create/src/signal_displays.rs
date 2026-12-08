//! Add-on train signal display registration and release refresh semantics.
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{LazyLock, Mutex},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::World,
    services::{self, create_signal_displays as api, create_tracks::SignalAspect},
};

#[derive(Clone, Copy)]
pub(crate) struct Receiver {
    block: &'static str,
    source: &'static str,
    label: &'static str,
    receive: api::Receive,
}

static RECEIVERS: LazyLock<Mutex<Vec<Receiver>>> = LazyLock::new(|| Mutex::new(Vec::new()));
static TABLE: api::Table = api::Table {
    size: std::mem::size_of::<api::Table>(),
    register,
};

pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: TABLE is immutable and lives for the process.
    unsafe { host.publish(registry, api::NAME, api::VERSION, (&raw const TABLE).cast()) }
}

unsafe extern "C" fn register(
    reg: abi::Reg,
    block: abi::Str,
    source: abi::Str,
    label: abi::Str,
    receive: api::Receive,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if reg.is_null() {
            return abi::code::INVALID_DEFINITION;
        }
        // SAFETY: registration strings are borrowed for the duration of this call.
        let (block, source, label) = unsafe { (block.str(), source.str(), label.str()) };
        if !crate::display_link::valid_resource_id(block)
            || !crate::display_link::valid_resource_id(source)
            || block.split_once(':').map(|p| p.0) != source.split_once(':').map(|p| p.0)
            || label.is_empty()
            || label.len() > 128
            || label.chars().any(char::is_control)
        {
            return abi::code::INVALID_DEFINITION;
        }
        let mut entries = RECEIVERS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if entries.len() >= 64 {
            return abi::code::INVALID_DEFINITION;
        }
        if entries
            .iter()
            .any(|e| e.block == block || e.source == source)
        {
            return abi::code::DUPLICATE_ID;
        }
        entries.push(Receiver {
            block: Box::leak(block.to_owned().into_boxed_str()),
            source: Box::leak(source.to_owned().into_boxed_str()),
            label: Box::leak(label.to_owned().into_boxed_str()),
            receive,
        });
        abi::code::OK
    }))
    .unwrap_or(abi::code::PANICKED)
}

pub(crate) fn enabled() -> bool {
    !RECEIVERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .is_empty()
}

pub(crate) fn sources() -> Vec<(&'static str, i32, &'static str)> {
    RECEIVERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .map(|e| (e.source, 0, e.label))
        .collect()
}

pub(crate) fn source(id: &str) -> bool {
    RECEIVERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .any(|e| e.source == id)
}

pub(crate) fn target(world: World<'_>, pos: Pos) -> Option<Receiver> {
    let entries = RECEIVERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if entries.is_empty() {
        return None;
    }
    let desc = crate::CONTENT
        .get()?
        .describe_state(crate::belt_tunnel::read(world, pos))?;
    let block = desc.split('[').next()?;
    entries.iter().find(|e| e.block == block).copied()
}

pub(crate) const fn name(aspect: SignalAspect) -> &'static str {
    match aspect {
        SignalAspect::Invalid => "INVALID",
        SignalAspect::Red => "RED",
        SignalAspect::Yellow => "YELLOW",
        SignalAspect::Green => "GREEN",
    }
}

pub(crate) fn parse(text: &str) -> SignalAspect {
    parse_exact(text).unwrap_or(SignalAspect::Invalid)
}

pub(crate) fn parse_exact(text: &str) -> Option<SignalAspect> {
    match text {
        "RED" => Some(SignalAspect::Red),
        "YELLOW" => Some(SignalAspect::Yellow),
        "GREEN" => Some(SignalAspect::Green),
        "INVALID" => Some(SignalAspect::Invalid),
        _ => None,
    }
}

impl Receiver {
    #[allow(
        clippy::too_many_arguments,
        reason = "Mirrors the synchronous refresh context"
    )]
    pub(crate) fn refresh(
        self,
        world: World<'_>,
        source: Pos,
        target: Pos,
        tick: u64,
        aspect: SignalAspect,
        direct: bool,
        line: i32,
    ) {
        if !(0..2).contains(&line) {
            return;
        }
        let context = api::Context {
            size: std::mem::size_of::<api::Context>(),
            world: world.as_raw(),
            source,
            target,
            tick,
            lifetime: if direct { 43 } else { 103 },
            aspect: aspect as u8,
            direct,
            distant: line != 0,
        };
        // SAFETY: the context and borrowed world remain live until the callback returns.
        let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
            (self.receive)(&raw const context)
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signal_names_are_exact_release_enum_names() {
        for aspect in [
            SignalAspect::Invalid,
            SignalAspect::Red,
            SignalAspect::Yellow,
            SignalAspect::Green,
        ] {
            assert_eq!(parse(name(aspect)), aspect);
        }
        assert_eq!(parse("red"), SignalAspect::Invalid);
        assert_eq!(parse("RED "), SignalAspect::Invalid);
        assert_eq!(parse_exact("INVALID"), Some(SignalAspect::Invalid));
        assert_eq!(parse_exact("red"), None);
        assert_eq!(parse_exact("RED "), None);
    }
}
