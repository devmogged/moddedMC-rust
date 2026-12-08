//! Powered wheel polishing, using Create's live recipe index.
use moddedmc_api::{
    InterfaceUnavailable, abi,
    effects::{self, Effects, ParticleOption, SOUND_PLAYERS},
    interaction::{BlockUseResult, UseBlock},
    services,
};
use std::sync::OnceLock;

// Matches Create's independently versioned addon_polishing table.
#[repr(C)]
struct Table {
    size: usize,
    result: unsafe extern "C" fn(abi::Str, abi::Sink) -> bool,
}

static RECIPES: OnceLock<&'static Table> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();

pub fn require() -> Result<(), InterfaceUnavailable> {
    // SAFETY: exact immutable create:polishing_recipe v1 table.
    let _ = RECIPES.set(unsafe { services::require("create:polishing_recipe", 1)? });
    let effects = effects::require()?;
    effects.require_particle_options()?;
    let _ = EFFECTS.set(effects);
    Ok(())
}

unsafe extern "C" fn receive(ctx: *mut std::ffi::c_void, _: u64, bytes: abi::Str) {
    // SAFETY: caller owns the Vec and the service lends bytes only for this call.
    unsafe { (*ctx.cast::<Vec<u8>>()).extend_from_slice(bytes.bytes()) };
}

pub(crate) fn recipe_result(input: &[u8]) -> Option<Vec<u8>> {
    let table = RECIPES.get()?;
    let mut output = Vec::<u8>::new();
    let sink = abi::Sink {
        ctx: (&raw mut output).cast(),
        put: receive,
    };
    // SAFETY: input and sink stay live for this synchronous call.
    if !unsafe { (table.result)(abi::Str::new(input), sink) } || output.is_empty() {
        return None;
    }
    Some(output)
}

pub fn polish(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(player) = ctx.player else {
        return BlockUseResult::Pass;
    };
    let Some(input) = ctx.stack.read() else {
        return BlockUseResult::Pass;
    };
    let Some(id) = fastnbt::from_bytes::<std::collections::HashMap<String, fastnbt::Value>>(&input)
        .ok()
        .and_then(|mut nbt| match nbt.remove("id") {
            Some(fastnbt::Value::String(id)) => Some(id),
            _ => None,
        })
    else {
        return BlockUseResult::Pass;
    };
    let Some(output) = recipe_result(&input) else {
        return BlockUseResult::Pass;
    };
    if !player.player_item_ready(&id, 0) {
        return BlockUseResult::Pass;
    }
    // A single held item is replaced in place. For a stack, give the result
    // first and debit exactly one only on success, as for Create's item drain.
    if ctx.stack.count() == 1 {
        if !ctx.stack.write(&output) {
            return BlockUseResult::Fail;
        }
    } else if ctx.give(&output) {
        ctx.stack.shrink(1);
    } else {
        return BlockUseResult::Fail;
    }
    player.player_item_ready(&id, 10);
    if let Some(mobs) = crate::content::MOBS.get() {
        mobs.fire_criterion_trigger(player, crate::content::GRIND_TO_POLISH, "{}");
    }
    if let Some(effects) = EFFECTS.get() {
        let center = [ctx.position.x, ctx.position.y, ctx.position.z].map(|v| f64::from(v) + 0.5);
        effects.play_sound(
            ctx.world,
            center,
            "create:sanding_short",
            SOUND_PLAYERS,
            1.,
            1.,
        );
        // The SDK represents item particles by registered ID, not all stack components.
        effects.particles_with_options(
            ctx.world,
            "minecraft:item",
            center,
            [0.; 3],
            0.125,
            20,
            ParticleOption::Item(&id),
            None,
        );
    }
    BlockUseResult::Success
}
