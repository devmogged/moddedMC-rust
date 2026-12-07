// Generated from the blockstates and English names in Steam n Rails 1.7.3+forge-mc1.20.1.
// Source commit e5947616ee54cabea325ea61ce2e9be107f61225. Waterlogged selectors follow the Java blocks.
use super::{BlockDef, ItemDef, Kind, Variant};
use moddedmc_api::content::CollisionBox;

#[rustfmt::skip]
pub(super) static BLOCKS: &[BlockDef] = &[
    BlockDef { id: "railways:big_buffer", name: "Big Buffer", item: Some("railways:big_buffer"), kind: Kind::Decoration, states: &[
        Variant { properties: "facing=north", model: "railways:block/hardware/big_buffer", x: 0, y: 0, shape: BIG_BUFFER },
        Variant { properties: "facing=east", model: "railways:block/hardware/big_buffer", x: 0, y: 90, shape: BIG_BUFFER },
        Variant { properties: "facing=south", model: "railways:block/hardware/big_buffer", x: 0, y: 180, shape: BIG_BUFFER },
        Variant { properties: "facing=west", model: "railways:block/hardware/big_buffer", x: 0, y: 270, shape: BIG_BUFFER },
    ] },
    BlockDef { id: "railways:buffer", name: "Track Buffer", item: Some("railways:buffer"), kind: Kind::TrackBuffer, states: &[
        Variant { properties: "diagonal=false,facing=north,style=standard,waterlogged=false", model: "railways:block/hardware/buffer_standard", x: 0, y: 0, shape: BUFFER_STANDARD },
        Variant { properties: "diagonal=false,facing=east,style=standard,waterlogged=false", model: "railways:block/hardware/buffer_standard", x: 0, y: 90, shape: BUFFER_STANDARD },
        Variant { properties: "diagonal=false,facing=north,style=short,waterlogged=false", model: "railways:block/hardware/buffer_short", x: 0, y: 0, shape: BUFFER_SHORT },
        Variant { properties: "diagonal=false,facing=north,style=standard,waterlogged=true", model: "railways:block/hardware/buffer_standard", x: 0, y: 0, shape: BUFFER_STANDARD },
        Variant { properties: "diagonal=false,facing=south,style=standard,waterlogged=false", model: "railways:block/hardware/buffer_standard", x: 0, y: 180, shape: BUFFER_STANDARD },
        Variant { properties: "diagonal=false,facing=west,style=standard,waterlogged=false", model: "railways:block/hardware/buffer_standard", x: 0, y: 270, shape: BUFFER_STANDARD },
        Variant { properties: "diagonal=true,facing=north,style=standard,waterlogged=false", model: "railways:block/hardware/buffer_standard_diagonal", x: 0, y: 0, shape: BUFFER_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=false,facing=east,style=short,waterlogged=false", model: "railways:block/hardware/buffer_short", x: 0, y: 90, shape: BUFFER_SHORT },
        Variant { properties: "diagonal=false,facing=east,style=standard,waterlogged=true", model: "railways:block/hardware/buffer_standard", x: 0, y: 90, shape: BUFFER_STANDARD },
        Variant { properties: "diagonal=false,facing=north,style=short,waterlogged=true", model: "railways:block/hardware/buffer_short", x: 0, y: 0, shape: BUFFER_SHORT },
        Variant { properties: "diagonal=false,facing=south,style=short,waterlogged=false", model: "railways:block/hardware/buffer_short", x: 0, y: 180, shape: BUFFER_SHORT },
        Variant { properties: "diagonal=false,facing=south,style=standard,waterlogged=true", model: "railways:block/hardware/buffer_standard", x: 0, y: 180, shape: BUFFER_STANDARD },
        Variant { properties: "diagonal=false,facing=west,style=short,waterlogged=false", model: "railways:block/hardware/buffer_short", x: 0, y: 270, shape: BUFFER_SHORT },
        Variant { properties: "diagonal=false,facing=west,style=standard,waterlogged=true", model: "railways:block/hardware/buffer_standard", x: 0, y: 270, shape: BUFFER_STANDARD },
        Variant { properties: "diagonal=true,facing=east,style=standard,waterlogged=false", model: "railways:block/hardware/buffer_standard_diagonal", x: 0, y: 90, shape: BUFFER_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=north,style=short,waterlogged=false", model: "railways:block/hardware/buffer_short_diagonal", x: 0, y: 0, shape: BUFFER_SHORT_DIAGONAL },
        Variant { properties: "diagonal=true,facing=north,style=standard,waterlogged=true", model: "railways:block/hardware/buffer_standard_diagonal", x: 0, y: 0, shape: BUFFER_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,style=standard,waterlogged=false", model: "railways:block/hardware/buffer_standard_diagonal", x: 0, y: 180, shape: BUFFER_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,style=standard,waterlogged=false", model: "railways:block/hardware/buffer_standard_diagonal", x: 0, y: 270, shape: BUFFER_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=false,facing=east,style=short,waterlogged=true", model: "railways:block/hardware/buffer_short", x: 0, y: 90, shape: BUFFER_SHORT },
        Variant { properties: "diagonal=false,facing=south,style=short,waterlogged=true", model: "railways:block/hardware/buffer_short", x: 0, y: 180, shape: BUFFER_SHORT },
        Variant { properties: "diagonal=false,facing=west,style=short,waterlogged=true", model: "railways:block/hardware/buffer_short", x: 0, y: 270, shape: BUFFER_SHORT },
        Variant { properties: "diagonal=true,facing=east,style=short,waterlogged=false", model: "railways:block/hardware/buffer_short_diagonal", x: 0, y: 90, shape: BUFFER_SHORT_DIAGONAL },
        Variant { properties: "diagonal=true,facing=east,style=standard,waterlogged=true", model: "railways:block/hardware/buffer_standard_diagonal", x: 0, y: 90, shape: BUFFER_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=north,style=short,waterlogged=true", model: "railways:block/hardware/buffer_short_diagonal", x: 0, y: 0, shape: BUFFER_SHORT_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,style=short,waterlogged=false", model: "railways:block/hardware/buffer_short_diagonal", x: 0, y: 180, shape: BUFFER_SHORT_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,style=standard,waterlogged=true", model: "railways:block/hardware/buffer_standard_diagonal", x: 0, y: 180, shape: BUFFER_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,style=short,waterlogged=false", model: "railways:block/hardware/buffer_short_diagonal", x: 0, y: 270, shape: BUFFER_SHORT_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,style=standard,waterlogged=true", model: "railways:block/hardware/buffer_standard_diagonal", x: 0, y: 270, shape: BUFFER_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=east,style=short,waterlogged=true", model: "railways:block/hardware/buffer_short_diagonal", x: 0, y: 90, shape: BUFFER_SHORT_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,style=short,waterlogged=true", model: "railways:block/hardware/buffer_short_diagonal", x: 0, y: 180, shape: BUFFER_SHORT_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,style=short,waterlogged=true", model: "railways:block/hardware/buffer_short_diagonal", x: 0, y: 270, shape: BUFFER_SHORT_DIAGONAL },
    ] },
    BlockDef { id: "railways:buffer_mono", name: "Monorail Track Buffer", item: Some("railways:buffer"), kind: Kind::TrackBuffer, states: &[
        Variant { properties: "diagonal=false,facing=north,style=standard,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_standard", x: 0, y: 180, shape: BUFFER_MONO_STANDARD },
        Variant { properties: "diagonal=false,facing=east,style=standard,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_standard", x: 0, y: 270, shape: BUFFER_MONO_STANDARD },
        Variant { properties: "diagonal=false,facing=north,style=mono,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_mono", x: 0, y: 180, shape: BUFFER_MONO_MONO },
        Variant { properties: "diagonal=false,facing=north,style=side,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_side", x: 0, y: 180, shape: BUFFER_MONO_SIDE },
        Variant { properties: "diagonal=false,facing=north,style=standard,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_standard", x: 0, y: 180, shape: BUFFER_MONO_STANDARD },
        Variant { properties: "diagonal=false,facing=north,style=standard,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_standard", x: 180, y: 0, shape: BUFFER_MONO_STANDARD },
        Variant { properties: "diagonal=false,facing=south,style=standard,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_standard", x: 0, y: 0, shape: BUFFER_MONO_STANDARD },
        Variant { properties: "diagonal=false,facing=west,style=standard,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_standard", x: 0, y: 90, shape: BUFFER_MONO_STANDARD },
        Variant { properties: "diagonal=true,facing=north,style=standard,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_standard_diagonal", x: 0, y: 180, shape: BUFFER_MONO_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=false,facing=east,style=mono,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_mono", x: 0, y: 270, shape: BUFFER_MONO_MONO },
        Variant { properties: "diagonal=false,facing=east,style=side,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_side", x: 0, y: 270, shape: BUFFER_MONO_SIDE },
        Variant { properties: "diagonal=false,facing=east,style=standard,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_standard", x: 0, y: 270, shape: BUFFER_MONO_STANDARD },
        Variant { properties: "diagonal=false,facing=east,style=standard,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_standard", x: 180, y: 90, shape: BUFFER_MONO_STANDARD },
        Variant { properties: "diagonal=false,facing=north,style=mono,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_mono", x: 0, y: 180, shape: BUFFER_MONO_MONO },
        Variant { properties: "diagonal=false,facing=north,style=mono,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_mono", x: 180, y: 0, shape: BUFFER_MONO_MONO },
        Variant { properties: "diagonal=false,facing=north,style=side,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_side", x: 0, y: 180, shape: BUFFER_MONO_SIDE },
        Variant { properties: "diagonal=false,facing=north,style=side,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_side", x: 180, y: 0, shape: BUFFER_MONO_SIDE },
        Variant { properties: "diagonal=false,facing=north,style=standard,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_standard", x: 180, y: 0, shape: BUFFER_MONO_STANDARD },
        Variant { properties: "diagonal=false,facing=south,style=mono,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_mono", x: 0, y: 0, shape: BUFFER_MONO_MONO },
        Variant { properties: "diagonal=false,facing=south,style=side,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_side", x: 0, y: 0, shape: BUFFER_MONO_SIDE },
        Variant { properties: "diagonal=false,facing=south,style=standard,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_standard", x: 0, y: 0, shape: BUFFER_MONO_STANDARD },
        Variant { properties: "diagonal=false,facing=south,style=standard,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_standard", x: 180, y: 180, shape: BUFFER_MONO_STANDARD },
        Variant { properties: "diagonal=false,facing=west,style=mono,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_mono", x: 0, y: 90, shape: BUFFER_MONO_MONO },
        Variant { properties: "diagonal=false,facing=west,style=side,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_side", x: 0, y: 90, shape: BUFFER_MONO_SIDE },
        Variant { properties: "diagonal=false,facing=west,style=standard,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_standard", x: 0, y: 90, shape: BUFFER_MONO_STANDARD },
        Variant { properties: "diagonal=false,facing=west,style=standard,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_standard", x: 180, y: 270, shape: BUFFER_MONO_STANDARD },
        Variant { properties: "diagonal=true,facing=east,style=standard,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_standard_diagonal", x: 0, y: 270, shape: BUFFER_MONO_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=north,style=mono,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_mono_diagonal", x: 0, y: 180, shape: BUFFER_MONO_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=north,style=side,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_side_diagonal", x: 0, y: 180, shape: BUFFER_MONO_SIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=north,style=standard,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_standard_diagonal", x: 0, y: 180, shape: BUFFER_MONO_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=north,style=standard,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_standard_diagonal", x: 180, y: 0, shape: BUFFER_MONO_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,style=standard,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_standard_diagonal", x: 0, y: 0, shape: BUFFER_MONO_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,style=standard,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_standard_diagonal", x: 0, y: 90, shape: BUFFER_MONO_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=false,facing=east,style=mono,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_mono", x: 0, y: 270, shape: BUFFER_MONO_MONO },
        Variant { properties: "diagonal=false,facing=east,style=mono,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_mono", x: 180, y: 90, shape: BUFFER_MONO_MONO },
        Variant { properties: "diagonal=false,facing=east,style=side,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_side", x: 0, y: 270, shape: BUFFER_MONO_SIDE },
        Variant { properties: "diagonal=false,facing=east,style=side,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_side", x: 180, y: 90, shape: BUFFER_MONO_SIDE },
        Variant { properties: "diagonal=false,facing=east,style=standard,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_standard", x: 180, y: 90, shape: BUFFER_MONO_STANDARD },
        Variant { properties: "diagonal=false,facing=north,style=mono,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_mono", x: 180, y: 0, shape: BUFFER_MONO_MONO },
        Variant { properties: "diagonal=false,facing=north,style=side,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_side", x: 180, y: 0, shape: BUFFER_MONO_SIDE },
        Variant { properties: "diagonal=false,facing=south,style=mono,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_mono", x: 0, y: 0, shape: BUFFER_MONO_MONO },
        Variant { properties: "diagonal=false,facing=south,style=mono,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_mono", x: 180, y: 180, shape: BUFFER_MONO_MONO },
        Variant { properties: "diagonal=false,facing=south,style=side,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_side", x: 0, y: 0, shape: BUFFER_MONO_SIDE },
        Variant { properties: "diagonal=false,facing=south,style=side,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_side", x: 180, y: 180, shape: BUFFER_MONO_SIDE },
        Variant { properties: "diagonal=false,facing=south,style=standard,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_standard", x: 180, y: 180, shape: BUFFER_MONO_STANDARD },
        Variant { properties: "diagonal=false,facing=west,style=mono,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_mono", x: 0, y: 90, shape: BUFFER_MONO_MONO },
        Variant { properties: "diagonal=false,facing=west,style=mono,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_mono", x: 180, y: 270, shape: BUFFER_MONO_MONO },
        Variant { properties: "diagonal=false,facing=west,style=side,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_side", x: 0, y: 90, shape: BUFFER_MONO_SIDE },
        Variant { properties: "diagonal=false,facing=west,style=side,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_side", x: 180, y: 270, shape: BUFFER_MONO_SIDE },
        Variant { properties: "diagonal=false,facing=west,style=standard,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_standard", x: 180, y: 270, shape: BUFFER_MONO_STANDARD },
        Variant { properties: "diagonal=true,facing=east,style=mono,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_mono_diagonal", x: 0, y: 270, shape: BUFFER_MONO_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=east,style=side,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_side_diagonal", x: 0, y: 270, shape: BUFFER_MONO_SIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=east,style=standard,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_standard_diagonal", x: 0, y: 270, shape: BUFFER_MONO_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=east,style=standard,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_standard_diagonal", x: 180, y: 90, shape: BUFFER_MONO_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=north,style=mono,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_mono_diagonal", x: 0, y: 180, shape: BUFFER_MONO_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=north,style=mono,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_mono_diagonal", x: 180, y: 0, shape: BUFFER_MONO_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=north,style=side,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_side_diagonal", x: 0, y: 180, shape: BUFFER_MONO_SIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=north,style=side,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_side_diagonal", x: 180, y: 0, shape: BUFFER_MONO_SIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=north,style=standard,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_standard_diagonal", x: 180, y: 0, shape: BUFFER_MONO_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,style=mono,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_mono_diagonal", x: 0, y: 0, shape: BUFFER_MONO_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,style=side,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_side_diagonal", x: 0, y: 0, shape: BUFFER_MONO_SIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,style=standard,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_standard_diagonal", x: 0, y: 0, shape: BUFFER_MONO_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,style=standard,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_standard_diagonal", x: 180, y: 180, shape: BUFFER_MONO_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,style=mono,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_mono_diagonal", x: 0, y: 90, shape: BUFFER_MONO_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,style=side,upside_down=false,waterlogged=false", model: "railways:block/hardware/buffer_mono_side_diagonal", x: 0, y: 90, shape: BUFFER_MONO_SIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,style=standard,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_standard_diagonal", x: 0, y: 90, shape: BUFFER_MONO_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,style=standard,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_standard_diagonal", x: 180, y: 270, shape: BUFFER_MONO_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=false,facing=east,style=mono,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_mono", x: 180, y: 90, shape: BUFFER_MONO_MONO },
        Variant { properties: "diagonal=false,facing=east,style=side,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_side", x: 180, y: 90, shape: BUFFER_MONO_SIDE },
        Variant { properties: "diagonal=false,facing=south,style=mono,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_mono", x: 180, y: 180, shape: BUFFER_MONO_MONO },
        Variant { properties: "diagonal=false,facing=south,style=side,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_side", x: 180, y: 180, shape: BUFFER_MONO_SIDE },
        Variant { properties: "diagonal=false,facing=west,style=mono,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_mono", x: 180, y: 270, shape: BUFFER_MONO_MONO },
        Variant { properties: "diagonal=false,facing=west,style=side,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_side", x: 180, y: 270, shape: BUFFER_MONO_SIDE },
        Variant { properties: "diagonal=true,facing=east,style=mono,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_mono_diagonal", x: 0, y: 270, shape: BUFFER_MONO_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=east,style=mono,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_mono_diagonal", x: 180, y: 90, shape: BUFFER_MONO_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=east,style=side,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_side_diagonal", x: 0, y: 270, shape: BUFFER_MONO_SIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=east,style=side,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_side_diagonal", x: 180, y: 90, shape: BUFFER_MONO_SIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=east,style=standard,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_standard_diagonal", x: 180, y: 90, shape: BUFFER_MONO_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=north,style=mono,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_mono_diagonal", x: 180, y: 0, shape: BUFFER_MONO_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=north,style=side,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_side_diagonal", x: 180, y: 0, shape: BUFFER_MONO_SIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,style=mono,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_mono_diagonal", x: 0, y: 0, shape: BUFFER_MONO_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,style=mono,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_mono_diagonal", x: 180, y: 180, shape: BUFFER_MONO_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,style=side,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_side_diagonal", x: 0, y: 0, shape: BUFFER_MONO_SIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,style=side,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_side_diagonal", x: 180, y: 180, shape: BUFFER_MONO_SIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,style=standard,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_standard_diagonal", x: 180, y: 180, shape: BUFFER_MONO_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,style=mono,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_mono_diagonal", x: 0, y: 90, shape: BUFFER_MONO_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,style=mono,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_mono_diagonal", x: 180, y: 270, shape: BUFFER_MONO_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,style=side,upside_down=false,waterlogged=true", model: "railways:block/hardware/buffer_mono_side_diagonal", x: 0, y: 90, shape: BUFFER_MONO_SIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,style=side,upside_down=true,waterlogged=false", model: "railways:block/hardware/buffer_mono_side_diagonal", x: 180, y: 270, shape: BUFFER_MONO_SIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,style=standard,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_standard_diagonal", x: 180, y: 270, shape: BUFFER_MONO_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=east,style=mono,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_mono_diagonal", x: 180, y: 90, shape: BUFFER_MONO_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=east,style=side,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_side_diagonal", x: 180, y: 90, shape: BUFFER_MONO_SIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,style=mono,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_mono_diagonal", x: 180, y: 180, shape: BUFFER_MONO_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,style=side,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_side_diagonal", x: 180, y: 180, shape: BUFFER_MONO_SIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,style=mono,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_mono_diagonal", x: 180, y: 270, shape: BUFFER_MONO_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,style=side,upside_down=true,waterlogged=true", model: "railways:block/hardware/buffer_mono_side_diagonal", x: 180, y: 270, shape: BUFFER_MONO_SIDE_DIAGONAL },
    ] },
    BlockDef { id: "railways:buffer_narrow", name: "Narrow Track Buffer", item: Some("railways:buffer"), kind: Kind::TrackBuffer, states: &[
        Variant { properties: "diagonal=false,facing=north,style=standard,waterlogged=false", model: "railways:block/hardware/buffer_narrow_standard", x: 0, y: 0, shape: BUFFER_NARROW_STANDARD },
        Variant { properties: "diagonal=false,facing=east,style=standard,waterlogged=false", model: "railways:block/hardware/buffer_narrow_standard", x: 0, y: 90, shape: BUFFER_NARROW_STANDARD },
        Variant { properties: "diagonal=false,facing=north,style=mono,waterlogged=false", model: "railways:block/hardware/buffer_narrow_mono", x: 0, y: 0, shape: BUFFER_NARROW_MONO },
        Variant { properties: "diagonal=false,facing=north,style=standard,waterlogged=true", model: "railways:block/hardware/buffer_narrow_standard", x: 0, y: 0, shape: BUFFER_NARROW_STANDARD },
        Variant { properties: "diagonal=false,facing=south,style=standard,waterlogged=false", model: "railways:block/hardware/buffer_narrow_standard", x: 0, y: 180, shape: BUFFER_NARROW_STANDARD },
        Variant { properties: "diagonal=false,facing=west,style=standard,waterlogged=false", model: "railways:block/hardware/buffer_narrow_standard", x: 0, y: 270, shape: BUFFER_NARROW_STANDARD },
        Variant { properties: "diagonal=true,facing=north,style=standard,waterlogged=false", model: "railways:block/hardware/buffer_narrow_standard_diagonal", x: 0, y: 0, shape: BUFFER_NARROW_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=false,facing=east,style=mono,waterlogged=false", model: "railways:block/hardware/buffer_narrow_mono", x: 0, y: 90, shape: BUFFER_NARROW_MONO },
        Variant { properties: "diagonal=false,facing=east,style=standard,waterlogged=true", model: "railways:block/hardware/buffer_narrow_standard", x: 0, y: 90, shape: BUFFER_NARROW_STANDARD },
        Variant { properties: "diagonal=false,facing=north,style=mono,waterlogged=true", model: "railways:block/hardware/buffer_narrow_mono", x: 0, y: 0, shape: BUFFER_NARROW_MONO },
        Variant { properties: "diagonal=false,facing=south,style=mono,waterlogged=false", model: "railways:block/hardware/buffer_narrow_mono", x: 0, y: 180, shape: BUFFER_NARROW_MONO },
        Variant { properties: "diagonal=false,facing=south,style=standard,waterlogged=true", model: "railways:block/hardware/buffer_narrow_standard", x: 0, y: 180, shape: BUFFER_NARROW_STANDARD },
        Variant { properties: "diagonal=false,facing=west,style=mono,waterlogged=false", model: "railways:block/hardware/buffer_narrow_mono", x: 0, y: 270, shape: BUFFER_NARROW_MONO },
        Variant { properties: "diagonal=false,facing=west,style=standard,waterlogged=true", model: "railways:block/hardware/buffer_narrow_standard", x: 0, y: 270, shape: BUFFER_NARROW_STANDARD },
        Variant { properties: "diagonal=true,facing=east,style=standard,waterlogged=false", model: "railways:block/hardware/buffer_narrow_standard_diagonal", x: 0, y: 90, shape: BUFFER_NARROW_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=north,style=mono,waterlogged=false", model: "railways:block/hardware/buffer_narrow_mono_diagonal", x: 0, y: 0, shape: BUFFER_NARROW_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=north,style=standard,waterlogged=true", model: "railways:block/hardware/buffer_narrow_standard_diagonal", x: 0, y: 0, shape: BUFFER_NARROW_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,style=standard,waterlogged=false", model: "railways:block/hardware/buffer_narrow_standard_diagonal", x: 0, y: 180, shape: BUFFER_NARROW_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,style=standard,waterlogged=false", model: "railways:block/hardware/buffer_narrow_standard_diagonal", x: 0, y: 270, shape: BUFFER_NARROW_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=false,facing=east,style=mono,waterlogged=true", model: "railways:block/hardware/buffer_narrow_mono", x: 0, y: 90, shape: BUFFER_NARROW_MONO },
        Variant { properties: "diagonal=false,facing=south,style=mono,waterlogged=true", model: "railways:block/hardware/buffer_narrow_mono", x: 0, y: 180, shape: BUFFER_NARROW_MONO },
        Variant { properties: "diagonal=false,facing=west,style=mono,waterlogged=true", model: "railways:block/hardware/buffer_narrow_mono", x: 0, y: 270, shape: BUFFER_NARROW_MONO },
        Variant { properties: "diagonal=true,facing=east,style=mono,waterlogged=false", model: "railways:block/hardware/buffer_narrow_mono_diagonal", x: 0, y: 90, shape: BUFFER_NARROW_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=east,style=standard,waterlogged=true", model: "railways:block/hardware/buffer_narrow_standard_diagonal", x: 0, y: 90, shape: BUFFER_NARROW_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=north,style=mono,waterlogged=true", model: "railways:block/hardware/buffer_narrow_mono_diagonal", x: 0, y: 0, shape: BUFFER_NARROW_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,style=mono,waterlogged=false", model: "railways:block/hardware/buffer_narrow_mono_diagonal", x: 0, y: 180, shape: BUFFER_NARROW_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,style=standard,waterlogged=true", model: "railways:block/hardware/buffer_narrow_standard_diagonal", x: 0, y: 180, shape: BUFFER_NARROW_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,style=mono,waterlogged=false", model: "railways:block/hardware/buffer_narrow_mono_diagonal", x: 0, y: 270, shape: BUFFER_NARROW_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,style=standard,waterlogged=true", model: "railways:block/hardware/buffer_narrow_standard_diagonal", x: 0, y: 270, shape: BUFFER_NARROW_STANDARD_DIAGONAL },
        Variant { properties: "diagonal=true,facing=east,style=mono,waterlogged=true", model: "railways:block/hardware/buffer_narrow_mono_diagonal", x: 0, y: 90, shape: BUFFER_NARROW_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,style=mono,waterlogged=true", model: "railways:block/hardware/buffer_narrow_mono_diagonal", x: 0, y: 180, shape: BUFFER_NARROW_MONO_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,style=mono,waterlogged=true", model: "railways:block/hardware/buffer_narrow_mono_diagonal", x: 0, y: 270, shape: BUFFER_NARROW_MONO_DIAGONAL },
    ] },
    BlockDef { id: "railways:buffer_wide", name: "Wide Track Buffer", item: Some("railways:buffer"), kind: Kind::TrackBuffer, states: &[
        Variant { properties: "diagonal=false,facing=north,waterlogged=false", model: "railways:block/hardware/buffer_wide", x: 0, y: 0, shape: BUFFER_WIDE },
        Variant { properties: "diagonal=false,facing=east,waterlogged=false", model: "railways:block/hardware/buffer_wide", x: 0, y: 90, shape: BUFFER_WIDE },
        Variant { properties: "diagonal=false,facing=north,waterlogged=true", model: "railways:block/hardware/buffer_wide", x: 0, y: 0, shape: BUFFER_WIDE },
        Variant { properties: "diagonal=false,facing=south,waterlogged=false", model: "railways:block/hardware/buffer_wide", x: 0, y: 180, shape: BUFFER_WIDE },
        Variant { properties: "diagonal=false,facing=west,waterlogged=false", model: "railways:block/hardware/buffer_wide", x: 0, y: 270, shape: BUFFER_WIDE },
        Variant { properties: "diagonal=true,facing=north,waterlogged=false", model: "railways:block/hardware/buffer_wide_diagonal", x: 0, y: 0, shape: BUFFER_WIDE_DIAGONAL },
        Variant { properties: "diagonal=false,facing=east,waterlogged=true", model: "railways:block/hardware/buffer_wide", x: 0, y: 90, shape: BUFFER_WIDE },
        Variant { properties: "diagonal=false,facing=south,waterlogged=true", model: "railways:block/hardware/buffer_wide", x: 0, y: 180, shape: BUFFER_WIDE },
        Variant { properties: "diagonal=false,facing=west,waterlogged=true", model: "railways:block/hardware/buffer_wide", x: 0, y: 270, shape: BUFFER_WIDE },
        Variant { properties: "diagonal=true,facing=east,waterlogged=false", model: "railways:block/hardware/buffer_wide_diagonal", x: 0, y: 90, shape: BUFFER_WIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=north,waterlogged=true", model: "railways:block/hardware/buffer_wide_diagonal", x: 0, y: 0, shape: BUFFER_WIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,waterlogged=false", model: "railways:block/hardware/buffer_wide_diagonal", x: 0, y: 180, shape: BUFFER_WIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,waterlogged=false", model: "railways:block/hardware/buffer_wide_diagonal", x: 0, y: 270, shape: BUFFER_WIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=east,waterlogged=true", model: "railways:block/hardware/buffer_wide_diagonal", x: 0, y: 90, shape: BUFFER_WIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=south,waterlogged=true", model: "railways:block/hardware/buffer_wide_diagonal", x: 0, y: 180, shape: BUFFER_WIDE_DIAGONAL },
        Variant { properties: "diagonal=true,facing=west,waterlogged=true", model: "railways:block/hardware/buffer_wide_diagonal", x: 0, y: 270, shape: BUFFER_WIDE_DIAGONAL },
    ] },
    BlockDef { id: "railways:casing_collision", name: "Track Casing Collision Block", item: None, kind: Kind::CasingCollision, states: &[
        Variant { properties: "waterlogged=false", model: "minecraft:block/air", x: 0, y: 0, shape: &[] },
        Variant { properties: "waterlogged=true", model: "minecraft:block/air", x: 0, y: 0, shape: &[] },
    ] },
    BlockDef { id: "railways:conductor_vent", name: "Vent Block", item: Some("railways:conductor_vent"), kind: Kind::Vent, states: &[
        Variant { properties: "conductor_visible=false,waterlogged=false", model: "minecraft:block/air", x: 0, y: 0, shape: &[] },
        Variant { properties: "conductor_visible=false,waterlogged=true", model: "minecraft:block/air", x: 0, y: 0, shape: &[] },
        Variant { properties: "conductor_visible=true,waterlogged=false", model: "railways:block/hardware/conductor_vent_visible", x: 0, y: 0, shape: CONDUCTOR_VENT_VISIBLE },
        Variant { properties: "conductor_visible=true,waterlogged=true", model: "railways:block/hardware/conductor_vent_visible", x: 0, y: 0, shape: CONDUCTOR_VENT_VISIBLE },
    ] },
    BlockDef { id: "railways:conductor_whistle", name: "Conductor Whistle", item: None, kind: Kind::WhistleFlag, states: &[
        Variant { properties: "color=red", model: "railways:block/hardware/conductor_whistle", x: 0, y: 0, shape: CONDUCTOR_WHISTLE },
    ] },
    BlockDef { id: "railways:copycat_headstock", name: "Copycat Headstock", item: Some("railways:copycat_headstock"), kind: Kind::Decoration, states: &[
        Variant { properties: "facing=north,style=buffer,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_buffer", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_BUFFER },
        Variant { properties: "facing=east,style=buffer,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_buffer", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_BUFFER },
        Variant { properties: "facing=north,style=buffer,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_buffer", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_BUFFER },
        Variant { properties: "facing=north,style=buffer,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_buffer_flipped", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_BUFFER_FLIPPED },
        Variant { properties: "facing=north,style=knuckle,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_knuckle", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_KNUCKLE },
        Variant { properties: "facing=north,style=knuckle_split,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_knuckle_split", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_KNUCKLE_SPLIT },
        Variant { properties: "facing=north,style=link,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_link", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_LINK },
        Variant { properties: "facing=north,style=linkless,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_linkless", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_LINKLESS },
        Variant { properties: "facing=north,style=plain,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_plain", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_PLAIN },
        Variant { properties: "facing=north,style=screwlink,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_screwlink", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_SCREWLINK },
        Variant { properties: "facing=south,style=buffer,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_buffer", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_BUFFER },
        Variant { properties: "facing=west,style=buffer,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_buffer", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_BUFFER },
        Variant { properties: "facing=east,style=buffer,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_buffer", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_BUFFER },
        Variant { properties: "facing=east,style=buffer,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_buffer_flipped", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_BUFFER_FLIPPED },
        Variant { properties: "facing=east,style=knuckle,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_knuckle", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_KNUCKLE },
        Variant { properties: "facing=east,style=knuckle_split,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_knuckle_split", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_KNUCKLE_SPLIT },
        Variant { properties: "facing=east,style=link,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_link", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_LINK },
        Variant { properties: "facing=east,style=linkless,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_linkless", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_LINKLESS },
        Variant { properties: "facing=east,style=plain,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_plain", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_PLAIN },
        Variant { properties: "facing=east,style=screwlink,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_screwlink", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_SCREWLINK },
        Variant { properties: "facing=north,style=buffer,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_buffer_flipped", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_BUFFER_FLIPPED },
        Variant { properties: "facing=north,style=knuckle,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_knuckle", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_KNUCKLE },
        Variant { properties: "facing=north,style=knuckle,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_knuckle_flipped", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_KNUCKLE_FLIPPED },
        Variant { properties: "facing=north,style=knuckle_split,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_knuckle_split", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_KNUCKLE_SPLIT },
        Variant { properties: "facing=north,style=knuckle_split,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_knuckle_split_flipped", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_KNUCKLE_SPLIT_FLIPPED },
        Variant { properties: "facing=north,style=link,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_link", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_LINK },
        Variant { properties: "facing=north,style=link,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_link_flipped", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_LINK_FLIPPED },
        Variant { properties: "facing=north,style=linkless,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_linkless", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_LINKLESS },
        Variant { properties: "facing=north,style=linkless,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_linkless_flipped", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_LINKLESS_FLIPPED },
        Variant { properties: "facing=north,style=plain,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_plain", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_PLAIN },
        Variant { properties: "facing=north,style=plain,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_plain_flipped", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_PLAIN_FLIPPED },
        Variant { properties: "facing=north,style=screwlink,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_screwlink", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_SCREWLINK },
        Variant { properties: "facing=north,style=screwlink,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_screwlink_flipped", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_SCREWLINK_FLIPPED },
        Variant { properties: "facing=south,style=buffer,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_buffer", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_BUFFER },
        Variant { properties: "facing=south,style=buffer,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_buffer_flipped", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_BUFFER_FLIPPED },
        Variant { properties: "facing=south,style=knuckle,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_knuckle", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_KNUCKLE },
        Variant { properties: "facing=south,style=knuckle_split,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_knuckle_split", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_KNUCKLE_SPLIT },
        Variant { properties: "facing=south,style=link,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_link", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_LINK },
        Variant { properties: "facing=south,style=linkless,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_linkless", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_LINKLESS },
        Variant { properties: "facing=south,style=plain,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_plain", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_PLAIN },
        Variant { properties: "facing=south,style=screwlink,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_screwlink", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_SCREWLINK },
        Variant { properties: "facing=west,style=buffer,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_buffer", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_BUFFER },
        Variant { properties: "facing=west,style=buffer,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_buffer_flipped", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_BUFFER_FLIPPED },
        Variant { properties: "facing=west,style=knuckle,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_knuckle", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_KNUCKLE },
        Variant { properties: "facing=west,style=knuckle_split,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_knuckle_split", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_KNUCKLE_SPLIT },
        Variant { properties: "facing=west,style=link,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_link", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_LINK },
        Variant { properties: "facing=west,style=linkless,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_linkless", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_LINKLESS },
        Variant { properties: "facing=west,style=plain,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_plain", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_PLAIN },
        Variant { properties: "facing=west,style=screwlink,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_screwlink", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_SCREWLINK },
        Variant { properties: "facing=east,style=buffer,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_buffer_flipped", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_BUFFER_FLIPPED },
        Variant { properties: "facing=east,style=knuckle,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_knuckle", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_KNUCKLE },
        Variant { properties: "facing=east,style=knuckle,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_knuckle_flipped", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_KNUCKLE_FLIPPED },
        Variant { properties: "facing=east,style=knuckle_split,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_knuckle_split", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_KNUCKLE_SPLIT },
        Variant { properties: "facing=east,style=knuckle_split,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_knuckle_split_flipped", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_KNUCKLE_SPLIT_FLIPPED },
        Variant { properties: "facing=east,style=link,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_link", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_LINK },
        Variant { properties: "facing=east,style=link,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_link_flipped", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_LINK_FLIPPED },
        Variant { properties: "facing=east,style=linkless,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_linkless", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_LINKLESS },
        Variant { properties: "facing=east,style=linkless,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_linkless_flipped", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_LINKLESS_FLIPPED },
        Variant { properties: "facing=east,style=plain,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_plain", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_PLAIN },
        Variant { properties: "facing=east,style=plain,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_plain_flipped", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_PLAIN_FLIPPED },
        Variant { properties: "facing=east,style=screwlink,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_screwlink", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_SCREWLINK },
        Variant { properties: "facing=east,style=screwlink,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_screwlink_flipped", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_SCREWLINK_FLIPPED },
        Variant { properties: "facing=north,style=knuckle,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_knuckle_flipped", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_KNUCKLE_FLIPPED },
        Variant { properties: "facing=north,style=knuckle_split,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_knuckle_split_flipped", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_KNUCKLE_SPLIT_FLIPPED },
        Variant { properties: "facing=north,style=link,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_link_flipped", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_LINK_FLIPPED },
        Variant { properties: "facing=north,style=linkless,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_linkless_flipped", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_LINKLESS_FLIPPED },
        Variant { properties: "facing=north,style=plain,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_plain_flipped", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_PLAIN_FLIPPED },
        Variant { properties: "facing=north,style=screwlink,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_screwlink_flipped", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_SCREWLINK_FLIPPED },
        Variant { properties: "facing=south,style=buffer,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_buffer_flipped", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_BUFFER_FLIPPED },
        Variant { properties: "facing=south,style=knuckle,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_knuckle", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_KNUCKLE },
        Variant { properties: "facing=south,style=knuckle,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_knuckle_flipped", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_KNUCKLE_FLIPPED },
        Variant { properties: "facing=south,style=knuckle_split,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_knuckle_split", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_KNUCKLE_SPLIT },
        Variant { properties: "facing=south,style=knuckle_split,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_knuckle_split_flipped", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_KNUCKLE_SPLIT_FLIPPED },
        Variant { properties: "facing=south,style=link,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_link", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_LINK },
        Variant { properties: "facing=south,style=link,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_link_flipped", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_LINK_FLIPPED },
        Variant { properties: "facing=south,style=linkless,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_linkless", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_LINKLESS },
        Variant { properties: "facing=south,style=linkless,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_linkless_flipped", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_LINKLESS_FLIPPED },
        Variant { properties: "facing=south,style=plain,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_plain", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_PLAIN },
        Variant { properties: "facing=south,style=plain,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_plain_flipped", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_PLAIN_FLIPPED },
        Variant { properties: "facing=south,style=screwlink,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_screwlink", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_SCREWLINK },
        Variant { properties: "facing=south,style=screwlink,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_screwlink_flipped", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_SCREWLINK_FLIPPED },
        Variant { properties: "facing=west,style=buffer,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_buffer_flipped", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_BUFFER_FLIPPED },
        Variant { properties: "facing=west,style=knuckle,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_knuckle", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_KNUCKLE },
        Variant { properties: "facing=west,style=knuckle,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_knuckle_flipped", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_KNUCKLE_FLIPPED },
        Variant { properties: "facing=west,style=knuckle_split,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_knuckle_split", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_KNUCKLE_SPLIT },
        Variant { properties: "facing=west,style=knuckle_split,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_knuckle_split_flipped", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_KNUCKLE_SPLIT_FLIPPED },
        Variant { properties: "facing=west,style=link,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_link", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_LINK },
        Variant { properties: "facing=west,style=link,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_link_flipped", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_LINK_FLIPPED },
        Variant { properties: "facing=west,style=linkless,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_linkless", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_LINKLESS },
        Variant { properties: "facing=west,style=linkless,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_linkless_flipped", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_LINKLESS_FLIPPED },
        Variant { properties: "facing=west,style=plain,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_plain", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_PLAIN },
        Variant { properties: "facing=west,style=plain,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_plain_flipped", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_PLAIN_FLIPPED },
        Variant { properties: "facing=west,style=screwlink,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_screwlink", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_SCREWLINK },
        Variant { properties: "facing=west,style=screwlink,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_screwlink_flipped", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_SCREWLINK_FLIPPED },
        Variant { properties: "facing=east,style=knuckle,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_knuckle_flipped", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_KNUCKLE_FLIPPED },
        Variant { properties: "facing=east,style=knuckle_split,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_knuckle_split_flipped", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_KNUCKLE_SPLIT_FLIPPED },
        Variant { properties: "facing=east,style=link,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_link_flipped", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_LINK_FLIPPED },
        Variant { properties: "facing=east,style=linkless,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_linkless_flipped", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_LINKLESS_FLIPPED },
        Variant { properties: "facing=east,style=plain,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_plain_flipped", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_PLAIN_FLIPPED },
        Variant { properties: "facing=east,style=screwlink,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_screwlink_flipped", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_SCREWLINK_FLIPPED },
        Variant { properties: "facing=south,style=knuckle,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_knuckle_flipped", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_KNUCKLE_FLIPPED },
        Variant { properties: "facing=south,style=knuckle_split,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_knuckle_split_flipped", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_KNUCKLE_SPLIT_FLIPPED },
        Variant { properties: "facing=south,style=link,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_link_flipped", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_LINK_FLIPPED },
        Variant { properties: "facing=south,style=linkless,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_linkless_flipped", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_LINKLESS_FLIPPED },
        Variant { properties: "facing=south,style=plain,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_plain_flipped", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_PLAIN_FLIPPED },
        Variant { properties: "facing=south,style=screwlink,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_screwlink_flipped", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_SCREWLINK_FLIPPED },
        Variant { properties: "facing=west,style=knuckle,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_knuckle_flipped", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_KNUCKLE_FLIPPED },
        Variant { properties: "facing=west,style=knuckle_split,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_knuckle_split_flipped", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_KNUCKLE_SPLIT_FLIPPED },
        Variant { properties: "facing=west,style=link,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_link_flipped", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_LINK_FLIPPED },
        Variant { properties: "facing=west,style=linkless,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_linkless_flipped", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_LINKLESS_FLIPPED },
        Variant { properties: "facing=west,style=plain,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_plain_flipped", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_PLAIN_FLIPPED },
        Variant { properties: "facing=west,style=screwlink,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_screwlink_flipped", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_SCREWLINK_FLIPPED },
    ] },
    BlockDef { id: "railways:copycat_headstock_bars", name: "Copycat Headstock Bars", item: None, kind: Kind::Decoration, states: &[
        Variant { properties: "facing=north,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_bars", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_BARS },
        Variant { properties: "facing=east,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_bars", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_BARS },
        Variant { properties: "facing=north,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_bars", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_BARS },
        Variant { properties: "facing=north,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_bars_flipped", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_BARS_FLIPPED },
        Variant { properties: "facing=south,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_bars", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_BARS },
        Variant { properties: "facing=west,upside_down=false,waterlogged=false", model: "railways:block/hardware/copycat_headstock_bars", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_BARS },
        Variant { properties: "facing=east,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_bars", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_BARS },
        Variant { properties: "facing=east,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_bars_flipped", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_BARS_FLIPPED },
        Variant { properties: "facing=north,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_bars_flipped", x: 0, y: 0, shape: COPYCAT_HEADSTOCK_BARS_FLIPPED },
        Variant { properties: "facing=south,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_bars", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_BARS },
        Variant { properties: "facing=south,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_bars_flipped", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_BARS_FLIPPED },
        Variant { properties: "facing=west,upside_down=false,waterlogged=true", model: "railways:block/hardware/copycat_headstock_bars", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_BARS },
        Variant { properties: "facing=west,upside_down=true,waterlogged=false", model: "railways:block/hardware/copycat_headstock_bars_flipped", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_BARS_FLIPPED },
        Variant { properties: "facing=east,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_bars_flipped", x: 0, y: 90, shape: COPYCAT_HEADSTOCK_BARS_FLIPPED },
        Variant { properties: "facing=south,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_bars_flipped", x: 0, y: 180, shape: COPYCAT_HEADSTOCK_BARS_FLIPPED },
        Variant { properties: "facing=west,upside_down=true,waterlogged=true", model: "railways:block/hardware/copycat_headstock_bars_flipped", x: 0, y: 270, shape: COPYCAT_HEADSTOCK_BARS_FLIPPED },
    ] },
    BlockDef { id: "railways:doubleaxle_bogey", name: "Double Axle Bogey", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/doubleaxle_bogey", x: 0, y: 0, shape: DOUBLEAXLE_BOGEY },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/doubleaxle_bogey", x: 0, y: 90, shape: DOUBLEAXLE_BOGEY },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/doubleaxle_bogey", x: 0, y: 0, shape: DOUBLEAXLE_BOGEY },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/doubleaxle_bogey", x: 0, y: 90, shape: DOUBLEAXLE_BOGEY },
    ] },
    BlockDef { id: "railways:headstock", name: "Headstock", item: Some("railways:wooden_headstock"), kind: Kind::Decoration, states: &[
        Variant { properties: "facing=north,style=buffer,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_buffer", x: 0, y: 0, shape: HEADSTOCK_BUFFER },
        Variant { properties: "facing=east,style=buffer,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_buffer", x: 0, y: 90, shape: HEADSTOCK_BUFFER },
        Variant { properties: "facing=north,style=buffer,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_buffer", x: 0, y: 0, shape: HEADSTOCK_BUFFER },
        Variant { properties: "facing=north,style=buffer,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_buffer_flipped", x: 0, y: 0, shape: HEADSTOCK_BUFFER_FLIPPED },
        Variant { properties: "facing=north,style=knuckle,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_knuckle", x: 0, y: 0, shape: HEADSTOCK_KNUCKLE },
        Variant { properties: "facing=north,style=knuckle_split,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_knuckle_split", x: 0, y: 0, shape: HEADSTOCK_KNUCKLE_SPLIT },
        Variant { properties: "facing=north,style=link,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_link", x: 0, y: 0, shape: HEADSTOCK_LINK },
        Variant { properties: "facing=north,style=linkless,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_linkless", x: 0, y: 0, shape: HEADSTOCK_LINKLESS },
        Variant { properties: "facing=north,style=plain,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_plain", x: 0, y: 0, shape: HEADSTOCK_PLAIN },
        Variant { properties: "facing=north,style=screwlink,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_screwlink", x: 0, y: 0, shape: HEADSTOCK_SCREWLINK },
        Variant { properties: "facing=south,style=buffer,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_buffer", x: 0, y: 180, shape: HEADSTOCK_BUFFER },
        Variant { properties: "facing=west,style=buffer,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_buffer", x: 0, y: 270, shape: HEADSTOCK_BUFFER },
        Variant { properties: "facing=east,style=buffer,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_buffer", x: 0, y: 90, shape: HEADSTOCK_BUFFER },
        Variant { properties: "facing=east,style=buffer,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_buffer_flipped", x: 0, y: 90, shape: HEADSTOCK_BUFFER_FLIPPED },
        Variant { properties: "facing=east,style=knuckle,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_knuckle", x: 0, y: 90, shape: HEADSTOCK_KNUCKLE },
        Variant { properties: "facing=east,style=knuckle_split,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_knuckle_split", x: 0, y: 90, shape: HEADSTOCK_KNUCKLE_SPLIT },
        Variant { properties: "facing=east,style=link,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_link", x: 0, y: 90, shape: HEADSTOCK_LINK },
        Variant { properties: "facing=east,style=linkless,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_linkless", x: 0, y: 90, shape: HEADSTOCK_LINKLESS },
        Variant { properties: "facing=east,style=plain,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_plain", x: 0, y: 90, shape: HEADSTOCK_PLAIN },
        Variant { properties: "facing=east,style=screwlink,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_screwlink", x: 0, y: 90, shape: HEADSTOCK_SCREWLINK },
        Variant { properties: "facing=north,style=buffer,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_buffer_flipped", x: 0, y: 0, shape: HEADSTOCK_BUFFER_FLIPPED },
        Variant { properties: "facing=north,style=knuckle,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_knuckle", x: 0, y: 0, shape: HEADSTOCK_KNUCKLE },
        Variant { properties: "facing=north,style=knuckle,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_knuckle_flipped", x: 0, y: 0, shape: HEADSTOCK_KNUCKLE_FLIPPED },
        Variant { properties: "facing=north,style=knuckle_split,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_knuckle_split", x: 0, y: 0, shape: HEADSTOCK_KNUCKLE_SPLIT },
        Variant { properties: "facing=north,style=knuckle_split,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_knuckle_split_flipped", x: 0, y: 0, shape: HEADSTOCK_KNUCKLE_SPLIT_FLIPPED },
        Variant { properties: "facing=north,style=link,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_link", x: 0, y: 0, shape: HEADSTOCK_LINK },
        Variant { properties: "facing=north,style=link,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_link_flipped", x: 0, y: 0, shape: HEADSTOCK_LINK_FLIPPED },
        Variant { properties: "facing=north,style=linkless,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_linkless", x: 0, y: 0, shape: HEADSTOCK_LINKLESS },
        Variant { properties: "facing=north,style=linkless,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_linkless_flipped", x: 0, y: 0, shape: HEADSTOCK_LINKLESS_FLIPPED },
        Variant { properties: "facing=north,style=plain,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_plain", x: 0, y: 0, shape: HEADSTOCK_PLAIN },
        Variant { properties: "facing=north,style=plain,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_plain_flipped", x: 0, y: 0, shape: HEADSTOCK_PLAIN_FLIPPED },
        Variant { properties: "facing=north,style=screwlink,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_screwlink", x: 0, y: 0, shape: HEADSTOCK_SCREWLINK },
        Variant { properties: "facing=north,style=screwlink,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_screwlink_flipped", x: 0, y: 0, shape: HEADSTOCK_SCREWLINK_FLIPPED },
        Variant { properties: "facing=south,style=buffer,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_buffer", x: 0, y: 180, shape: HEADSTOCK_BUFFER },
        Variant { properties: "facing=south,style=buffer,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_buffer_flipped", x: 0, y: 180, shape: HEADSTOCK_BUFFER_FLIPPED },
        Variant { properties: "facing=south,style=knuckle,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_knuckle", x: 0, y: 180, shape: HEADSTOCK_KNUCKLE },
        Variant { properties: "facing=south,style=knuckle_split,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_knuckle_split", x: 0, y: 180, shape: HEADSTOCK_KNUCKLE_SPLIT },
        Variant { properties: "facing=south,style=link,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_link", x: 0, y: 180, shape: HEADSTOCK_LINK },
        Variant { properties: "facing=south,style=linkless,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_linkless", x: 0, y: 180, shape: HEADSTOCK_LINKLESS },
        Variant { properties: "facing=south,style=plain,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_plain", x: 0, y: 180, shape: HEADSTOCK_PLAIN },
        Variant { properties: "facing=south,style=screwlink,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_screwlink", x: 0, y: 180, shape: HEADSTOCK_SCREWLINK },
        Variant { properties: "facing=west,style=buffer,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_buffer", x: 0, y: 270, shape: HEADSTOCK_BUFFER },
        Variant { properties: "facing=west,style=buffer,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_buffer_flipped", x: 0, y: 270, shape: HEADSTOCK_BUFFER_FLIPPED },
        Variant { properties: "facing=west,style=knuckle,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_knuckle", x: 0, y: 270, shape: HEADSTOCK_KNUCKLE },
        Variant { properties: "facing=west,style=knuckle_split,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_knuckle_split", x: 0, y: 270, shape: HEADSTOCK_KNUCKLE_SPLIT },
        Variant { properties: "facing=west,style=link,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_link", x: 0, y: 270, shape: HEADSTOCK_LINK },
        Variant { properties: "facing=west,style=linkless,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_linkless", x: 0, y: 270, shape: HEADSTOCK_LINKLESS },
        Variant { properties: "facing=west,style=plain,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_plain", x: 0, y: 270, shape: HEADSTOCK_PLAIN },
        Variant { properties: "facing=west,style=screwlink,upside_down=false,waterlogged=false", model: "railways:block/hardware/headstock_screwlink", x: 0, y: 270, shape: HEADSTOCK_SCREWLINK },
        Variant { properties: "facing=east,style=buffer,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_buffer_flipped", x: 0, y: 90, shape: HEADSTOCK_BUFFER_FLIPPED },
        Variant { properties: "facing=east,style=knuckle,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_knuckle", x: 0, y: 90, shape: HEADSTOCK_KNUCKLE },
        Variant { properties: "facing=east,style=knuckle,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_knuckle_flipped", x: 0, y: 90, shape: HEADSTOCK_KNUCKLE_FLIPPED },
        Variant { properties: "facing=east,style=knuckle_split,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_knuckle_split", x: 0, y: 90, shape: HEADSTOCK_KNUCKLE_SPLIT },
        Variant { properties: "facing=east,style=knuckle_split,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_knuckle_split_flipped", x: 0, y: 90, shape: HEADSTOCK_KNUCKLE_SPLIT_FLIPPED },
        Variant { properties: "facing=east,style=link,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_link", x: 0, y: 90, shape: HEADSTOCK_LINK },
        Variant { properties: "facing=east,style=link,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_link_flipped", x: 0, y: 90, shape: HEADSTOCK_LINK_FLIPPED },
        Variant { properties: "facing=east,style=linkless,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_linkless", x: 0, y: 90, shape: HEADSTOCK_LINKLESS },
        Variant { properties: "facing=east,style=linkless,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_linkless_flipped", x: 0, y: 90, shape: HEADSTOCK_LINKLESS_FLIPPED },
        Variant { properties: "facing=east,style=plain,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_plain", x: 0, y: 90, shape: HEADSTOCK_PLAIN },
        Variant { properties: "facing=east,style=plain,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_plain_flipped", x: 0, y: 90, shape: HEADSTOCK_PLAIN_FLIPPED },
        Variant { properties: "facing=east,style=screwlink,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_screwlink", x: 0, y: 90, shape: HEADSTOCK_SCREWLINK },
        Variant { properties: "facing=east,style=screwlink,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_screwlink_flipped", x: 0, y: 90, shape: HEADSTOCK_SCREWLINK_FLIPPED },
        Variant { properties: "facing=north,style=knuckle,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_knuckle_flipped", x: 0, y: 0, shape: HEADSTOCK_KNUCKLE_FLIPPED },
        Variant { properties: "facing=north,style=knuckle_split,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_knuckle_split_flipped", x: 0, y: 0, shape: HEADSTOCK_KNUCKLE_SPLIT_FLIPPED },
        Variant { properties: "facing=north,style=link,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_link_flipped", x: 0, y: 0, shape: HEADSTOCK_LINK_FLIPPED },
        Variant { properties: "facing=north,style=linkless,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_linkless_flipped", x: 0, y: 0, shape: HEADSTOCK_LINKLESS_FLIPPED },
        Variant { properties: "facing=north,style=plain,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_plain_flipped", x: 0, y: 0, shape: HEADSTOCK_PLAIN_FLIPPED },
        Variant { properties: "facing=north,style=screwlink,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_screwlink_flipped", x: 0, y: 0, shape: HEADSTOCK_SCREWLINK_FLIPPED },
        Variant { properties: "facing=south,style=buffer,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_buffer_flipped", x: 0, y: 180, shape: HEADSTOCK_BUFFER_FLIPPED },
        Variant { properties: "facing=south,style=knuckle,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_knuckle", x: 0, y: 180, shape: HEADSTOCK_KNUCKLE },
        Variant { properties: "facing=south,style=knuckle,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_knuckle_flipped", x: 0, y: 180, shape: HEADSTOCK_KNUCKLE_FLIPPED },
        Variant { properties: "facing=south,style=knuckle_split,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_knuckle_split", x: 0, y: 180, shape: HEADSTOCK_KNUCKLE_SPLIT },
        Variant { properties: "facing=south,style=knuckle_split,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_knuckle_split_flipped", x: 0, y: 180, shape: HEADSTOCK_KNUCKLE_SPLIT_FLIPPED },
        Variant { properties: "facing=south,style=link,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_link", x: 0, y: 180, shape: HEADSTOCK_LINK },
        Variant { properties: "facing=south,style=link,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_link_flipped", x: 0, y: 180, shape: HEADSTOCK_LINK_FLIPPED },
        Variant { properties: "facing=south,style=linkless,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_linkless", x: 0, y: 180, shape: HEADSTOCK_LINKLESS },
        Variant { properties: "facing=south,style=linkless,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_linkless_flipped", x: 0, y: 180, shape: HEADSTOCK_LINKLESS_FLIPPED },
        Variant { properties: "facing=south,style=plain,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_plain", x: 0, y: 180, shape: HEADSTOCK_PLAIN },
        Variant { properties: "facing=south,style=plain,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_plain_flipped", x: 0, y: 180, shape: HEADSTOCK_PLAIN_FLIPPED },
        Variant { properties: "facing=south,style=screwlink,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_screwlink", x: 0, y: 180, shape: HEADSTOCK_SCREWLINK },
        Variant { properties: "facing=south,style=screwlink,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_screwlink_flipped", x: 0, y: 180, shape: HEADSTOCK_SCREWLINK_FLIPPED },
        Variant { properties: "facing=west,style=buffer,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_buffer_flipped", x: 0, y: 270, shape: HEADSTOCK_BUFFER_FLIPPED },
        Variant { properties: "facing=west,style=knuckle,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_knuckle", x: 0, y: 270, shape: HEADSTOCK_KNUCKLE },
        Variant { properties: "facing=west,style=knuckle,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_knuckle_flipped", x: 0, y: 270, shape: HEADSTOCK_KNUCKLE_FLIPPED },
        Variant { properties: "facing=west,style=knuckle_split,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_knuckle_split", x: 0, y: 270, shape: HEADSTOCK_KNUCKLE_SPLIT },
        Variant { properties: "facing=west,style=knuckle_split,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_knuckle_split_flipped", x: 0, y: 270, shape: HEADSTOCK_KNUCKLE_SPLIT_FLIPPED },
        Variant { properties: "facing=west,style=link,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_link", x: 0, y: 270, shape: HEADSTOCK_LINK },
        Variant { properties: "facing=west,style=link,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_link_flipped", x: 0, y: 270, shape: HEADSTOCK_LINK_FLIPPED },
        Variant { properties: "facing=west,style=linkless,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_linkless", x: 0, y: 270, shape: HEADSTOCK_LINKLESS },
        Variant { properties: "facing=west,style=linkless,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_linkless_flipped", x: 0, y: 270, shape: HEADSTOCK_LINKLESS_FLIPPED },
        Variant { properties: "facing=west,style=plain,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_plain", x: 0, y: 270, shape: HEADSTOCK_PLAIN },
        Variant { properties: "facing=west,style=plain,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_plain_flipped", x: 0, y: 270, shape: HEADSTOCK_PLAIN_FLIPPED },
        Variant { properties: "facing=west,style=screwlink,upside_down=false,waterlogged=true", model: "railways:block/hardware/headstock_screwlink", x: 0, y: 270, shape: HEADSTOCK_SCREWLINK },
        Variant { properties: "facing=west,style=screwlink,upside_down=true,waterlogged=false", model: "railways:block/hardware/headstock_screwlink_flipped", x: 0, y: 270, shape: HEADSTOCK_SCREWLINK_FLIPPED },
        Variant { properties: "facing=east,style=knuckle,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_knuckle_flipped", x: 0, y: 90, shape: HEADSTOCK_KNUCKLE_FLIPPED },
        Variant { properties: "facing=east,style=knuckle_split,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_knuckle_split_flipped", x: 0, y: 90, shape: HEADSTOCK_KNUCKLE_SPLIT_FLIPPED },
        Variant { properties: "facing=east,style=link,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_link_flipped", x: 0, y: 90, shape: HEADSTOCK_LINK_FLIPPED },
        Variant { properties: "facing=east,style=linkless,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_linkless_flipped", x: 0, y: 90, shape: HEADSTOCK_LINKLESS_FLIPPED },
        Variant { properties: "facing=east,style=plain,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_plain_flipped", x: 0, y: 90, shape: HEADSTOCK_PLAIN_FLIPPED },
        Variant { properties: "facing=east,style=screwlink,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_screwlink_flipped", x: 0, y: 90, shape: HEADSTOCK_SCREWLINK_FLIPPED },
        Variant { properties: "facing=south,style=knuckle,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_knuckle_flipped", x: 0, y: 180, shape: HEADSTOCK_KNUCKLE_FLIPPED },
        Variant { properties: "facing=south,style=knuckle_split,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_knuckle_split_flipped", x: 0, y: 180, shape: HEADSTOCK_KNUCKLE_SPLIT_FLIPPED },
        Variant { properties: "facing=south,style=link,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_link_flipped", x: 0, y: 180, shape: HEADSTOCK_LINK_FLIPPED },
        Variant { properties: "facing=south,style=linkless,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_linkless_flipped", x: 0, y: 180, shape: HEADSTOCK_LINKLESS_FLIPPED },
        Variant { properties: "facing=south,style=plain,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_plain_flipped", x: 0, y: 180, shape: HEADSTOCK_PLAIN_FLIPPED },
        Variant { properties: "facing=south,style=screwlink,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_screwlink_flipped", x: 0, y: 180, shape: HEADSTOCK_SCREWLINK_FLIPPED },
        Variant { properties: "facing=west,style=knuckle,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_knuckle_flipped", x: 0, y: 270, shape: HEADSTOCK_KNUCKLE_FLIPPED },
        Variant { properties: "facing=west,style=knuckle_split,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_knuckle_split_flipped", x: 0, y: 270, shape: HEADSTOCK_KNUCKLE_SPLIT_FLIPPED },
        Variant { properties: "facing=west,style=link,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_link_flipped", x: 0, y: 270, shape: HEADSTOCK_LINK_FLIPPED },
        Variant { properties: "facing=west,style=linkless,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_linkless_flipped", x: 0, y: 270, shape: HEADSTOCK_LINKLESS_FLIPPED },
        Variant { properties: "facing=west,style=plain,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_plain_flipped", x: 0, y: 270, shape: HEADSTOCK_PLAIN_FLIPPED },
        Variant { properties: "facing=west,style=screwlink,upside_down=true,waterlogged=true", model: "railways:block/hardware/headstock_screwlink_flipped", x: 0, y: 270, shape: HEADSTOCK_SCREWLINK_FLIPPED },
    ] },
    BlockDef { id: "railways:invisible_bogey", name: "Invisible Bogey", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "minecraft:block/air", x: 0, y: 0, shape: &[] },
        Variant { properties: "axis=x,waterlogged=false", model: "minecraft:block/air", x: 0, y: 90, shape: &[] },
        Variant { properties: "axis=z,waterlogged=true", model: "minecraft:block/air", x: 0, y: 0, shape: &[] },
        Variant { properties: "axis=x,waterlogged=true", model: "minecraft:block/air", x: 0, y: 90, shape: &[] },
    ] },
    BlockDef { id: "railways:invisible_mono_bogey", name: "Invisible Mono Bogey", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,upside_down=false,waterlogged=false", model: "minecraft:block/air", x: 0, y: 0, shape: &[] },
        Variant { properties: "axis=x,upside_down=false,waterlogged=false", model: "minecraft:block/air", x: 0, y: 90, shape: &[] },
        Variant { properties: "axis=z,upside_down=false,waterlogged=true", model: "minecraft:block/air", x: 0, y: 0, shape: &[] },
        Variant { properties: "axis=z,upside_down=true,waterlogged=false", model: "minecraft:block/air", x: 0, y: 0, shape: &[] },
        Variant { properties: "axis=x,upside_down=false,waterlogged=true", model: "minecraft:block/air", x: 0, y: 90, shape: &[] },
        Variant { properties: "axis=x,upside_down=true,waterlogged=false", model: "minecraft:block/air", x: 0, y: 90, shape: &[] },
        Variant { properties: "axis=z,upside_down=true,waterlogged=true", model: "minecraft:block/air", x: 0, y: 0, shape: &[] },
        Variant { properties: "axis=x,upside_down=true,waterlogged=true", model: "minecraft:block/air", x: 0, y: 90, shape: &[] },
    ] },
    BlockDef { id: "railways:large_create_styled_0_10_0", name: "Large Create Styled 0-10-0", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/large_create_styled_0_10_0", x: 0, y: 0, shape: LARGE_CREATE_STYLED_0_10_0 },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/large_create_styled_0_10_0", x: 0, y: 90, shape: LARGE_CREATE_STYLED_0_10_0 },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/large_create_styled_0_10_0", x: 0, y: 0, shape: LARGE_CREATE_STYLED_0_10_0 },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/large_create_styled_0_10_0", x: 0, y: 90, shape: LARGE_CREATE_STYLED_0_10_0 },
    ] },
    BlockDef { id: "railways:large_create_styled_0_12_0", name: "Large Create Styled 0-12-0", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/large_create_styled_0_12_0", x: 0, y: 0, shape: LARGE_CREATE_STYLED_0_12_0 },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/large_create_styled_0_12_0", x: 0, y: 90, shape: LARGE_CREATE_STYLED_0_12_0 },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/large_create_styled_0_12_0", x: 0, y: 0, shape: LARGE_CREATE_STYLED_0_12_0 },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/large_create_styled_0_12_0", x: 0, y: 90, shape: LARGE_CREATE_STYLED_0_12_0 },
    ] },
    BlockDef { id: "railways:large_create_styled_0_4_0", name: "Large Create Styled 0-4-0", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/large_create_styled_0_4_0", x: 0, y: 0, shape: LARGE_CREATE_STYLED_0_4_0 },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/large_create_styled_0_4_0", x: 0, y: 90, shape: LARGE_CREATE_STYLED_0_4_0 },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/large_create_styled_0_4_0", x: 0, y: 0, shape: LARGE_CREATE_STYLED_0_4_0 },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/large_create_styled_0_4_0", x: 0, y: 90, shape: LARGE_CREATE_STYLED_0_4_0 },
    ] },
    BlockDef { id: "railways:large_create_styled_0_6_0", name: "Large Create Styled 0-6-0", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/large_create_styled_0_6_0", x: 0, y: 0, shape: LARGE_CREATE_STYLED_0_6_0 },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/large_create_styled_0_6_0", x: 0, y: 90, shape: LARGE_CREATE_STYLED_0_6_0 },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/large_create_styled_0_6_0", x: 0, y: 0, shape: LARGE_CREATE_STYLED_0_6_0 },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/large_create_styled_0_6_0", x: 0, y: 90, shape: LARGE_CREATE_STYLED_0_6_0 },
    ] },
    BlockDef { id: "railways:large_create_styled_0_8_0", name: "Large Create Styled 0-8-0", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/large_create_styled_0_8_0", x: 0, y: 0, shape: LARGE_CREATE_STYLED_0_8_0 },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/large_create_styled_0_8_0", x: 0, y: 90, shape: LARGE_CREATE_STYLED_0_8_0 },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/large_create_styled_0_8_0", x: 0, y: 0, shape: LARGE_CREATE_STYLED_0_8_0 },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/large_create_styled_0_8_0", x: 0, y: 90, shape: LARGE_CREATE_STYLED_0_8_0 },
    ] },
    BlockDef { id: "railways:large_platform_doubleaxle_bogey", name: "Large Platform Double Axle Bogey", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/large_platform_doubleaxle_bogey", x: 0, y: 0, shape: LARGE_PLATFORM_DOUBLEAXLE_BOGEY },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/large_platform_doubleaxle_bogey", x: 0, y: 90, shape: LARGE_PLATFORM_DOUBLEAXLE_BOGEY },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/large_platform_doubleaxle_bogey", x: 0, y: 0, shape: LARGE_PLATFORM_DOUBLEAXLE_BOGEY },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/large_platform_doubleaxle_bogey", x: 0, y: 90, shape: LARGE_PLATFORM_DOUBLEAXLE_BOGEY },
    ] },
    BlockDef { id: "railways:link_and_pin", name: "Deco Coupler", item: Some("railways:link_and_pin"), kind: Kind::Decoration, states: &[
        Variant { properties: "facing=north,style=link,waterlogged=false", model: "railways:block/hardware/link_and_pin_link", x: 0, y: 0, shape: LINK_AND_PIN_LINK },
        Variant { properties: "facing=east,style=link,waterlogged=false", model: "railways:block/hardware/link_and_pin_link", x: 0, y: 90, shape: LINK_AND_PIN_LINK },
        Variant { properties: "facing=north,style=knuckle,waterlogged=false", model: "railways:block/hardware/link_and_pin_knuckle", x: 0, y: 0, shape: LINK_AND_PIN_KNUCKLE },
        Variant { properties: "facing=north,style=knuckle_split,waterlogged=false", model: "railways:block/hardware/link_and_pin_knuckle_split", x: 0, y: 0, shape: LINK_AND_PIN_KNUCKLE_SPLIT },
        Variant { properties: "facing=north,style=link,waterlogged=true", model: "railways:block/hardware/link_and_pin_link", x: 0, y: 0, shape: LINK_AND_PIN_LINK },
        Variant { properties: "facing=north,style=linkless,waterlogged=false", model: "railways:block/hardware/link_and_pin_linkless", x: 0, y: 0, shape: LINK_AND_PIN_LINKLESS },
        Variant { properties: "facing=north,style=screwlink,waterlogged=false", model: "railways:block/hardware/link_and_pin_screwlink", x: 0, y: 0, shape: LINK_AND_PIN_SCREWLINK },
        Variant { properties: "facing=south,style=link,waterlogged=false", model: "railways:block/hardware/link_and_pin_link", x: 0, y: 180, shape: LINK_AND_PIN_LINK },
        Variant { properties: "facing=west,style=link,waterlogged=false", model: "railways:block/hardware/link_and_pin_link", x: 0, y: 270, shape: LINK_AND_PIN_LINK },
        Variant { properties: "facing=east,style=knuckle,waterlogged=false", model: "railways:block/hardware/link_and_pin_knuckle", x: 0, y: 90, shape: LINK_AND_PIN_KNUCKLE },
        Variant { properties: "facing=east,style=knuckle_split,waterlogged=false", model: "railways:block/hardware/link_and_pin_knuckle_split", x: 0, y: 90, shape: LINK_AND_PIN_KNUCKLE_SPLIT },
        Variant { properties: "facing=east,style=link,waterlogged=true", model: "railways:block/hardware/link_and_pin_link", x: 0, y: 90, shape: LINK_AND_PIN_LINK },
        Variant { properties: "facing=east,style=linkless,waterlogged=false", model: "railways:block/hardware/link_and_pin_linkless", x: 0, y: 90, shape: LINK_AND_PIN_LINKLESS },
        Variant { properties: "facing=east,style=screwlink,waterlogged=false", model: "railways:block/hardware/link_and_pin_screwlink", x: 0, y: 90, shape: LINK_AND_PIN_SCREWLINK },
        Variant { properties: "facing=north,style=knuckle,waterlogged=true", model: "railways:block/hardware/link_and_pin_knuckle", x: 0, y: 0, shape: LINK_AND_PIN_KNUCKLE },
        Variant { properties: "facing=north,style=knuckle_split,waterlogged=true", model: "railways:block/hardware/link_and_pin_knuckle_split", x: 0, y: 0, shape: LINK_AND_PIN_KNUCKLE_SPLIT },
        Variant { properties: "facing=north,style=linkless,waterlogged=true", model: "railways:block/hardware/link_and_pin_linkless", x: 0, y: 0, shape: LINK_AND_PIN_LINKLESS },
        Variant { properties: "facing=north,style=screwlink,waterlogged=true", model: "railways:block/hardware/link_and_pin_screwlink", x: 0, y: 0, shape: LINK_AND_PIN_SCREWLINK },
        Variant { properties: "facing=south,style=knuckle,waterlogged=false", model: "railways:block/hardware/link_and_pin_knuckle", x: 0, y: 180, shape: LINK_AND_PIN_KNUCKLE },
        Variant { properties: "facing=south,style=knuckle_split,waterlogged=false", model: "railways:block/hardware/link_and_pin_knuckle_split", x: 0, y: 180, shape: LINK_AND_PIN_KNUCKLE_SPLIT },
        Variant { properties: "facing=south,style=link,waterlogged=true", model: "railways:block/hardware/link_and_pin_link", x: 0, y: 180, shape: LINK_AND_PIN_LINK },
        Variant { properties: "facing=south,style=linkless,waterlogged=false", model: "railways:block/hardware/link_and_pin_linkless", x: 0, y: 180, shape: LINK_AND_PIN_LINKLESS },
        Variant { properties: "facing=south,style=screwlink,waterlogged=false", model: "railways:block/hardware/link_and_pin_screwlink", x: 0, y: 180, shape: LINK_AND_PIN_SCREWLINK },
        Variant { properties: "facing=west,style=knuckle,waterlogged=false", model: "railways:block/hardware/link_and_pin_knuckle", x: 0, y: 270, shape: LINK_AND_PIN_KNUCKLE },
        Variant { properties: "facing=west,style=knuckle_split,waterlogged=false", model: "railways:block/hardware/link_and_pin_knuckle_split", x: 0, y: 270, shape: LINK_AND_PIN_KNUCKLE_SPLIT },
        Variant { properties: "facing=west,style=link,waterlogged=true", model: "railways:block/hardware/link_and_pin_link", x: 0, y: 270, shape: LINK_AND_PIN_LINK },
        Variant { properties: "facing=west,style=linkless,waterlogged=false", model: "railways:block/hardware/link_and_pin_linkless", x: 0, y: 270, shape: LINK_AND_PIN_LINKLESS },
        Variant { properties: "facing=west,style=screwlink,waterlogged=false", model: "railways:block/hardware/link_and_pin_screwlink", x: 0, y: 270, shape: LINK_AND_PIN_SCREWLINK },
        Variant { properties: "facing=east,style=knuckle,waterlogged=true", model: "railways:block/hardware/link_and_pin_knuckle", x: 0, y: 90, shape: LINK_AND_PIN_KNUCKLE },
        Variant { properties: "facing=east,style=knuckle_split,waterlogged=true", model: "railways:block/hardware/link_and_pin_knuckle_split", x: 0, y: 90, shape: LINK_AND_PIN_KNUCKLE_SPLIT },
        Variant { properties: "facing=east,style=linkless,waterlogged=true", model: "railways:block/hardware/link_and_pin_linkless", x: 0, y: 90, shape: LINK_AND_PIN_LINKLESS },
        Variant { properties: "facing=east,style=screwlink,waterlogged=true", model: "railways:block/hardware/link_and_pin_screwlink", x: 0, y: 90, shape: LINK_AND_PIN_SCREWLINK },
        Variant { properties: "facing=south,style=knuckle,waterlogged=true", model: "railways:block/hardware/link_and_pin_knuckle", x: 0, y: 180, shape: LINK_AND_PIN_KNUCKLE },
        Variant { properties: "facing=south,style=knuckle_split,waterlogged=true", model: "railways:block/hardware/link_and_pin_knuckle_split", x: 0, y: 180, shape: LINK_AND_PIN_KNUCKLE_SPLIT },
        Variant { properties: "facing=south,style=linkless,waterlogged=true", model: "railways:block/hardware/link_and_pin_linkless", x: 0, y: 180, shape: LINK_AND_PIN_LINKLESS },
        Variant { properties: "facing=south,style=screwlink,waterlogged=true", model: "railways:block/hardware/link_and_pin_screwlink", x: 0, y: 180, shape: LINK_AND_PIN_SCREWLINK },
        Variant { properties: "facing=west,style=knuckle,waterlogged=true", model: "railways:block/hardware/link_and_pin_knuckle", x: 0, y: 270, shape: LINK_AND_PIN_KNUCKLE },
        Variant { properties: "facing=west,style=knuckle_split,waterlogged=true", model: "railways:block/hardware/link_and_pin_knuckle_split", x: 0, y: 270, shape: LINK_AND_PIN_KNUCKLE_SPLIT },
        Variant { properties: "facing=west,style=linkless,waterlogged=true", model: "railways:block/hardware/link_and_pin_linkless", x: 0, y: 270, shape: LINK_AND_PIN_LINKLESS },
        Variant { properties: "facing=west,style=screwlink,waterlogged=true", model: "railways:block/hardware/link_and_pin_screwlink", x: 0, y: 270, shape: LINK_AND_PIN_SCREWLINK },
    ] },
    BlockDef { id: "railways:medium_2_0_2_trailing", name: "Medium 2-0-2 Trailing Bogey", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/medium_2_0_2_trailing", x: 0, y: 0, shape: MEDIUM_2_0_2_TRAILING },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/medium_2_0_2_trailing", x: 0, y: 90, shape: MEDIUM_2_0_2_TRAILING },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/medium_2_0_2_trailing", x: 0, y: 0, shape: MEDIUM_2_0_2_TRAILING },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/medium_2_0_2_trailing", x: 0, y: 90, shape: MEDIUM_2_0_2_TRAILING },
    ] },
    BlockDef { id: "railways:medium_4_0_4_trailing", name: "Medium 4-0-4 Trailing Bogey", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/medium_4_0_4_trailing", x: 0, y: 0, shape: MEDIUM_4_0_4_TRAILING },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/medium_4_0_4_trailing", x: 0, y: 90, shape: MEDIUM_4_0_4_TRAILING },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/medium_4_0_4_trailing", x: 0, y: 0, shape: MEDIUM_4_0_4_TRAILING },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/medium_4_0_4_trailing", x: 0, y: 90, shape: MEDIUM_4_0_4_TRAILING },
    ] },
    BlockDef { id: "railways:medium_bogey", name: "Medium Bogey", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/medium_bogey", x: 0, y: 0, shape: MEDIUM_BOGEY },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/medium_bogey", x: 0, y: 90, shape: MEDIUM_BOGEY },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/medium_bogey", x: 0, y: 0, shape: MEDIUM_BOGEY },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/medium_bogey", x: 0, y: 90, shape: MEDIUM_BOGEY },
    ] },
    BlockDef { id: "railways:medium_quadruple_wheel", name: "Medium Quadruple Wheel Bogey", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/medium_quadruple_wheel", x: 0, y: 0, shape: MEDIUM_QUADRUPLE_WHEEL },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/medium_quadruple_wheel", x: 0, y: 90, shape: MEDIUM_QUADRUPLE_WHEEL },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/medium_quadruple_wheel", x: 0, y: 0, shape: MEDIUM_QUADRUPLE_WHEEL },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/medium_quadruple_wheel", x: 0, y: 90, shape: MEDIUM_QUADRUPLE_WHEEL },
    ] },
    BlockDef { id: "railways:medium_quintuple_wheel", name: "Medium Quintuple Wheel Bogey", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/medium_quintuple_wheel", x: 0, y: 0, shape: MEDIUM_QUINTUPLE_WHEEL },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/medium_quintuple_wheel", x: 0, y: 90, shape: MEDIUM_QUINTUPLE_WHEEL },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/medium_quintuple_wheel", x: 0, y: 0, shape: MEDIUM_QUINTUPLE_WHEEL },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/medium_quintuple_wheel", x: 0, y: 90, shape: MEDIUM_QUINTUPLE_WHEEL },
    ] },
    BlockDef { id: "railways:medium_triple_wheel", name: "Medium Triple Wheel Bogey", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/medium_triple_wheel", x: 0, y: 0, shape: MEDIUM_TRIPLE_WHEEL },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/medium_triple_wheel", x: 0, y: 90, shape: MEDIUM_TRIPLE_WHEEL },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/medium_triple_wheel", x: 0, y: 0, shape: MEDIUM_TRIPLE_WHEEL },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/medium_triple_wheel", x: 0, y: 90, shape: MEDIUM_TRIPLE_WHEEL },
    ] },
    BlockDef { id: "railways:mono_bogey", name: "Monorail Bogey", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,upside_down=false,waterlogged=false", model: "railways:block/hardware/mono_bogey", x: 0, y: 0, shape: MONO_BOGEY },
        Variant { properties: "axis=x,upside_down=false,waterlogged=false", model: "railways:block/hardware/mono_bogey", x: 0, y: 90, shape: MONO_BOGEY },
        Variant { properties: "axis=z,upside_down=false,waterlogged=true", model: "railways:block/hardware/mono_bogey", x: 0, y: 0, shape: MONO_BOGEY },
        Variant { properties: "axis=z,upside_down=true,waterlogged=false", model: "railways:block/hardware/mono_bogey", x: 0, y: 0, shape: MONO_BOGEY },
        Variant { properties: "axis=x,upside_down=false,waterlogged=true", model: "railways:block/hardware/mono_bogey", x: 0, y: 90, shape: MONO_BOGEY },
        Variant { properties: "axis=x,upside_down=true,waterlogged=false", model: "railways:block/hardware/mono_bogey", x: 0, y: 90, shape: MONO_BOGEY },
        Variant { properties: "axis=z,upside_down=true,waterlogged=true", model: "railways:block/hardware/mono_bogey", x: 0, y: 0, shape: MONO_BOGEY },
        Variant { properties: "axis=x,upside_down=true,waterlogged=true", model: "railways:block/hardware/mono_bogey", x: 0, y: 90, shape: MONO_BOGEY },
    ] },
    BlockDef { id: "railways:narrow_double_scotch_bogey", name: "Narrow Gauge Double Scotch Yoke Bogey", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/narrow_double_scotch_bogey", x: 0, y: 0, shape: NARROW_DOUBLE_SCOTCH_BOGEY },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/narrow_double_scotch_bogey", x: 0, y: 90, shape: NARROW_DOUBLE_SCOTCH_BOGEY },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/narrow_double_scotch_bogey", x: 0, y: 0, shape: NARROW_DOUBLE_SCOTCH_BOGEY },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/narrow_double_scotch_bogey", x: 0, y: 90, shape: NARROW_DOUBLE_SCOTCH_BOGEY },
    ] },
    BlockDef { id: "railways:narrow_scotch_bogey", name: "Narrow Gauge Scotch Yoke Bogey", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/narrow_scotch_bogey", x: 0, y: 0, shape: NARROW_SCOTCH_BOGEY },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/narrow_scotch_bogey", x: 0, y: 90, shape: NARROW_SCOTCH_BOGEY },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/narrow_scotch_bogey", x: 0, y: 0, shape: NARROW_SCOTCH_BOGEY },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/narrow_scotch_bogey", x: 0, y: 90, shape: NARROW_SCOTCH_BOGEY },
    ] },
    BlockDef { id: "railways:narrow_small_bogey", name: "Narrow Gauge Small Bogey", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/narrow_small_bogey", x: 0, y: 0, shape: NARROW_SMALL_BOGEY },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/narrow_small_bogey", x: 0, y: 90, shape: NARROW_SMALL_BOGEY },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/narrow_small_bogey", x: 0, y: 0, shape: NARROW_SMALL_BOGEY },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/narrow_small_bogey", x: 0, y: 90, shape: NARROW_SMALL_BOGEY },
    ] },
    BlockDef { id: "railways:singleaxle_bogey", name: "Single Axle Bogey", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/singleaxle_bogey", x: 0, y: 0, shape: SINGLEAXLE_BOGEY },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/singleaxle_bogey", x: 0, y: 90, shape: SINGLEAXLE_BOGEY },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/singleaxle_bogey", x: 0, y: 0, shape: SINGLEAXLE_BOGEY },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/singleaxle_bogey", x: 0, y: 90, shape: SINGLEAXLE_BOGEY },
    ] },
    BlockDef { id: "railways:small_buffer", name: "Small Buffer", item: Some("railways:small_buffer"), kind: Kind::Decoration, states: &[
        Variant { properties: "facing=north", model: "railways:block/hardware/small_buffer", x: 0, y: 0, shape: SMALL_BUFFER },
        Variant { properties: "facing=east", model: "railways:block/hardware/small_buffer", x: 0, y: 90, shape: SMALL_BUFFER },
        Variant { properties: "facing=south", model: "railways:block/hardware/small_buffer", x: 0, y: 180, shape: SMALL_BUFFER },
        Variant { properties: "facing=west", model: "railways:block/hardware/small_buffer", x: 0, y: 270, shape: SMALL_BUFFER },
    ] },
    BlockDef { id: "railways:tripleaxle_bogey", name: "Triple Axle Bogey", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/tripleaxle_bogey", x: 0, y: 0, shape: TRIPLEAXLE_BOGEY },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/tripleaxle_bogey", x: 0, y: 90, shape: TRIPLEAXLE_BOGEY },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/tripleaxle_bogey", x: 0, y: 0, shape: TRIPLEAXLE_BOGEY },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/tripleaxle_bogey", x: 0, y: 90, shape: TRIPLEAXLE_BOGEY },
    ] },
    BlockDef { id: "railways:wide_comically_large_bogey", name: "Wide Gauge Comically Large Bogey", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/wide_comically_large_bogey", x: 0, y: 0, shape: WIDE_COMICALLY_LARGE_BOGEY },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/wide_comically_large_bogey", x: 0, y: 90, shape: WIDE_COMICALLY_LARGE_BOGEY },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/wide_comically_large_bogey", x: 0, y: 0, shape: WIDE_COMICALLY_LARGE_BOGEY },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/wide_comically_large_bogey", x: 0, y: 90, shape: WIDE_COMICALLY_LARGE_BOGEY },
    ] },
    BlockDef { id: "railways:wide_doubleaxle_bogey", name: "Wide Gauge Double Axle Bogey", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/wide_doubleaxle_bogey", x: 0, y: 0, shape: WIDE_DOUBLEAXLE_BOGEY },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/wide_doubleaxle_bogey", x: 0, y: 90, shape: WIDE_DOUBLEAXLE_BOGEY },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/wide_doubleaxle_bogey", x: 0, y: 0, shape: WIDE_DOUBLEAXLE_BOGEY },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/wide_doubleaxle_bogey", x: 0, y: 90, shape: WIDE_DOUBLEAXLE_BOGEY },
    ] },
    BlockDef { id: "railways:wide_scotch_bogey", name: "Wide Gauge Scotch Yoke Bogey", item: Some("create:railway_casing"), kind: Kind::Bogey, states: &[
        Variant { properties: "axis=z,waterlogged=false", model: "railways:block/hardware/wide_scotch_bogey", x: 0, y: 0, shape: WIDE_SCOTCH_BOGEY },
        Variant { properties: "axis=x,waterlogged=false", model: "railways:block/hardware/wide_scotch_bogey", x: 0, y: 90, shape: WIDE_SCOTCH_BOGEY },
        Variant { properties: "axis=z,waterlogged=true", model: "railways:block/hardware/wide_scotch_bogey", x: 0, y: 0, shape: WIDE_SCOTCH_BOGEY },
        Variant { properties: "axis=x,waterlogged=true", model: "railways:block/hardware/wide_scotch_bogey", x: 0, y: 90, shape: WIDE_SCOTCH_BOGEY },
    ] },
];

#[rustfmt::skip]
pub(super) static ITEMS: &[ItemDef] = &[
    ItemDef { id: "railways:copycat_headstock", name: "Copycat Headstock", model: "railways:item/hardware/copycat_headstock", placement: Some(("railways:copycat_headstock", "plain")) },
    ItemDef { id: "railways:copycat_headstock_buffer", name: "Copycat Headstock (Buffer)", model: "railways:item/hardware/copycat_headstock_buffer", placement: Some(("railways:copycat_headstock", "buffer")) },
    ItemDef { id: "railways:copycat_headstock_knuckle_coupler", name: "Copycat Headstock (Knuckle Coupler)", model: "railways:item/hardware/copycat_headstock_knuckle_coupler", placement: Some(("railways:copycat_headstock", "knuckle")) },
    ItemDef { id: "railways:copycat_headstock_link_and_pin", name: "Copycat Headstock (Link 'n Pin)", model: "railways:item/hardware/copycat_headstock_link_and_pin", placement: Some(("railways:copycat_headstock", "link")) },
    ItemDef { id: "railways:copycat_headstock_link_and_pin_linkless", name: "Copycat Headstock (Linkless Link 'n Pin)", model: "railways:item/hardware/copycat_headstock_link_and_pin_linkless", placement: Some(("railways:copycat_headstock", "linkless")) },
    ItemDef { id: "railways:copycat_headstock_screwlink_coupler", name: "Copycat Headstock (Screwlink Coupler)", model: "railways:item/hardware/copycat_headstock_screwlink_coupler", placement: Some(("railways:copycat_headstock", "screwlink")) },
    ItemDef { id: "railways:copycat_headstock_split_knuckle_coupler", name: "Copycat Headstock (Split Knuckle Coupler)", model: "railways:item/hardware/copycat_headstock_split_knuckle_coupler", placement: Some(("railways:copycat_headstock", "knuckle_split")) },
    ItemDef { id: "railways:knuckle_coupler", name: "Knuckle Coupler", model: "railways:item/hardware/knuckle_coupler", placement: Some(("railways:link_and_pin", "knuckle")) },
    ItemDef { id: "railways:link_and_pin", name: "Link 'n Pin", model: "railways:item/hardware/link_and_pin", placement: Some(("railways:link_and_pin", "link")) },
    ItemDef { id: "railways:link_and_pin_linkless", name: "Linkless Link 'n Pin", model: "railways:item/hardware/link_and_pin_linkless", placement: Some(("railways:link_and_pin", "linkless")) },
    ItemDef { id: "railways:screwlink_coupler", name: "Screwlink Coupler", model: "railways:item/hardware/screwlink_coupler", placement: Some(("railways:link_and_pin", "screwlink")) },
    ItemDef { id: "railways:split_knuckle_coupler", name: "Split Knuckle Coupler", model: "railways:item/hardware/split_knuckle_coupler", placement: Some(("railways:link_and_pin", "knuckle_split")) },
    ItemDef { id: "railways:wooden_headstock", name: "Wooden Headstock", model: "railways:item/hardware/wooden_headstock", placement: Some(("railways:headstock", "plain")) },
    ItemDef { id: "railways:wooden_headstock_buffer", name: "Wooden Headstock (Buffer)", model: "railways:item/hardware/wooden_headstock_buffer", placement: Some(("railways:headstock", "buffer")) },
    ItemDef { id: "railways:wooden_headstock_knuckle_coupler", name: "Wooden Headstock (Knuckle Coupler)", model: "railways:item/hardware/wooden_headstock_knuckle_coupler", placement: Some(("railways:headstock", "knuckle")) },
    ItemDef { id: "railways:wooden_headstock_link_and_pin", name: "Wooden Headstock (Link 'n Pin)", model: "railways:item/hardware/wooden_headstock_link_and_pin", placement: Some(("railways:headstock", "link")) },
    ItemDef { id: "railways:wooden_headstock_link_and_pin_linkless", name: "Wooden Headstock (Linkless Link 'n Pin)", model: "railways:item/hardware/wooden_headstock_link_and_pin_linkless", placement: Some(("railways:headstock", "linkless")) },
    ItemDef { id: "railways:wooden_headstock_screwlink_coupler", name: "Wooden Headstock (Screwlink Coupler)", model: "railways:item/hardware/wooden_headstock_screwlink_coupler", placement: Some(("railways:headstock", "screwlink")) },
    ItemDef { id: "railways:wooden_headstock_split_knuckle_coupler", name: "Wooden Headstock (Split Knuckle Coupler)", model: "railways:item/hardware/wooden_headstock_split_knuckle_coupler", placement: Some(("railways:headstock", "knuckle_split")) },
    ItemDef { id: "railways:conductor_whistle", name: "Conductor Whistle", model: "railways:item/hardware/conductor_whistle", placement: None },
];

#[rustfmt::skip]
const BIG_BUFFER: &[CollisionBox] = &[
    CollisionBox { min: [0.0, 0.25, 0.875], max: [1.0, 0.75, 1.0] },
    CollisionBox { min: [0.25, 0.25, 0.5], max: [0.75, 0.75, 0.875] },
    CollisionBox { min: [0.3125, 0.3125, 0.125], max: [0.6875, 0.6875, 0.5] },
    CollisionBox { min: [0.125, 0.125, 0.0625], max: [0.875, 0.875, 0.125] },
];

#[rustfmt::skip]
const BUFFER_MONO_MONO: &[CollisionBox] = &[
    CollisionBox { min: [0.375, 0.375, 0.1875], max: [0.625, 0.625, 0.375] },
    CollisionBox { min: [0.375, 0.0625, 0.5], max: [0.625, 0.5625, 0.875] },
];

#[rustfmt::skip]
const BUFFER_MONO_MONO_DIAGONAL: &[CollisionBox] = &[
    CollisionBox { min: [0.375, 0.375, 0.1875], max: [0.625, 0.625, 0.375] },
    CollisionBox { min: [0.375, 0.0625, 0.5], max: [0.625, 0.5625, 0.875] },
];

#[rustfmt::skip]
const BUFFER_MONO_SIDE: &[CollisionBox] = &[
    CollisionBox { min: [0.5625, 0.375, 0.1875], max: [0.9375, 0.625, 0.375] },
    CollisionBox { min: [0.5625, 0.0625, 0.5], max: [0.9375, 0.5625, 0.875] },
];

#[rustfmt::skip]
const BUFFER_MONO_SIDE_DIAGONAL: &[CollisionBox] = &[
    CollisionBox { min: [0.5625, 0.375, 0.21875], max: [0.9375, 0.625, 0.40625] },
    CollisionBox { min: [0.5625, 0.0625, 0.53125], max: [0.9375, 0.5625, 0.90625] },
];

#[rustfmt::skip]
const BUFFER_MONO_STANDARD: &[CollisionBox] = &[
    CollisionBox { min: [0.0625, 0.375, 0.1875], max: [0.9375, 0.625, 0.375] },
    CollisionBox { min: [0.0625, 0.0625, 0.5], max: [0.1875, 0.5625, 0.875] },
    CollisionBox { min: [0.8125, 0.0625, 0.5], max: [0.9375, 0.5625, 0.875] },
];

#[rustfmt::skip]
const BUFFER_MONO_STANDARD_DIAGONAL: &[CollisionBox] = &[
    CollisionBox { min: [0.0625, 0.375, 0.1875], max: [0.9375, 0.625, 0.375] },
    CollisionBox { min: [0.0625, 0.0625, 0.5], max: [0.1875, 0.5625, 0.875] },
    CollisionBox { min: [0.8125, 0.0625, 0.53125], max: [0.9375, 0.5625, 0.90625] },
];

#[rustfmt::skip]
const BUFFER_NARROW_MONO: &[CollisionBox] = &[
    CollisionBox { min: [0.375, 0.375, 0.1875], max: [0.625, 0.625, 0.375] },
    CollisionBox { min: [0.375, 0.0625, 0.5], max: [0.625, 0.5625, 0.875] },
];

#[rustfmt::skip]
const BUFFER_NARROW_MONO_DIAGONAL: &[CollisionBox] = &[
    CollisionBox { min: [0.375, 0.375, 0.1875], max: [0.625, 0.625, 0.375] },
    CollisionBox { min: [0.375, 0.0625, 0.5], max: [0.625, 0.5625, 0.875] },
];

#[rustfmt::skip]
const BUFFER_NARROW_STANDARD: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.375, 0.1875], max: [0.8125, 0.625, 0.375] },
    CollisionBox { min: [0.1875, 0.0625, 0.5], max: [0.3125, 0.5625, 0.875] },
    CollisionBox { min: [0.6875, 0.0625, 0.5], max: [0.8125, 0.5625, 0.875] },
];

#[rustfmt::skip]
const BUFFER_NARROW_STANDARD_DIAGONAL: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.375, 0.1875], max: [0.8125, 0.625, 0.375] },
    CollisionBox { min: [0.1875, 0.0625, 0.5], max: [0.3125, 0.5625, 0.875] },
    CollisionBox { min: [0.6875, 0.0625, 0.53125], max: [0.8125, 0.5625, 0.90625] },
];

#[rustfmt::skip]
const BUFFER_SHORT: &[CollisionBox] = &[
    CollisionBox { min: [0.0625, 0.1875, 0.1875], max: [0.9375, 0.4375, 0.375] },
    CollisionBox { min: [0.0625, 0.0625, 0.5], max: [0.1875, 0.375, 0.875] },
    CollisionBox { min: [0.8125, 0.0625, 0.5], max: [0.9375, 0.375, 0.875] },
];

#[rustfmt::skip]
const BUFFER_SHORT_DIAGONAL: &[CollisionBox] = &[
    CollisionBox { min: [0.0625, 0.1875, 0.1875], max: [0.9375, 0.4375, 0.375] },
    CollisionBox { min: [0.0625, 0.0625, 0.5], max: [0.1875, 0.375, 0.875] },
    CollisionBox { min: [0.8125, 0.0625, 0.53125], max: [0.9375, 0.375, 0.90625] },
];

#[rustfmt::skip]
const BUFFER_STANDARD: &[CollisionBox] = &[
    CollisionBox { min: [0.0625, 0.375, 0.1875], max: [0.9375, 0.625, 0.375] },
    CollisionBox { min: [0.0625, 0.0625, 0.5], max: [0.1875, 0.5625, 0.875] },
    CollisionBox { min: [0.8125, 0.0625, 0.5], max: [0.9375, 0.5625, 0.875] },
];

#[rustfmt::skip]
const BUFFER_STANDARD_DIAGONAL: &[CollisionBox] = &[
    CollisionBox { min: [0.0625, 0.375, 0.1875], max: [0.9375, 0.625, 0.375] },
    CollisionBox { min: [0.0625, 0.0625, 0.5], max: [0.1875, 0.5625, 0.875] },
    CollisionBox { min: [0.8125, 0.0625, 0.53125], max: [0.9375, 0.5625, 0.90625] },
];

#[rustfmt::skip]
const BUFFER_WIDE: &[CollisionBox] = &[
    CollisionBox { min: [0.0, 0.375, 0.1875], max: [1.0, 0.625, 0.375] },
    CollisionBox { min: [0.0, 0.0625, 0.5], max: [0.125, 0.5625, 0.875] },
    CollisionBox { min: [0.875, 0.0625, 0.5], max: [1.0, 0.5625, 0.875] },
];

#[rustfmt::skip]
const BUFFER_WIDE_DIAGONAL: &[CollisionBox] = &[
    CollisionBox { min: [0.0, 0.375, 0.1875], max: [1.0, 0.625, 0.375] },
    CollisionBox { min: [0.0, 0.0625, 0.5], max: [0.125, 0.5625, 0.875] },
    CollisionBox { min: [0.875, 0.0625, 0.53125], max: [1.0, 0.5625, 0.90625] },
];

#[rustfmt::skip]
const CONDUCTOR_VENT_VISIBLE: &[CollisionBox] = &[
    CollisionBox { min: [0.0, 0.0, 0.0], max: [1.0, 0.125, 1.0] },
    CollisionBox { min: [0.0, 0.875, 0.0], max: [1.0, 1.0, 1.0] },
    CollisionBox { min: [0.0, 0.125, 0.0], max: [0.125, 0.875, 1.0] },
    CollisionBox { min: [0.875, 0.125, 0.0], max: [1.0, 0.875, 1.0] },
];

#[rustfmt::skip]
const CONDUCTOR_WHISTLE: &[CollisionBox] = &[
    CollisionBox { min: [0.4375, 0.0, 0.4375], max: [0.5625, 0.875, 0.5625] },
    CollisionBox { min: [0.5625, 0.5, 0.496875], max: [1.0, 0.875, 0.503125] },
];

#[rustfmt::skip]
const COPYCAT_HEADSTOCK_BARS: &[CollisionBox] = &[
    CollisionBox { min: [0.0625, 0.25, 0.875], max: [0.125, 1.0, 1.0] },
    CollisionBox { min: [0.25, 0.25, 0.875], max: [0.3125, 1.0, 1.0] },
    CollisionBox { min: [0.4375, 0.25, 0.875], max: [0.5, 1.0, 1.0] },
    CollisionBox { min: [0.625, 0.25, 0.875], max: [0.6875, 1.0, 1.0] },
    CollisionBox { min: [0.8125, 0.25, 0.875], max: [0.875, 1.0, 1.0] },
    CollisionBox { min: [0.0, 0.25, 0.875], max: [1.0, 0.3125, 1.0] },
    CollisionBox { min: [0.0, 0.9375, 0.875], max: [1.0, 1.0, 1.0] },
];

#[rustfmt::skip]
const COPYCAT_HEADSTOCK_BARS_FLIPPED: &[CollisionBox] = &[
    CollisionBox { min: [0.0625, 0.0, 0.875], max: [0.125, 0.75, 1.0] },
    CollisionBox { min: [0.25, 0.0, 0.875], max: [0.3125, 0.75, 1.0] },
    CollisionBox { min: [0.4375, 0.0, 0.875], max: [0.5, 0.75, 1.0] },
    CollisionBox { min: [0.625, 0.0, 0.875], max: [0.6875, 0.75, 1.0] },
    CollisionBox { min: [0.8125, 0.0, 0.875], max: [0.875, 0.75, 1.0] },
    CollisionBox { min: [0.0, 0.0, 0.875], max: [1.0, 0.0625, 1.0] },
    CollisionBox { min: [0.0, 0.6875, 0.875], max: [1.0, 0.75, 1.0] },
];

#[rustfmt::skip]
const COPYCAT_HEADSTOCK_BUFFER: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.75], max: [0.8125, 0.6875, 0.8125] },
    CollisionBox { min: [0.3125, 0.3125, 0.5], max: [0.6875, 0.6875, 0.75] },
    CollisionBox { min: [0.375, 0.375, 0.25], max: [0.625, 0.625, 0.5] },
    CollisionBox { min: [0.25, 0.25, 0.1875], max: [0.75, 0.75, 0.25] },
    CollisionBox { min: [0.0, 0.25, 0.8125], max: [1.0, 1.0, 1.0] },
];

#[rustfmt::skip]
const COPYCAT_HEADSTOCK_BUFFER_FLIPPED: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.75], max: [0.8125, 0.6875, 0.8125] },
    CollisionBox { min: [0.3125, 0.3125, 0.5], max: [0.6875, 0.6875, 0.75] },
    CollisionBox { min: [0.375, 0.375, 0.25], max: [0.625, 0.625, 0.5] },
    CollisionBox { min: [0.25, 0.25, 0.1875], max: [0.75, 0.75, 0.25] },
    CollisionBox { min: [0.0, 0.0, 0.8125], max: [1.0, 0.75, 1.0] },
];

#[rustfmt::skip]
const COPYCAT_HEADSTOCK_KNUCKLE: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.75], max: [0.8125, 0.6875, 0.8125] },
    CollisionBox { min: [0.25, 0.3125, 0.5625], max: [0.75, 0.6875, 0.75] },
    CollisionBox { min: [0.375, 0.375, 0.4375], max: [0.625, 0.625, 0.5625] },
    CollisionBox { min: [0.25, 0.3125, 0.25], max: [0.75, 0.6875, 0.4375] },
    CollisionBox { min: [0.625, 0.3125, 0.0625], max: [0.75, 0.6875, 0.25] },
    CollisionBox { min: [0.4375, 0.34375, 0.0], max: [0.6875, 0.65625, 0.125] },
    CollisionBox { min: [0.0, 0.25, 0.8125], max: [1.0, 1.0, 1.0] },
];

#[rustfmt::skip]
const COPYCAT_HEADSTOCK_KNUCKLE_FLIPPED: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.75], max: [0.8125, 0.6875, 0.8125] },
    CollisionBox { min: [0.25, 0.3125, 0.5625], max: [0.75, 0.6875, 0.75] },
    CollisionBox { min: [0.375, 0.375, 0.4375], max: [0.625, 0.625, 0.5625] },
    CollisionBox { min: [0.25, 0.3125, 0.25], max: [0.75, 0.6875, 0.4375] },
    CollisionBox { min: [0.625, 0.3125, 0.0625], max: [0.75, 0.6875, 0.25] },
    CollisionBox { min: [0.4375, 0.34375, 0.0], max: [0.6875, 0.65625, 0.125] },
    CollisionBox { min: [0.0, 0.0, 0.8125], max: [1.0, 0.75, 1.0] },
];

#[rustfmt::skip]
const COPYCAT_HEADSTOCK_KNUCKLE_SPLIT: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.75], max: [0.8125, 0.6875, 0.8125] },
    CollisionBox { min: [0.25, 0.3125, 0.5625], max: [0.75, 0.6875, 0.75] },
    CollisionBox { min: [0.375, 0.375, 0.4375], max: [0.625, 0.625, 0.5625] },
    CollisionBox { min: [0.25, 0.3125, 0.25], max: [0.75, 0.6875, 0.4375] },
    CollisionBox { min: [0.625, 0.3125, 0.0625], max: [0.75, 0.6875, 0.25] },
    CollisionBox { min: [0.4375, 0.34375, 0.0], max: [0.6875, 0.65625, 0.125] },
    CollisionBox { min: [0.0, 0.25, 0.8125], max: [1.0, 1.0, 1.0] },
];

#[rustfmt::skip]
const COPYCAT_HEADSTOCK_KNUCKLE_SPLIT_FLIPPED: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.75], max: [0.8125, 0.6875, 0.8125] },
    CollisionBox { min: [0.25, 0.3125, 0.5625], max: [0.75, 0.6875, 0.75] },
    CollisionBox { min: [0.375, 0.375, 0.4375], max: [0.625, 0.625, 0.5625] },
    CollisionBox { min: [0.25, 0.3125, 0.25], max: [0.75, 0.6875, 0.4375] },
    CollisionBox { min: [0.625, 0.3125, 0.0625], max: [0.75, 0.6875, 0.25] },
    CollisionBox { min: [0.4375, 0.34375, 0.0], max: [0.6875, 0.65625, 0.125] },
    CollisionBox { min: [0.0, 0.0, 0.8125], max: [1.0, 0.75, 1.0] },
];

#[rustfmt::skip]
const COPYCAT_HEADSTOCK_LINK: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.75], max: [0.8125, 0.6875, 0.8125] },
    CollisionBox { min: [0.3125, 0.3125, 0.5625], max: [0.6875, 0.6875, 0.75] },
    CollisionBox { min: [0.375, 0.375, 0.4375], max: [0.625, 0.625, 0.5625] },
    CollisionBox { min: [0.3125, 0.375, 0.25], max: [0.6875, 0.625, 0.4375] },
    CollisionBox { min: [0.25, 0.3125, 0.1875], max: [0.75, 0.6875, 0.25] },
    CollisionBox { min: [0.0, 0.25, 0.8125], max: [1.0, 1.0, 1.0] },
];

#[rustfmt::skip]
const COPYCAT_HEADSTOCK_LINK_FLIPPED: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.75], max: [0.8125, 0.6875, 0.8125] },
    CollisionBox { min: [0.3125, 0.3125, 0.5625], max: [0.6875, 0.6875, 0.75] },
    CollisionBox { min: [0.375, 0.375, 0.4375], max: [0.625, 0.625, 0.5625] },
    CollisionBox { min: [0.3125, 0.375, 0.25], max: [0.6875, 0.625, 0.4375] },
    CollisionBox { min: [0.25, 0.3125, 0.1875], max: [0.75, 0.6875, 0.25] },
    CollisionBox { min: [0.0, 0.0, 0.8125], max: [1.0, 0.75, 1.0] },
];

#[rustfmt::skip]
const COPYCAT_HEADSTOCK_LINKLESS: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.75], max: [0.8125, 0.6875, 0.8125] },
    CollisionBox { min: [0.3125, 0.3125, 0.5625], max: [0.6875, 0.6875, 0.75] },
    CollisionBox { min: [0.375, 0.375, 0.4375], max: [0.625, 0.625, 0.5625] },
    CollisionBox { min: [0.3125, 0.375, 0.25], max: [0.6875, 0.625, 0.4375] },
    CollisionBox { min: [0.25, 0.3125, 0.1875], max: [0.75, 0.6875, 0.25] },
    CollisionBox { min: [0.0, 0.25, 0.8125], max: [1.0, 1.0, 1.0] },
];

#[rustfmt::skip]
const COPYCAT_HEADSTOCK_LINKLESS_FLIPPED: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.75], max: [0.8125, 0.6875, 0.8125] },
    CollisionBox { min: [0.3125, 0.3125, 0.5625], max: [0.6875, 0.6875, 0.75] },
    CollisionBox { min: [0.375, 0.375, 0.4375], max: [0.625, 0.625, 0.5625] },
    CollisionBox { min: [0.3125, 0.375, 0.25], max: [0.6875, 0.625, 0.4375] },
    CollisionBox { min: [0.25, 0.3125, 0.1875], max: [0.75, 0.6875, 0.25] },
    CollisionBox { min: [0.0, 0.0, 0.8125], max: [1.0, 0.75, 1.0] },
];

#[rustfmt::skip]
const COPYCAT_HEADSTOCK_PLAIN: &[CollisionBox] = &[
    CollisionBox { min: [0.0, 0.25, 0.8125], max: [1.0, 1.0, 1.0] },
];

#[rustfmt::skip]
const COPYCAT_HEADSTOCK_PLAIN_FLIPPED: &[CollisionBox] = &[
    CollisionBox { min: [0.0, 0.0, 0.8125], max: [1.0, 0.75, 1.0] },
];

#[rustfmt::skip]
const COPYCAT_HEADSTOCK_SCREWLINK: &[CollisionBox] = &[
    CollisionBox { min: [0.25, 0.375, 0.75], max: [0.75, 0.625, 0.8125] },
    CollisionBox { min: [0.3125, 0.375, 0.625], max: [0.6875, 0.625, 0.75] },
    CollisionBox { min: [0.4375, 0.4375, 0.5], max: [0.5625, 0.5625, 0.625] },
    CollisionBox { min: [0.4375, 0.40625, 0.3125], max: [0.5625, 0.59375, 0.5625] },
    CollisionBox { min: [0.0, 0.25, 0.8125], max: [1.0, 1.0, 1.0] },
];

#[rustfmt::skip]
const COPYCAT_HEADSTOCK_SCREWLINK_FLIPPED: &[CollisionBox] = &[
    CollisionBox { min: [0.25, 0.375, 0.75], max: [0.75, 0.625, 0.8125] },
    CollisionBox { min: [0.3125, 0.375, 0.625], max: [0.6875, 0.625, 0.75] },
    CollisionBox { min: [0.4375, 0.4375, 0.5], max: [0.5625, 0.5625, 0.625] },
    CollisionBox { min: [0.4375, 0.40625, 0.3125], max: [0.5625, 0.59375, 0.5625] },
    CollisionBox { min: [0.0, 0.0, 0.8125], max: [1.0, 0.75, 1.0] },
];

#[rustfmt::skip]
const DOUBLEAXLE_BOGEY: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.0, 0.0625, 0.1875], max: [1.0, 0.4375, 0.375] },
    CollisionBox { min: [0.0, 0.0625, 0.625], max: [1.0, 0.4375, 0.8125] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const HEADSTOCK_BUFFER: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.75], max: [0.8125, 0.6875, 0.8125] },
    CollisionBox { min: [0.3125, 0.3125, 0.5], max: [0.6875, 0.6875, 0.75] },
    CollisionBox { min: [0.375, 0.375, 0.25], max: [0.625, 0.625, 0.5] },
    CollisionBox { min: [0.25, 0.25, 0.1875], max: [0.75, 0.75, 0.25] },
    CollisionBox { min: [0.0, 0.25, 0.8125], max: [1.0, 1.0, 1.0] },
];

#[rustfmt::skip]
const HEADSTOCK_BUFFER_FLIPPED: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.75], max: [0.8125, 0.6875, 0.8125] },
    CollisionBox { min: [0.3125, 0.3125, 0.5], max: [0.6875, 0.6875, 0.75] },
    CollisionBox { min: [0.375, 0.375, 0.25], max: [0.625, 0.625, 0.5] },
    CollisionBox { min: [0.25, 0.25, 0.1875], max: [0.75, 0.75, 0.25] },
    CollisionBox { min: [0.0, 0.0, 0.8125], max: [1.0, 0.75, 1.0] },
];

#[rustfmt::skip]
const HEADSTOCK_KNUCKLE: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.75], max: [0.8125, 0.6875, 0.8125] },
    CollisionBox { min: [0.25, 0.3125, 0.5625], max: [0.75, 0.6875, 0.75] },
    CollisionBox { min: [0.375, 0.375, 0.4375], max: [0.625, 0.625, 0.5625] },
    CollisionBox { min: [0.25, 0.3125, 0.25], max: [0.75, 0.6875, 0.4375] },
    CollisionBox { min: [0.625, 0.3125, 0.0625], max: [0.75, 0.6875, 0.25] },
    CollisionBox { min: [0.4375, 0.34375, 0.0], max: [0.6875, 0.65625, 0.125] },
    CollisionBox { min: [0.0, 0.25, 0.8125], max: [1.0, 1.0, 1.0] },
];

#[rustfmt::skip]
const HEADSTOCK_KNUCKLE_FLIPPED: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.75], max: [0.8125, 0.6875, 0.8125] },
    CollisionBox { min: [0.25, 0.3125, 0.5625], max: [0.75, 0.6875, 0.75] },
    CollisionBox { min: [0.375, 0.375, 0.4375], max: [0.625, 0.625, 0.5625] },
    CollisionBox { min: [0.25, 0.3125, 0.25], max: [0.75, 0.6875, 0.4375] },
    CollisionBox { min: [0.625, 0.3125, 0.0625], max: [0.75, 0.6875, 0.25] },
    CollisionBox { min: [0.4375, 0.34375, 0.0], max: [0.6875, 0.65625, 0.125] },
    CollisionBox { min: [0.0, 0.0, 0.8125], max: [1.0, 0.75, 1.0] },
];

#[rustfmt::skip]
const HEADSTOCK_KNUCKLE_SPLIT: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.75], max: [0.8125, 0.6875, 0.8125] },
    CollisionBox { min: [0.25, 0.3125, 0.5625], max: [0.75, 0.6875, 0.75] },
    CollisionBox { min: [0.375, 0.375, 0.4375], max: [0.625, 0.625, 0.5625] },
    CollisionBox { min: [0.25, 0.3125, 0.25], max: [0.75, 0.6875, 0.4375] },
    CollisionBox { min: [0.625, 0.3125, 0.0625], max: [0.75, 0.6875, 0.25] },
    CollisionBox { min: [0.4375, 0.34375, 0.0], max: [0.6875, 0.65625, 0.125] },
    CollisionBox { min: [0.0, 0.25, 0.8125], max: [1.0, 1.0, 1.0] },
];

#[rustfmt::skip]
const HEADSTOCK_KNUCKLE_SPLIT_FLIPPED: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.75], max: [0.8125, 0.6875, 0.8125] },
    CollisionBox { min: [0.25, 0.3125, 0.5625], max: [0.75, 0.6875, 0.75] },
    CollisionBox { min: [0.375, 0.375, 0.4375], max: [0.625, 0.625, 0.5625] },
    CollisionBox { min: [0.25, 0.3125, 0.25], max: [0.75, 0.6875, 0.4375] },
    CollisionBox { min: [0.625, 0.3125, 0.0625], max: [0.75, 0.6875, 0.25] },
    CollisionBox { min: [0.4375, 0.34375, 0.0], max: [0.6875, 0.65625, 0.125] },
    CollisionBox { min: [0.0, 0.0, 0.8125], max: [1.0, 0.75, 1.0] },
];

#[rustfmt::skip]
const HEADSTOCK_LINK: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.75], max: [0.8125, 0.6875, 0.8125] },
    CollisionBox { min: [0.3125, 0.3125, 0.5625], max: [0.6875, 0.6875, 0.75] },
    CollisionBox { min: [0.375, 0.375, 0.4375], max: [0.625, 0.625, 0.5625] },
    CollisionBox { min: [0.3125, 0.375, 0.25], max: [0.6875, 0.625, 0.4375] },
    CollisionBox { min: [0.25, 0.3125, 0.1875], max: [0.75, 0.6875, 0.25] },
    CollisionBox { min: [0.0, 0.25, 0.8125], max: [1.0, 1.0, 1.0] },
];

#[rustfmt::skip]
const HEADSTOCK_LINK_FLIPPED: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.75], max: [0.8125, 0.6875, 0.8125] },
    CollisionBox { min: [0.3125, 0.3125, 0.5625], max: [0.6875, 0.6875, 0.75] },
    CollisionBox { min: [0.375, 0.375, 0.4375], max: [0.625, 0.625, 0.5625] },
    CollisionBox { min: [0.3125, 0.375, 0.25], max: [0.6875, 0.625, 0.4375] },
    CollisionBox { min: [0.25, 0.3125, 0.1875], max: [0.75, 0.6875, 0.25] },
    CollisionBox { min: [0.0, 0.0, 0.8125], max: [1.0, 0.75, 1.0] },
];

#[rustfmt::skip]
const HEADSTOCK_LINKLESS: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.75], max: [0.8125, 0.6875, 0.8125] },
    CollisionBox { min: [0.3125, 0.3125, 0.5625], max: [0.6875, 0.6875, 0.75] },
    CollisionBox { min: [0.375, 0.375, 0.4375], max: [0.625, 0.625, 0.5625] },
    CollisionBox { min: [0.3125, 0.375, 0.25], max: [0.6875, 0.625, 0.4375] },
    CollisionBox { min: [0.25, 0.3125, 0.1875], max: [0.75, 0.6875, 0.25] },
    CollisionBox { min: [0.0, 0.25, 0.8125], max: [1.0, 1.0, 1.0] },
];

#[rustfmt::skip]
const HEADSTOCK_LINKLESS_FLIPPED: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.75], max: [0.8125, 0.6875, 0.8125] },
    CollisionBox { min: [0.3125, 0.3125, 0.5625], max: [0.6875, 0.6875, 0.75] },
    CollisionBox { min: [0.375, 0.375, 0.4375], max: [0.625, 0.625, 0.5625] },
    CollisionBox { min: [0.3125, 0.375, 0.25], max: [0.6875, 0.625, 0.4375] },
    CollisionBox { min: [0.25, 0.3125, 0.1875], max: [0.75, 0.6875, 0.25] },
    CollisionBox { min: [0.0, 0.0, 0.8125], max: [1.0, 0.75, 1.0] },
];

#[rustfmt::skip]
const HEADSTOCK_PLAIN: &[CollisionBox] = &[
    CollisionBox { min: [0.0, 0.25, 0.8125], max: [1.0, 1.0, 1.0] },
];

#[rustfmt::skip]
const HEADSTOCK_PLAIN_FLIPPED: &[CollisionBox] = &[
    CollisionBox { min: [0.0, 0.0, 0.8125], max: [1.0, 0.75, 1.0] },
];

#[rustfmt::skip]
const HEADSTOCK_SCREWLINK: &[CollisionBox] = &[
    CollisionBox { min: [0.25, 0.375, 0.75], max: [0.75, 0.625, 0.8125] },
    CollisionBox { min: [0.3125, 0.375, 0.625], max: [0.6875, 0.625, 0.75] },
    CollisionBox { min: [0.4375, 0.4375, 0.5], max: [0.5625, 0.5625, 0.625] },
    CollisionBox { min: [0.4375, 0.40625, 0.3125], max: [0.5625, 0.59375, 0.5625] },
    CollisionBox { min: [0.0, 0.25, 0.8125], max: [1.0, 1.0, 1.0] },
];

#[rustfmt::skip]
const HEADSTOCK_SCREWLINK_FLIPPED: &[CollisionBox] = &[
    CollisionBox { min: [0.25, 0.375, 0.75], max: [0.75, 0.625, 0.8125] },
    CollisionBox { min: [0.3125, 0.375, 0.625], max: [0.6875, 0.625, 0.75] },
    CollisionBox { min: [0.4375, 0.4375, 0.5], max: [0.5625, 0.5625, 0.625] },
    CollisionBox { min: [0.4375, 0.40625, 0.3125], max: [0.5625, 0.59375, 0.5625] },
    CollisionBox { min: [0.0, 0.0, 0.8125], max: [1.0, 0.75, 1.0] },
];

#[rustfmt::skip]
const LARGE_CREATE_STYLED_0_10_0: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.0, 0.0625, 0.0625], max: [1.0, 0.4375, 0.25] },
    CollisionBox { min: [0.0, 0.0625, 0.25], max: [1.0, 0.4375, 0.4375] },
    CollisionBox { min: [0.0, 0.0625, 0.375], max: [1.0, 0.4375, 0.5625] },
    CollisionBox { min: [0.0, 0.0625, 0.5625], max: [1.0, 0.4375, 0.75] },
    CollisionBox { min: [0.0, 0.0625, 0.75], max: [1.0, 0.4375, 0.9375] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const LARGE_CREATE_STYLED_0_12_0: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.0, 0.0625, 0.0625], max: [1.0, 0.4375, 0.25] },
    CollisionBox { min: [0.0, 0.0625, 0.1875], max: [1.0, 0.4375, 0.375] },
    CollisionBox { min: [0.0, 0.0625, 0.3125], max: [1.0, 0.4375, 0.5] },
    CollisionBox { min: [0.0, 0.0625, 0.5], max: [1.0, 0.4375, 0.6875] },
    CollisionBox { min: [0.0, 0.0625, 0.625], max: [1.0, 0.4375, 0.8125] },
    CollisionBox { min: [0.0, 0.0625, 0.75], max: [1.0, 0.4375, 0.9375] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const LARGE_CREATE_STYLED_0_4_0: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.0, 0.0625, 0.0625], max: [1.0, 0.4375, 0.25] },
    CollisionBox { min: [0.0, 0.0625, 0.75], max: [1.0, 0.4375, 0.9375] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const LARGE_CREATE_STYLED_0_6_0: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.0, 0.0625, 0.0625], max: [1.0, 0.4375, 0.25] },
    CollisionBox { min: [0.0, 0.0625, 0.375], max: [1.0, 0.4375, 0.5625] },
    CollisionBox { min: [0.0, 0.0625, 0.75], max: [1.0, 0.4375, 0.9375] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const LARGE_CREATE_STYLED_0_8_0: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.0, 0.0625, 0.0625], max: [1.0, 0.4375, 0.25] },
    CollisionBox { min: [0.0, 0.0625, 0.3125], max: [1.0, 0.4375, 0.5] },
    CollisionBox { min: [0.0, 0.0625, 0.5], max: [1.0, 0.4375, 0.6875] },
    CollisionBox { min: [0.0, 0.0625, 0.75], max: [1.0, 0.4375, 0.9375] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const LARGE_PLATFORM_DOUBLEAXLE_BOGEY: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.0, 0.0625, 0.1875], max: [1.0, 0.4375, 0.375] },
    CollisionBox { min: [0.0, 0.0625, 0.625], max: [1.0, 0.4375, 0.8125] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const LINK_AND_PIN_KNUCKLE: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.9375], max: [0.8125, 0.6875, 1.0] },
    CollisionBox { min: [0.25, 0.3125, 0.75], max: [0.75, 0.6875, 0.9375] },
    CollisionBox { min: [0.375, 0.375, 0.625], max: [0.625, 0.625, 0.75] },
    CollisionBox { min: [0.25, 0.3125, 0.4375], max: [0.75, 0.6875, 0.625] },
    CollisionBox { min: [0.625, 0.3125, 0.25], max: [0.75, 0.6875, 0.4375] },
    CollisionBox { min: [0.4375, 0.34375, 0.1875], max: [0.6875, 0.65625, 0.3125] },
];

#[rustfmt::skip]
const LINK_AND_PIN_KNUCKLE_SPLIT: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.9375], max: [0.8125, 0.6875, 1.0] },
    CollisionBox { min: [0.25, 0.3125, 0.75], max: [0.75, 0.6875, 0.9375] },
    CollisionBox { min: [0.375, 0.375, 0.625], max: [0.625, 0.625, 0.75] },
    CollisionBox { min: [0.25, 0.3125, 0.4375], max: [0.75, 0.6875, 0.625] },
    CollisionBox { min: [0.625, 0.3125, 0.25], max: [0.75, 0.6875, 0.4375] },
    CollisionBox { min: [0.4375, 0.34375, 0.1875], max: [0.6875, 0.65625, 0.3125] },
];

#[rustfmt::skip]
const LINK_AND_PIN_LINK: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.9375], max: [0.8125, 0.6875, 1.0] },
    CollisionBox { min: [0.3125, 0.3125, 0.75], max: [0.6875, 0.6875, 0.9375] },
    CollisionBox { min: [0.375, 0.375, 0.625], max: [0.625, 0.625, 0.75] },
    CollisionBox { min: [0.3125, 0.375, 0.4375], max: [0.6875, 0.625, 0.625] },
    CollisionBox { min: [0.25, 0.3125, 0.375], max: [0.75, 0.6875, 0.4375] },
];

#[rustfmt::skip]
const LINK_AND_PIN_LINKLESS: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.9375], max: [0.8125, 0.6875, 1.0] },
    CollisionBox { min: [0.3125, 0.3125, 0.75], max: [0.6875, 0.6875, 0.9375] },
    CollisionBox { min: [0.375, 0.375, 0.625], max: [0.625, 0.625, 0.75] },
    CollisionBox { min: [0.3125, 0.375, 0.4375], max: [0.6875, 0.625, 0.625] },
    CollisionBox { min: [0.25, 0.3125, 0.375], max: [0.75, 0.6875, 0.4375] },
];

#[rustfmt::skip]
const LINK_AND_PIN_SCREWLINK: &[CollisionBox] = &[
    CollisionBox { min: [0.25, 0.375, 0.9375], max: [0.75, 0.625, 1.0] },
    CollisionBox { min: [0.3125, 0.375, 0.8125], max: [0.6875, 0.625, 0.9375] },
    CollisionBox { min: [0.4375, 0.4375, 0.6875], max: [0.5625, 0.5625, 0.8125] },
    CollisionBox { min: [0.4375, 0.40625, 0.5], max: [0.5625, 0.59375, 0.75] },
];

#[rustfmt::skip]
const MEDIUM_2_0_2_TRAILING: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.0, 0.0625, 0.1875], max: [1.0, 0.4375, 0.375] },
    CollisionBox { min: [0.0, 0.0625, 0.625], max: [1.0, 0.4375, 0.8125] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const MEDIUM_4_0_4_TRAILING: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.0, 0.0625, 0.1875], max: [1.0, 0.4375, 0.375] },
    CollisionBox { min: [0.0, 0.0625, 0.625], max: [1.0, 0.4375, 0.8125] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const MEDIUM_BOGEY: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.0, 0.0625, 0.1875], max: [1.0, 0.4375, 0.375] },
    CollisionBox { min: [0.0, 0.0625, 0.625], max: [1.0, 0.4375, 0.8125] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const MEDIUM_QUADRUPLE_WHEEL: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.0, 0.0625, 0.125], max: [1.0, 0.4375, 0.3125] },
    CollisionBox { min: [0.0, 0.0625, 0.375], max: [1.0, 0.4375, 0.5625] },
    CollisionBox { min: [0.0, 0.0625, 0.625], max: [1.0, 0.4375, 0.8125] },
    CollisionBox { min: [0.0, 0.0625, 0.8125], max: [1.0, 0.4375, 1.0] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const MEDIUM_QUINTUPLE_WHEEL: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.0, 0.0625, 0.0625], max: [1.0, 0.4375, 0.25] },
    CollisionBox { min: [0.0, 0.0625, 0.25], max: [1.0, 0.4375, 0.4375] },
    CollisionBox { min: [0.0, 0.0625, 0.4375], max: [1.0, 0.4375, 0.625] },
    CollisionBox { min: [0.0, 0.0625, 0.625], max: [1.0, 0.4375, 0.8125] },
    CollisionBox { min: [0.0, 0.0625, 0.8125], max: [1.0, 0.4375, 1.0] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const MEDIUM_TRIPLE_WHEEL: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.0, 0.0625, 0.125], max: [1.0, 0.4375, 0.3125] },
    CollisionBox { min: [0.0, 0.0625, 0.4375], max: [1.0, 0.4375, 0.625] },
    CollisionBox { min: [0.0, 0.0625, 0.75], max: [1.0, 0.4375, 0.9375] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const MONO_BOGEY: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.1875, 0.0625, 0.1875], max: [0.8125, 0.4375, 0.375] },
    CollisionBox { min: [0.1875, 0.0625, 0.625], max: [0.8125, 0.4375, 0.8125] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const NARROW_DOUBLE_SCOTCH_BOGEY: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.1875, 0.0625, 0.1875], max: [0.8125, 0.4375, 0.375] },
    CollisionBox { min: [0.1875, 0.0625, 0.625], max: [0.8125, 0.4375, 0.8125] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const NARROW_SCOTCH_BOGEY: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.1875, 0.0625, 0.1875], max: [0.8125, 0.4375, 0.375] },
    CollisionBox { min: [0.1875, 0.0625, 0.625], max: [0.8125, 0.4375, 0.8125] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const NARROW_SMALL_BOGEY: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.1875, 0.0625, 0.1875], max: [0.8125, 0.4375, 0.375] },
    CollisionBox { min: [0.1875, 0.0625, 0.625], max: [0.8125, 0.4375, 0.8125] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const SINGLEAXLE_BOGEY: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.0, 0.0625, 0.375], max: [1.0, 0.4375, 0.5625] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const SMALL_BUFFER: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.3125, 0.9375], max: [0.8125, 0.6875, 1.0] },
    CollisionBox { min: [0.3125, 0.3125, 0.6875], max: [0.6875, 0.6875, 0.9375] },
    CollisionBox { min: [0.375, 0.375, 0.4375], max: [0.625, 0.625, 0.6875] },
    CollisionBox { min: [0.25, 0.25, 0.375], max: [0.75, 0.75, 0.4375] },
];

#[rustfmt::skip]
const TRIPLEAXLE_BOGEY: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.0, 0.0625, 0.125], max: [1.0, 0.4375, 0.3125] },
    CollisionBox { min: [0.0, 0.0625, 0.4375], max: [1.0, 0.4375, 0.625] },
    CollisionBox { min: [0.0, 0.0625, 0.75], max: [1.0, 0.4375, 0.9375] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const WIDE_COMICALLY_LARGE_BOGEY: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.0, 0.0625, 0.1875], max: [1.0, 0.4375, 0.375] },
    CollisionBox { min: [0.0, 0.0625, 0.625], max: [1.0, 0.4375, 0.8125] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const WIDE_DOUBLEAXLE_BOGEY: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.0, 0.0625, 0.1875], max: [1.0, 0.4375, 0.375] },
    CollisionBox { min: [0.0, 0.0625, 0.625], max: [1.0, 0.4375, 0.8125] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];

#[rustfmt::skip]
const WIDE_SCOTCH_BOGEY: &[CollisionBox] = &[
    CollisionBox { min: [0.1875, 0.5, 0.0625], max: [0.8125, 0.9375, 0.9375] },
    CollisionBox { min: [0.0, 0.0625, 0.1875], max: [1.0, 0.4375, 0.375] },
    CollisionBox { min: [0.0, 0.0625, 0.625], max: [1.0, 0.4375, 0.8125] },
    CollisionBox { min: [0.1875, 0.75, 0.25], max: [0.8125, 1.0, 0.75] },
];
