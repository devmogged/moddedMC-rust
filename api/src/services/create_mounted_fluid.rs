//! Tick independently loaded actors against a contraption's combined fluid storage.
use std::{
    ffi::c_void,
    marker::PhantomData,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

use crate::{InterfaceUnavailable, abi, content::World, services};

pub const NAME: &str = "create:mounted_fluid_actors";
pub const VERSION: u32 = 1;

pub type Fill = unsafe extern "C" fn(*mut c_void, abi::Str, u32, bool) -> u32;

#[repr(C)]
pub struct Input {
    pub world: abi::WorldRef,
    pub center: [f64; 3],
    pub storage: *mut c_void,
    pub fill: Fill,
}

pub type TickCallback = unsafe extern "C" fn(*const Input);

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare: unsafe extern "C" fn(abi::Str, TickCallback) -> bool,
}

pub struct Storage<'a> {
    context: *mut c_void,
    fill: Fill,
    borrow: PhantomData<&'a mut ()>,
}

impl Storage<'_> {
    /// Fill plain fluid in mB. Simulation never changes the captured body.
    /// Returns the amount actually accepted, at most the offered amount.
    pub fn fill(&mut self, id: &str, amount: u32, simulate: bool) -> u32 {
        if amount == 0 || amount > i32::MAX as u32 || id.len() > 256 {
            return 0;
        }
        // SAFETY: the provider lends this storage exclusively for the current tick.
        unsafe { (self.fill)(self.context, abi::Str::from(id), amount, simulate) }.min(amount)
    }
}

pub type Tick = fn(World<'_>, [f64; 3], &mut Storage<'_>);
static TICK: OnceLock<Tick> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct Actors(&'static Table);

pub fn require() -> Result<Actors, InterfaceUnavailable> {
    // SAFETY: this is the immutable process-lifetime v1 table.
    unsafe { services::require(NAME, VERSION) }.map(Actors)
}

impl Actors {
    /// Declare an actor before worlds load. One tick dispatcher per add-on.
    /// The callback may use its own world APIs, but must not reenter Create
    /// except through the borrowed Storage. Never retain any borrowed handle.
    pub fn declare(self, block: &str, tick: Tick) -> bool {
        if !std::ptr::fn_addr_eq(*TICK.get_or_init(|| tick), tick) {
            return false;
        }
        // SAFETY: registration lends the block ID synchronously.
        unsafe { (self.0.declare)(abi::Str::from(block), dispatch) }
    }
}

unsafe extern "C" fn dispatch(input: *const Input) {
    // SAFETY: the provider lends input and storage for this synchronous callback.
    let (Some(input), Some(tick)) = (unsafe { input.as_ref() }, TICK.get()) else {
        return;
    };
    if input.storage.is_null() || !input.center.iter().all(|v| v.is_finite()) {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the provider lends the current world and exclusive storage.
        unsafe {
            services::with_borrowed_world(input.world, |world| {
                let mut storage = Storage {
                    context: input.storage,
                    fill: input.fill,
                    borrow: PhantomData,
                };
                tick(world, input.center, &mut storage);
            })
        };
    }));
}
