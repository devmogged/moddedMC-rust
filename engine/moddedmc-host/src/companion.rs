use pumpkin_core::{
    net::java::pending::{JavaConfigurationExtension, JavaConfigurationPackTransfer},
    server::Server,
};
use serde_json::json;

use crate::content_pack::{CATALOG, Catalog, game_pack, hex};

const CHANNEL: &str = "moddedmc:negotiate";
const VERSION: u16 = 1;
const ASSETS: u32 = 1;
const PLAYER_ACTIONS: u32 = 2;
const BLOCK_DISPLAY_USE: u32 = 4;
const ZIP_ASSETS: u32 = 8;
const PRE_USE_RAY: u32 = 16;
const LOGICAL_SHAPES: u32 = 32;
const CUSTOM_EFFECTS: u32 = 64;
const LOGICAL_SHAPE_RUNS: u32 = 128;
const DISPLAY_VISIBILITY_TAGS: u32 = 256;
const EXTENDED_ENTITY_LEASES: u32 = 512;
const COMPACT_CHUNKS: u32 = 0x0400;
const STREAM_COMPRESSION: u32 = 0x0800;
pub const COMPACT_ENTITY_ANIMATION: u32 = 0x1000;
const LOGICAL_BLOCK_MODELS: u32 = 0x2000;
pub const MOB_IDENTITY: u32 = 0x4000;
pub const DISTANT_TERRAIN_LOD: u32 = 0x8000;
const COMPACT_CHUNKS_V5: u32 = 0x0001_0000;
const GAME_PACK_ASSETS: u32 = 0x0002_0000;
pub const MACHINE_RECIPES: u32 = 0x0004_0000;
pub const TYPED_MACHINE_RECIPES: u32 = 0x0008_0000;
const GAME_PACK_ARCHIVE_SLICES: u32 = 0x0010_0000;
const GAME_PACK_WHOLE_ZIP: u32 = 0x0020_0000;
const GAME_PACK_CHANNEL: &str = "moddedmc:game_pack";
const LEGACY_PACK_FAILURE: &str = "Required resource pack could not be downloaded. Update the ModdedMC companion or ask the host for a reachable resource-pack URL.";

const LEGACY_ENTITY_REFRESH_TICKS: u64 = 45;
const EXTENDED_ENTITY_REFRESH_TICKS: u64 = 450;

const REQUIRED: &str = "This server requires the moddedMC companion for Fabric 26.3. Get the JAR matching this server from your host, or check https://github.com/devmogged/moddedMC-rust/releases";
const REQUIRED_UPDATE: &str = "This server requires a newer moddedMC companion for Fabric 26.3. Get the JAR matching this server from your host, or check https://github.com/devmogged/moddedMC-rust/releases";

pub fn attach(server: &Server, has_mods: bool) {
    let required = has_mods.then_some(
        if CATALOG
            .get()
            .is_some_and(|catalog| catalog.logical_block_models)
        {
            REQUIRED_UPDATE
        } else {
            REQUIRED
        },
    );
    if game_pack::available() {
        let _ = server
            .java_configuration_pack_transfer
            .set(JavaConfigurationPackTransfer {
                channel: GAME_PACK_CHANNEL,
                capability: GAME_PACK_ASSETS,
                respond: game_pack::respond,
                legacy_failure: LEGACY_PACK_FAILURE,
            });
    }
    let _ = server
        .java_configuration_extension
        .set(JavaConfigurationExtension {
            channel: CHANNEL,
            answer: |hello| answer(hello, CATALOG.get()),
            required,
            status: CATALOG.get().and_then(|catalog| {
                let manifest = catalog.manifest?;
                Some((
                    "moddedmc",
                    json!({
                        "protocol": VERSION,
                        "pack_url": catalog.zip_url,
                        "manifest_sha256": hex(&manifest),
                    }),
                ))
            }),
        });
}

fn answer(hello: &[u8], catalog: Option<&Catalog>) -> Option<Vec<u8>> {
    answer_with_pack(
        hello,
        catalog,
        game_pack::available(),
        game_pack::archive_bytes(),
        game_pack::whole_zip(),
    )
}

fn answer_with_pack(
    hello: &[u8],
    catalog: Option<&Catalog>,
    game_available: bool,
    archive_bytes: Option<u32>,
    whole_zip: Option<([u8; 32], u32)>,
) -> Option<Vec<u8>> {
    let [v1, v2, a, b, c, d] = *hello else {
        return None;
    };
    if u16::from_be_bytes([v1, v2]) != VERSION {
        return None;
    }
    let mut reply = VERSION.to_be_bytes().to_vec();
    let requested = u32::from_be_bytes([a, b, c, d]);
    let mut supported = requested
        & (PLAYER_ACTIONS
            | CUSTOM_EFFECTS
            | EXTENDED_ENTITY_LEASES
            | STREAM_COMPRESSION
            | COMPACT_ENTITY_ANIMATION
            | MOB_IDENTITY
            | DISTANT_TERRAIN_LOD);
    // Earlier companion builds advertised 0x0400 for logical block models before that bit
    // moved to 0x2000; require 0x2000 alongside 0x0400 so older builds never get compact chunks.
    if requested & (COMPACT_CHUNKS | LOGICAL_BLOCK_MODELS)
        == (COMPACT_CHUNKS | LOGICAL_BLOCK_MODELS)
    {
        supported |= COMPACT_CHUNKS;
        if requested & COMPACT_CHUNKS_V5 != 0 {
            supported |= COMPACT_CHUNKS_V5;
        }
    }
    if crate::crafting::machine_recipe_view::available() {
        supported |= requested & MACHINE_RECIPES;
    }
    if crate::crafting::machine_recipe_view::typed_available() {
        supported |= requested & TYPED_MACHINE_RECIPES;
    }
    if crate::visibility_tags::enabled() {
        supported |= requested & DISPLAY_VISIBILITY_TAGS;
    }
    if crate::interaction::use_gestures_enabled() {
        supported |= requested & PRE_USE_RAY;
    }
    if let Some(catalog) = catalog {
        if catalog.logical_block_models && requested & LOGICAL_BLOCK_MODELS == 0 {
            return None;
        }
        if requested & ASSETS != 0 && catalog.manifest.is_some() {
            supported |= ASSETS;
            if game_available {
                supported |= requested & GAME_PACK_ASSETS;
                if supported & GAME_PACK_ASSETS != 0 && archive_bytes.is_some() {
                    supported |= requested & GAME_PACK_ARCHIVE_SLICES;
                }
            }
        } else if requested & ZIP_ASSETS != 0 {
            supported |= ZIP_ASSETS;
            if game_available
                && catalog.manifest.is_none()
                && whole_zip.is_some()
                && requested & (GAME_PACK_ASSETS | GAME_PACK_WHOLE_ZIP)
                    == (GAME_PACK_ASSETS | GAME_PACK_WHOLE_ZIP)
            {
                supported |= GAME_PACK_ASSETS | GAME_PACK_WHOLE_ZIP;
            }
        }
        if catalog.manifest.is_some() || supported & ZIP_ASSETS != 0 {
            supported |= requested & BLOCK_DISPLAY_USE;
            supported |= requested & LOGICAL_SHAPES;
            if supported & LOGICAL_SHAPES != 0 {
                supported |= requested & LOGICAL_SHAPE_RUNS;
            }
            if catalog.logical_block_models {
                supported |= requested & LOGICAL_BLOCK_MODELS;
            }
        }
    }
    reply.extend_from_slice(&supported.to_be_bytes());
    if let Some(catalog) = catalog {
        if supported & ASSETS != 0
            && let Some(manifest) = catalog.manifest
        {
            reply.extend_from_slice(&manifest);
            reply.extend_from_slice(&catalog.zip_sha1);
            if supported & GAME_PACK_ARCHIVE_SLICES != 0 {
                reply.extend_from_slice(&archive_bytes?.to_be_bytes());
            }
        } else if supported & ZIP_ASSETS != 0 {
            reply.extend_from_slice(&catalog.zip_sha1);
            if supported & GAME_PACK_WHOLE_ZIP != 0 {
                let (digest, size) = whole_zip?;
                reply.extend_from_slice(&digest);
                reply.extend_from_slice(&size.to_be_bytes());
            }
        }
    }
    Some(reply)
}

const fn entity_refresh_ticks(flags: u32) -> u64 {
    if flags & EXTENDED_ENTITY_LEASES != 0 {
        EXTENDED_ENTITY_REFRESH_TICKS
    } else {
        LEGACY_ENTITY_REFRESH_TICKS
    }
}

const fn should_refresh_entity_lease(time: u64, seen_before: bool, flags: u32) -> bool {
    !seen_before || time.is_multiple_of(entity_refresh_ticks(flags))
}

pub fn player_should_refresh_entity_lease(
    player: &pumpkin_core::entity::player::Player,
    time: u64,
    seen_before: bool,
) -> bool {
    let flags = player
        .client
        .java()
        .map_or(0, |client| client.extension_flags);
    should_refresh_entity_lease(time, seen_before, flags)
}

pub fn player_supports_distant_lod(player: &pumpkin_core::entity::player::Player) -> bool {
    player
        .client
        .java()
        .is_some_and(|client| client.extension_flags & DISTANT_TERRAIN_LOD != 0)
}

#[cfg(test)]
mod tests {
    use crate::content_pack::Catalog;

    use super::{
        ASSETS, COMPACT_CHUNKS, COMPACT_ENTITY_ANIMATION, DISTANT_TERRAIN_LOD,
        EXTENDED_ENTITY_LEASES, EXTENDED_ENTITY_REFRESH_TICKS, LEGACY_ENTITY_REFRESH_TICKS,
        LOGICAL_BLOCK_MODELS, LOGICAL_SHAPE_RUNS, LOGICAL_SHAPES, MOB_IDENTITY, PLAYER_ACTIONS,
        STREAM_COMPRESSION, VERSION, answer, should_refresh_entity_lease,
    };

    fn hello(flags: u32) -> [u8; 6] {
        let mut bytes = [0u8; 6];
        bytes[..2].copy_from_slice(&VERSION.to_be_bytes());
        bytes[2..].copy_from_slice(&flags.to_be_bytes());
        bytes
    }

    #[test]
    fn extended_entity_leases_negotiation_and_refresh_cadence() -> Result<(), &'static str> {
        let legacy_reply = answer(&hello(PLAYER_ACTIONS), None).ok_or("legacy hello rejected")?;
        let legacy_flags = u32::from_be_bytes(
            legacy_reply[2..6]
                .try_into()
                .map_err(|_| "legacy reply missing flag bytes")?,
        );
        assert_eq!(legacy_flags & (EXTENDED_ENTITY_LEASES | MOB_IDENTITY), 0);

        let extended_reply = answer(
            &hello(PLAYER_ACTIONS | EXTENDED_ENTITY_LEASES | MOB_IDENTITY),
            None,
        )
        .ok_or("extended hello rejected")?;
        let extended_flags = u32::from_be_bytes(
            extended_reply[2..6]
                .try_into()
                .map_err(|_| "extended reply missing flag bytes")?,
        );
        assert_ne!(extended_flags & EXTENDED_ENTITY_LEASES, 0);
        assert_ne!(extended_flags & MOB_IDENTITY, 0);

        // First-seen viewers always receive immediately regardless of capability.
        assert!(should_refresh_entity_lease(1, false, legacy_flags));
        assert!(should_refresh_entity_lease(1, false, extended_flags));

        // Legacy companions refresh every 45 ticks; extended companions wait until 450 ticks.
        let legacy_ticks: Vec<u64> = (1..=EXTENDED_ENTITY_REFRESH_TICKS)
            .filter(|&tick| should_refresh_entity_lease(tick, true, legacy_flags))
            .collect();
        let extended_ticks: Vec<u64> = (1..=EXTENDED_ENTITY_REFRESH_TICKS)
            .filter(|&tick| should_refresh_entity_lease(tick, true, extended_flags))
            .collect();
        assert_eq!(
            legacy_ticks,
            (1..=10)
                .map(|n| n * LEGACY_ENTITY_REFRESH_TICKS)
                .collect::<Vec<_>>()
        );
        assert_eq!(extended_ticks, vec![EXTENDED_ENTITY_REFRESH_TICKS]);
        Ok(())
    }

    #[test]
    fn logical_block_models_requires_capability_only_when_used() -> Result<(), &'static str> {
        let without_overflow = Catalog {
            manifest: Some([1u8; 32]),
            zip_sha1: [2u8; 20],
            zip_url: String::new(),
            logical_block_models: false,
        };
        let legacy_ok = answer(&hello(ASSETS | PLAYER_ACTIONS), Some(&without_overflow))
            .ok_or("legacy hello rejected when pack has no logical block models")?;
        let legacy_flags = u32::from_be_bytes(
            legacy_ok[2..6]
                .try_into()
                .map_err(|_| "missing flag bytes")?,
        );
        assert_eq!(legacy_flags & LOGICAL_BLOCK_MODELS, 0);

        let legacy_compact_only = answer(&hello(ASSETS | COMPACT_CHUNKS), Some(&without_overflow))
            .ok_or("legacy 0x0400 hello rejected when pack has no logical block models")?;
        let legacy_compact_flags = u32::from_be_bytes(
            legacy_compact_only[2..6]
                .try_into()
                .map_err(|_| "missing flag bytes")?,
        );
        assert_eq!(legacy_compact_flags & COMPACT_CHUNKS, 0);

        let with_overflow = Catalog {
            logical_block_models: true,
            ..without_overflow
        };
        assert!(answer(&hello(ASSETS | PLAYER_ACTIONS), Some(&with_overflow)).is_none());
        assert!(answer(&hello(ASSETS | COMPACT_CHUNKS), Some(&with_overflow)).is_none());

        let updated_ok = answer(
            &hello(
                ASSETS
                    | PLAYER_ACTIONS
                    | LOGICAL_SHAPES
                    | LOGICAL_SHAPE_RUNS
                    | LOGICAL_BLOCK_MODELS
                    | COMPACT_CHUNKS
                    | STREAM_COMPRESSION
                    | COMPACT_ENTITY_ANIMATION,
            ),
            Some(&with_overflow),
        )
        .ok_or("updated companion hello rejected")?;
        let updated_flags = u32::from_be_bytes(
            updated_ok[2..6]
                .try_into()
                .map_err(|_| "missing flag bytes")?,
        );
        assert_ne!(updated_flags & LOGICAL_BLOCK_MODELS, 0);
        assert_ne!(updated_flags & LOGICAL_SHAPE_RUNS, 0);
        assert_ne!(updated_flags & COMPACT_CHUNKS, 0);
        assert_ne!(updated_flags & STREAM_COMPRESSION, 0);
        assert_ne!(updated_flags & COMPACT_ENTITY_ANIMATION, 0);
        Ok(())
    }

    #[test]
    fn optional_archive_slices_preserve_legacy_pack_offers() -> Result<(), &'static str> {
        let catalog = Catalog {
            manifest: Some([1u8; 32]),
            zip_sha1: [2u8; 20],
            zip_url: String::new(),
            logical_block_models: false,
        };
        let old = ASSETS | super::GAME_PACK_ASSETS;
        let new = old | super::GAME_PACK_ARCHIVE_SLICES;
        let legacy =
            super::answer_with_pack(&hello(old), Some(&catalog), true, Some(20_688_184), None)
                .ok_or("legacy pack offer rejected")?;
        assert_eq!(legacy.len(), 58);
        let upgraded =
            super::answer_with_pack(&hello(new), Some(&catalog), true, Some(20_688_184), None)
                .ok_or("archive pack offer rejected")?;
        assert_eq!(upgraded.len(), 62);
        assert_eq!(&upgraded[58..], &20_688_184u32.to_be_bytes());
        assert_eq!(&upgraded[6..58], &legacy[6..]);
        assert_eq!(
            super::answer_with_pack(&hello(new), Some(&catalog), true, None, None),
            Some(legacy)
        );
        let http =
            super::answer_with_pack(&hello(new), Some(&catalog), false, Some(20_688_184), None)
                .ok_or("HTTP pack offer rejected")?;
        assert_eq!(http.len(), 58);
        assert_eq!(&http[2..6], &ASSETS.to_be_bytes());
        let no_game = super::answer_with_pack(
            &hello(ASSETS | super::GAME_PACK_ARCHIVE_SLICES),
            Some(&catalog),
            true,
            Some(20_688_184),
            None,
        )
        .ok_or("hashed HTTP pack offer rejected")?;
        assert_eq!(no_game.len(), 58);
        assert_eq!(&no_game[2..6], &ASSETS.to_be_bytes());
        Ok(())
    }

    #[test]
    fn archive_only_offer_requires_new_peer_and_preserves_legacy_zip() -> Result<(), &'static str> {
        let catalog = Catalog {
            manifest: None,
            zip_sha1: [2u8; 20],
            zip_url: String::new(),
            logical_block_models: false,
        };
        let old = super::ZIP_ASSETS | super::GAME_PACK_ASSETS;
        let new = old | super::GAME_PACK_WHOLE_ZIP;
        let witness = Some(([5; 32], 80 * 1024 * 1024));
        let legacy = super::answer_with_pack(&hello(old), Some(&catalog), true, None, witness)
            .ok_or("legacy ZIP offer rejected")?;
        assert_eq!(legacy.len(), 26);
        assert_eq!(&legacy[2..6], &super::ZIP_ASSETS.to_be_bytes());
        let whole = super::answer_with_pack(&hello(new), Some(&catalog), true, None, witness)
            .ok_or("whole ZIP offer rejected")?;
        assert_eq!(whole.len(), 62);
        assert_eq!(&whole[2..6], &new.to_be_bytes());
        assert_eq!(&whole[6..26], &legacy[6..]);
        assert_eq!(&whole[26..58], &[5; 32]);
        assert_eq!(&whole[58..62], &(80u32 * 1024 * 1024).to_be_bytes());
        assert_eq!(
            super::answer_with_pack(&hello(new), Some(&catalog), false, None, witness),
            Some(legacy.clone())
        );
        assert_eq!(
            super::answer_with_pack(&hello(new), Some(&catalog), true, None, None),
            Some(legacy)
        );
        Ok(())
    }

    #[test]
    fn distant_terrain_lod_capability_negotiation() -> Result<(), &'static str> {
        let without = answer(&hello(PLAYER_ACTIONS), None).ok_or("hello without lod rejected")?;
        let without_flags =
            u32::from_be_bytes(without[2..6].try_into().map_err(|_| "missing flag bytes")?);
        assert_eq!(without_flags & DISTANT_TERRAIN_LOD, 0);

        let with = answer(&hello(PLAYER_ACTIONS | DISTANT_TERRAIN_LOD), None)
            .ok_or("hello with lod rejected")?;
        let with_flags =
            u32::from_be_bytes(with[2..6].try_into().map_err(|_| "missing flag bytes")?);
        assert_ne!(with_flags & DISTANT_TERRAIN_LOD, 0);
        Ok(())
    }
}
