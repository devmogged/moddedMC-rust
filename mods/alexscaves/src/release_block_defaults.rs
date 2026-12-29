//! Generated from released block state registration by scripts/port_blocks.py. Do not edit.

pub(crate) const ABYSSAL_ALTAR_ACTIVE: bool = false;
pub(crate) const ABYSSAL_ALTAR_WATERLOGGED: bool = false;
pub(crate) const GOBTHUMPER_WATERLOGGED: bool = false;
pub(crate) const NUCLEAR_SIREN_POWERED: bool = false;
pub(crate) const NUCLEAR_SIREN_WATERLOGGED: bool = false;

pub(crate) const CONFECTION_OVEN_COOKSTATE: std::ops::RangeInclusive<u8> = 0..=2;

pub(crate) const ABYSSAL_ALTAR_NATIVE_VARIANTS: [([bool; 2], &str); 4] = [
    (
        [ABYSSAL_ALTAR_ACTIVE, ABYSSAL_ALTAR_WATERLOGGED],
        "active=false,waterlogged=false",
    ),
    (
        [ABYSSAL_ALTAR_ACTIVE, !ABYSSAL_ALTAR_WATERLOGGED],
        "active=false,waterlogged=true",
    ),
    (
        [!ABYSSAL_ALTAR_ACTIVE, ABYSSAL_ALTAR_WATERLOGGED],
        "active=true,waterlogged=false",
    ),
    (
        [!ABYSSAL_ALTAR_ACTIVE, !ABYSSAL_ALTAR_WATERLOGGED],
        "active=true,waterlogged=true",
    ),
];

pub(crate) fn abyssal_altar_native_selector(values: [bool; 2]) -> &'static str {
    let index = (usize::from(values[0] != ABYSSAL_ALTAR_ACTIVE) << 1)
        | usize::from(values[1] != ABYSSAL_ALTAR_WATERLOGGED);
    ABYSSAL_ALTAR_NATIVE_VARIANTS[index].1
}

pub(crate) const GOBTHUMPER_NATIVE_VARIANTS: [([bool; 1], &str); 2] = [
    ([GOBTHUMPER_WATERLOGGED], "waterlogged=false"),
    ([!GOBTHUMPER_WATERLOGGED], "waterlogged=true"),
];

pub(crate) fn gobthumper_native_selector(values: [bool; 1]) -> &'static str {
    let index = usize::from(values[0] != GOBTHUMPER_WATERLOGGED);
    GOBTHUMPER_NATIVE_VARIANTS[index].1
}

pub(crate) const NUCLEAR_SIREN_NATIVE_VARIANTS: [([bool; 2], &str); 4] = [
    (
        [NUCLEAR_SIREN_POWERED, NUCLEAR_SIREN_WATERLOGGED],
        "powered=false,waterlogged=false",
    ),
    (
        [NUCLEAR_SIREN_POWERED, !NUCLEAR_SIREN_WATERLOGGED],
        "powered=false,waterlogged=true",
    ),
    (
        [!NUCLEAR_SIREN_POWERED, NUCLEAR_SIREN_WATERLOGGED],
        "powered=true,waterlogged=false",
    ),
    (
        [!NUCLEAR_SIREN_POWERED, !NUCLEAR_SIREN_WATERLOGGED],
        "powered=true,waterlogged=true",
    ),
];

pub(crate) fn nuclear_siren_native_selector(values: [bool; 2]) -> &'static str {
    let index = (usize::from(values[0] != NUCLEAR_SIREN_POWERED) << 1)
        | usize::from(values[1] != NUCLEAR_SIREN_WATERLOGGED);
    NUCLEAR_SIREN_NATIVE_VARIANTS[index].1
}

pub(crate) const CONFECTION_OVEN_COOKSTATE_NATIVE_PROPERTIES: [&str; 3] =
    ["cookstate=0", "cookstate=1", "cookstate=2"];
