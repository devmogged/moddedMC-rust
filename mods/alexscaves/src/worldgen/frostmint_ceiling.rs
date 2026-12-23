//! Frostmint ceiling crystallization above Purple Soda, Alex's Caves 2.0.2.
use moddedmc_api::{
    Pos,
    worldgen_configured_features::{Context, Region},
};

use super::{roll, shift};
use crate::frostmint;

pub(super) const ID: &str = "alexscaves:ceiling_frostmint";

struct States {
    air: [u32; 3],
    ceiling: [u32; 4],
    candy: [u32; 2],
    frost: [u32; 2],
}

impl States {
    fn resolve() -> Option<Self> {
        let content = crate::CONTENT.get()?;
        let state = |id| content.state(id);
        Some(Self {
            air: [
                state("minecraft:air")?,
                state("minecraft:cave_air")?,
                state("minecraft:void_air")?,
            ],
            ceiling: [
                state("alexscaves:cake_layer[axis=x]")?,
                state("alexscaves:cake_layer[axis=y]")?,
                state("alexscaves:cake_layer[axis=z]")?,
                state("alexscaves:block_of_chocolate")?,
            ],
            candy: [
                state("alexscaves:rock_candy_cyan")?,
                state("alexscaves:rock_candy_white")?,
            ],
            frost: [
                state("alexscaves:frostmint[type=double,waterlogged=false]")?,
                state("alexscaves:frostmint[type=top,waterlogged=false]")?,
            ],
        })
    }
}

pub(super) fn place(region: &mut Region<'_>, context: Context<'_>) -> bool {
    let Some(states) = States::resolve() else {
        return false;
    };
    // The release searches the full vertical column below the selected
    // underside; a dry column does not consume any cluster random draws.
    let mut pos = context.origin;
    while pos.y > context.bottom_y && !region.read(pos).is_some_and(frostmint::is_soda) {
        pos = shift(pos, -1);
    }
    if pos.y <= context.bottom_y {
        return false;
    }
    let mut center = context.origin;
    loop {
        // Java refuses the top three layers. The region exposes valid height
        // through read admission rather than separately exposing the roof Y.
        if region.read(shift(center, 3)).is_none() {
            return false;
        }
        if !region
            .read(center)
            .is_some_and(|state| states.air.contains(&state))
        {
            break;
        }
        center = shift(center, 1);
    }

    for _ in 0..3 {
        crystallize(region, center, &states);
    }
    let mut tendril = 0;
    // Java reevaluates nextInt(5) at every iteration, including termination.
    while tendril < roll(region, 5) {
        let mut tip = Pos {
            x: center.x + roll(region, 2) - 1,
            y: center.y + 2,
            z: center.z + roll(region, 2) - 1,
        };
        let length = 2 + roll(region, 4);
        for step in 0..=length {
            tip = shift(tip, -1);
            if let Some(previous) = region.read(tip)
                && !frostmint::is_mint(previous)
            {
                let top = step == length && roll(region, 2) != 0;
                region.replace(tip, previous, states.frost[usize::from(top)]);
            }
        }
        tendril += 1;
    }
    true
}

fn crystallize(region: &mut Region<'_>, center: Pos, states: &States) {
    let [rx, ry, rz] = [
        1 + roll(region, 2),
        1 + roll(region, 2),
        1 + roll(region, 2),
    ];
    let radius = (rx + ry + rz) as f32 * 0.333 + 0.5;
    let radius_squared = f64::from(radius * radius);
    // The release's betweenClosed iterator visits X first, then Y, then Z.
    for z in -rz..=rz {
        for y in -ry..=ry {
            for x in -rx..=rx {
                let distance = f64::from(x * x + y * y + z * z);
                if distance > radius_squared || region.next_float() >= 0.75 {
                    continue;
                }
                let pos = Pos {
                    x: center.x + x,
                    y: center.y + y,
                    z: center.z + z,
                };
                if let Some(previous) = region.read(pos)
                    && states.ceiling.contains(&previous)
                {
                    let rim = distance > radius_squared / 2.;
                    region.replace(pos, previous, states.candy[usize::from(rim)]);
                }
            }
        }
    }
}
