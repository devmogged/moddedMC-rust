use pumpkin_core::{net::java::pending::JavaConfigurationExtension, server::Server};
use serde_json::json;

use crate::content_pack::{CATALOG, Catalog, hex};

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

const REQUIRED: &str = "This server requires the moddedMC companion mod for Fabric 26.3. Download: https://github.com/devmogged/moddedMC-rust/releases/latest/download/moddedmc-companion.jar";

pub fn attach(server: &Server, has_mods: bool) {
    let _ = server
        .java_configuration_extension
        .set(JavaConfigurationExtension {
            channel: CHANNEL,
            answer: |hello| answer(hello, CATALOG.get()),
            required: has_mods.then_some(REQUIRED),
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
    let [v1, v2, a, b, c, d] = *hello else {
        return None;
    };
    if u16::from_be_bytes([v1, v2]) != VERSION {
        return None;
    }
    let mut reply = VERSION.to_be_bytes().to_vec();
    let requested = u32::from_be_bytes([a, b, c, d]);
    let mut supported = requested & (PLAYER_ACTIONS | CUSTOM_EFFECTS);
    if crate::interaction::use_gestures_enabled() {
        supported |= requested & PRE_USE_RAY;
    }
    if let Some(catalog) = catalog {
        if requested & ASSETS != 0 && catalog.manifest.is_some() {
            supported |= ASSETS;
        } else if requested & ZIP_ASSETS != 0 {
            supported |= ZIP_ASSETS;
        }
        if catalog.manifest.is_some() || supported & ZIP_ASSETS != 0 {
            supported |= requested & BLOCK_DISPLAY_USE;
            supported |= requested & LOGICAL_SHAPES;
            if supported & LOGICAL_SHAPES != 0 {
                supported |= requested & LOGICAL_SHAPE_RUNS;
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
        } else if supported & ZIP_ASSETS != 0 {
            reply.extend_from_slice(&catalog.zip_sha1);
        }
    }
    Some(reply)
}

#[cfg(test)]
mod tests {
    use super::{Catalog, answer};

    #[test]
    fn negotiates_a_baseline_and_ignores_bad_lengths() {
        let baseline = Some(vec![0, 1, 0, 0, 0, 0]);
        let catalog = Catalog {
            manifest: Some([11; 32]),
            zip_sha1: [22; 20],
            zip_url: String::new(),
        };
        assert_eq!(answer(&[0, 1, 0, 0, 0, 1], None), baseline);
        assert_eq!(
            answer(&[0, 1, 0, 0, 0, 64], None),
            Some(vec![0, 1, 0, 0, 0, 64])
        );
        assert_eq!(
            answer(&[0, 1, 0, 0, 0, 3], None),
            Some(vec![0, 1, 0, 0, 0, 2])
        );
        assert_eq!(answer(&[0, 1, 0, 0, 0, 0], Some(&catalog)), baseline);
        assert_eq!(answer(&[0, 2, 255, 255, 255, 255], Some(&catalog)), None);
        assert_eq!(answer(&[0, 1], Some(&catalog)), None);
        let mut expected = vec![0, 1, 0, 0, 0, 231];
        expected.extend_from_slice(&[11; 32]);
        expected.extend_from_slice(&[22; 20]);
        assert_eq!(
            answer(&[0, 1, 255, 255, 255, 255], Some(&catalog)),
            Some(expected)
        );
    }

    #[test]
    fn oversized_pack_negotiates_verified_zip_only_for_supporting_clients() {
        let catalog = Catalog {
            manifest: None,
            zip_sha1: [22; 20],
            zip_url: String::new(),
        };
        assert_eq!(
            answer(&[0, 1, 0, 0, 0, 7], Some(&catalog)),
            Some(vec![0, 1, 0, 0, 0, 2])
        );
        let mut expected = vec![0, 1, 0, 0, 0, 14];
        expected.extend_from_slice(&[22; 20]);
        assert_eq!(answer(&[0, 1, 0, 0, 0, 15], Some(&catalog)), Some(expected));
        let mut legacy_shapes = vec![0, 1, 0, 0, 0, 40];
        legacy_shapes.extend_from_slice(&[22; 20]);
        assert_eq!(
            answer(&[0, 1, 0, 0, 0, 40], Some(&catalog)),
            Some(legacy_shapes)
        );
        assert_eq!(
            answer(&[0, 1, 0, 0, 0, 128], Some(&catalog)),
            Some(vec![0, 1, 0, 0, 0, 0])
        );
    }
}
