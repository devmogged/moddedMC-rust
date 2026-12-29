//! Generated from released block state registration by scripts/port_blocks.py. Do not edit.

pub(crate) const DEPOT_WATERLOGGED: bool = false;

pub(crate) const BELT_PART: [&str; 4] = ["start", "middle", "end", "pulley"];
pub(crate) const BELT_SLOPE: [&str; 5] =
    ["horizontal", "upward", "downward", "vertical", "sideways"];

pub(crate) const DEPOT_NATIVE_VARIANTS: [([bool; 1], &str); 2] = [
    ([DEPOT_WATERLOGGED], "waterlogged=false"),
    ([!DEPOT_WATERLOGGED], "waterlogged=true"),
];

pub(crate) const BELT_PART_NATIVE_PROPERTIES: [&str; 4] =
    ["part=start", "part=middle", "part=end", "part=pulley"];

pub(crate) const BELT_SLOPE_NATIVE_PROPERTIES: [&str; 5] = [
    "slope=horizontal",
    "slope=upward",
    "slope=downward",
    "slope=vertical",
    "slope=sideways",
];
