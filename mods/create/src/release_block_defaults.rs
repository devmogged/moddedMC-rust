//! Generated from released block state registration by scripts/port_blocks.py. Do not edit.

pub(crate) const DEPOT_WATERLOGGED: bool = false;

pub(crate) const BELT_PART: [&str; 4] = ["start", "middle", "end", "pulley"];
pub(crate) const BELT_SLOPE: [&str; 5] =
    ["horizontal", "upward", "downward", "vertical", "sideways"];

pub(crate) const DEPOT_NATIVE_VARIANTS: [([bool; 1], &str); 2] = [
    ([DEPOT_WATERLOGGED], "waterlogged=false"),
    ([!DEPOT_WATERLOGGED], "waterlogged=true"),
];
