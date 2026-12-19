//! Generated post-match crafting selectors from the pinned release. Do not edit.
use moddedmc_api::crafting::{FinisherKind as K, ReleasedFinisher as F, ReleasedFinishers};

macro_rules! records {
    ([$($row:expr,)*] $(($recipe:literal, $ns:literal, $family:literal, $tag:literal; $($color:literal),+)),* $(,)?) => {
        &[$($row,)* $($(F::new(concat!($recipe, $color, "_", $family), &[$tag], concat!($ns, $color, "_", $family), K::Recolor),)+)*]
    };
}
#[rustfmt::skip]
pub(crate) const RECIPES: &[F] = records!([
    F::new("refinedstorage:1024b_fluid_storage_block_upgrade", &["refinedstorage:64b_fluid_storage_block", "refinedstorage:256b_fluid_storage_block"], "refinedstorage:1024b_fluid_storage_block", K::Storage("refinedstorage:1024b_fluid_storage_part")),
    F::new("refinedstorage:1024b_fluid_storage_disk_upgrade", &["refinedstorage:64b_fluid_storage_disk", "refinedstorage:256b_fluid_storage_disk"], "refinedstorage:1024b_fluid_storage_disk", K::Storage("refinedstorage:1024b_fluid_storage_part")),
    F::new("refinedstorage:16k_storage_block_upgrade", &["refinedstorage:1k_storage_block", "refinedstorage:4k_storage_block"], "refinedstorage:16k_storage_block", K::Storage("refinedstorage:16k_storage_part")),
    F::new("refinedstorage:16k_storage_disk_upgrade", &["refinedstorage:1k_storage_disk", "refinedstorage:4k_storage_disk"], "refinedstorage:16k_storage_disk", K::Storage("refinedstorage:16k_storage_part")),
    F::new("refinedstorage:256b_fluid_storage_block_upgrade", &["refinedstorage:64b_fluid_storage_block"], "refinedstorage:256b_fluid_storage_block", K::Storage("refinedstorage:256b_fluid_storage_part")),
    F::new("refinedstorage:256b_fluid_storage_disk_upgrade", &["refinedstorage:64b_fluid_storage_disk"], "refinedstorage:256b_fluid_storage_disk", K::Storage("refinedstorage:256b_fluid_storage_part")),
    F::new("refinedstorage:4096b_fluid_storage_block_upgrade", &["refinedstorage:64b_fluid_storage_block", "refinedstorage:256b_fluid_storage_block", "refinedstorage:1024b_fluid_storage_block"], "refinedstorage:4096b_fluid_storage_block", K::Storage("refinedstorage:4096b_fluid_storage_part")),
    F::new("refinedstorage:4096b_fluid_storage_disk_upgrade", &["refinedstorage:64b_fluid_storage_disk", "refinedstorage:256b_fluid_storage_disk", "refinedstorage:1024b_fluid_storage_disk"], "refinedstorage:4096b_fluid_storage_disk", K::Storage("refinedstorage:4096b_fluid_storage_part")),
    F::new("refinedstorage:4k_storage_block_upgrade", &["refinedstorage:1k_storage_block"], "refinedstorage:4k_storage_block", K::Storage("refinedstorage:4k_storage_part")),
    F::new("refinedstorage:4k_storage_disk_upgrade", &["refinedstorage:1k_storage_disk"], "refinedstorage:4k_storage_disk", K::Storage("refinedstorage:4k_storage_part")),
    F::new("refinedstorage:64k_storage_block_upgrade", &["refinedstorage:1k_storage_block", "refinedstorage:4k_storage_block", "refinedstorage:16k_storage_block"], "refinedstorage:64k_storage_block", K::Storage("refinedstorage:64k_storage_part")),
    F::new("refinedstorage:64k_storage_disk_upgrade", &["refinedstorage:1k_storage_disk", "refinedstorage:4k_storage_disk", "refinedstorage:16k_storage_disk"], "refinedstorage:64k_storage_disk", K::Storage("refinedstorage:64k_storage_part")),
    F::new("refinedstorage:coloring/gray_cable", &["#refinedstorage:cables"], "refinedstorage:cable", K::Recolor),
    F::new("refinedstorage:coloring/gray_constructor", &["#refinedstorage:constructors"], "refinedstorage:constructor", K::Recolor),
    F::new("refinedstorage:coloring/gray_destructor", &["#refinedstorage:destructors"], "refinedstorage:destructor", K::Recolor),
    F::new("refinedstorage:coloring/gray_exporter", &["#refinedstorage:exporters"], "refinedstorage:exporter", K::Recolor),
    F::new("refinedstorage:coloring/gray_external_storage", &["#refinedstorage:external_storages"], "refinedstorage:external_storage", K::Recolor),
    F::new("refinedstorage:coloring/gray_importer", &["#refinedstorage:importers"], "refinedstorage:importer", K::Recolor),
    F::new("refinedstorage:coloring/light_blue_autocrafter", &["#refinedstorage:autocrafters"], "refinedstorage:autocrafter", K::Recolor),
    F::new("refinedstorage:coloring/light_blue_autocrafter_manager", &["#refinedstorage:autocrafter_managers"], "refinedstorage:autocrafter_manager", K::Recolor),
    F::new("refinedstorage:coloring/light_blue_autocrafting_monitor", &["#refinedstorage:autocrafting_monitors"], "refinedstorage:autocrafting_monitor", K::Recolor),
    F::new("refinedstorage:coloring/light_blue_controller", &["#refinedstorage:controllers"], "refinedstorage:controller", K::Recolor),
    F::new("refinedstorage:coloring/light_blue_crafting_grid", &["#refinedstorage:crafting_grids"], "refinedstorage:crafting_grid", K::Recolor),
    F::new("refinedstorage:coloring/light_blue_detector", &["#refinedstorage:detectors"], "refinedstorage:detector", K::Recolor),
    F::new("refinedstorage:coloring/light_blue_disk_interface", &["#refinedstorage:disk_interfaces"], "refinedstorage:disk_interface", K::Recolor),
    F::new("refinedstorage:coloring/light_blue_grid", &["#refinedstorage:grids"], "refinedstorage:grid", K::Recolor),
    F::new("refinedstorage:coloring/light_blue_network_receiver", &["#refinedstorage:network_receivers"], "refinedstorage:network_receiver", K::Recolor),
    F::new("refinedstorage:coloring/light_blue_network_transmitter", &["#refinedstorage:network_transmitters"], "refinedstorage:network_transmitter", K::Recolor),
    F::new("refinedstorage:coloring/light_blue_pattern_grid", &["#refinedstorage:pattern_grids"], "refinedstorage:pattern_grid", K::Recolor),
    F::new("refinedstorage:coloring/light_blue_relay", &["#refinedstorage:relays"], "refinedstorage:relay", K::Recolor),
    F::new("refinedstorage:coloring/light_blue_security_manager", &["#refinedstorage:security_managers"], "refinedstorage:security_manager", K::Recolor),
    F::new("refinedstorage:coloring/light_blue_wireless_transmitter", &["#refinedstorage:wireless_transmitters"], "refinedstorage:wireless_transmitter", K::Recolor),
    F::new("refinedstorage:fortune_1_upgrade", &["minecraft:enchanted_book"], "refinedstorage:fortune_1_upgrade", K::Book("minecraft:fortune", 1)),
    F::new("refinedstorage:fortune_2_upgrade", &["minecraft:enchanted_book"], "refinedstorage:fortune_2_upgrade", K::Book("minecraft:fortune", 2)),
    F::new("refinedstorage:fortune_3_upgrade", &["minecraft:enchanted_book"], "refinedstorage:fortune_3_upgrade", K::Book("minecraft:fortune", 3)),
    F::new("refinedstorage:silk_touch_upgrade", &["minecraft:enchanted_book"], "refinedstorage:silk_touch_upgrade", K::Book("minecraft:silk_touch", 0)),
]
    ("refinedstorage:coloring/", "refinedstorage:", "autocrafter", "#refinedstorage:autocrafters"; "black", "blue", "brown", "cyan", "gray", "green", "light_gray", "lime", "magenta", "orange", "pink", "purple", "red", "white", "yellow"),
    ("refinedstorage:coloring/", "refinedstorage:", "autocrafter_manager", "#refinedstorage:autocrafter_managers"; "black", "blue", "brown", "cyan", "gray", "green", "light_gray", "lime", "magenta", "orange", "pink", "purple", "red", "white", "yellow"),
    ("refinedstorage:coloring/", "refinedstorage:", "autocrafting_monitor", "#refinedstorage:autocrafting_monitors"; "black", "blue", "brown", "cyan", "gray", "green", "light_gray", "lime", "magenta", "orange", "pink", "purple", "red", "white", "yellow"),
    ("refinedstorage:coloring/", "refinedstorage:", "cable", "#refinedstorage:cables"; "black", "blue", "brown", "cyan", "green", "light_blue", "light_gray", "lime", "magenta", "orange", "pink", "purple", "red", "white", "yellow"),
    ("refinedstorage:coloring/", "refinedstorage:", "constructor", "#refinedstorage:constructors"; "black", "blue", "brown", "cyan", "green", "light_blue", "light_gray", "lime", "magenta", "orange", "pink", "purple", "red", "white", "yellow"),
    ("refinedstorage:coloring/", "refinedstorage:", "controller", "#refinedstorage:controllers"; "black", "blue", "brown", "cyan", "gray", "green", "light_gray", "lime", "magenta", "orange", "pink", "purple", "red", "white", "yellow"),
    ("refinedstorage:coloring/", "refinedstorage:", "crafting_grid", "#refinedstorage:crafting_grids"; "black", "blue", "brown", "cyan", "gray", "green", "light_gray", "lime", "magenta", "orange", "pink", "purple", "red", "white", "yellow"),
    ("refinedstorage:coloring/", "refinedstorage:", "destructor", "#refinedstorage:destructors"; "black", "blue", "brown", "cyan", "green", "light_blue", "light_gray", "lime", "magenta", "orange", "pink", "purple", "red", "white", "yellow"),
    ("refinedstorage:coloring/", "refinedstorage:", "detector", "#refinedstorage:detectors"; "black", "blue", "brown", "cyan", "gray", "green", "light_gray", "lime", "magenta", "orange", "pink", "purple", "red", "white", "yellow"),
    ("refinedstorage:coloring/", "refinedstorage:", "disk_interface", "#refinedstorage:disk_interfaces"; "black", "blue", "brown", "cyan", "gray", "green", "light_gray", "lime", "magenta", "orange", "pink", "purple", "red", "white", "yellow"),
    ("refinedstorage:coloring/", "refinedstorage:", "exporter", "#refinedstorage:exporters"; "black", "blue", "brown", "cyan", "green", "light_blue", "light_gray", "lime", "magenta", "orange", "pink", "purple", "red", "white", "yellow"),
    ("refinedstorage:coloring/", "refinedstorage:", "external_storage", "#refinedstorage:external_storages"; "black", "blue", "brown", "cyan", "green", "light_blue", "light_gray", "lime", "magenta", "orange", "pink", "purple", "red", "white", "yellow"),
    ("refinedstorage:coloring/", "refinedstorage:", "grid", "#refinedstorage:grids"; "black", "blue", "brown", "cyan", "gray", "green", "light_gray", "lime", "magenta", "orange", "pink", "purple", "red", "white", "yellow"),
    ("refinedstorage:coloring/", "refinedstorage:", "importer", "#refinedstorage:importers"; "black", "blue", "brown", "cyan", "green", "light_blue", "light_gray", "lime", "magenta", "orange", "pink", "purple", "red", "white", "yellow"),
    ("refinedstorage:coloring/", "refinedstorage:", "network_receiver", "#refinedstorage:network_receivers"; "black", "blue", "brown", "cyan", "gray", "green", "light_gray", "lime", "magenta", "orange", "pink", "purple", "red", "white", "yellow"),
    ("refinedstorage:coloring/", "refinedstorage:", "network_transmitter", "#refinedstorage:network_transmitters"; "black", "blue", "brown", "cyan", "gray", "green", "light_gray", "lime", "magenta", "orange", "pink", "purple", "red", "white", "yellow"),
    ("refinedstorage:coloring/", "refinedstorage:", "pattern_grid", "#refinedstorage:pattern_grids"; "black", "blue", "brown", "cyan", "gray", "green", "light_gray", "lime", "magenta", "orange", "pink", "purple", "red", "white", "yellow"),
    ("refinedstorage:coloring/", "refinedstorage:", "relay", "#refinedstorage:relays"; "black", "blue", "brown", "cyan", "gray", "green", "light_gray", "lime", "magenta", "orange", "pink", "purple", "red", "white", "yellow"),
    ("refinedstorage:coloring/", "refinedstorage:", "security_manager", "#refinedstorage:security_managers"; "black", "blue", "brown", "cyan", "gray", "green", "light_gray", "lime", "magenta", "orange", "pink", "purple", "red", "white", "yellow"),
    ("refinedstorage:coloring/", "refinedstorage:", "wireless_transmitter", "#refinedstorage:wireless_transmitters"; "black", "blue", "brown", "cyan", "gray", "green", "light_gray", "lime", "magenta", "orange", "pink", "purple", "red", "white", "yellow"),
);

pub(crate) static FINISHERS: ReleasedFinishers = ReleasedFinishers::new(RECIPES);
