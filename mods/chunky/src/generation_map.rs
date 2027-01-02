use std::{
    fs::{self, File},
    io::{self, BufWriter},
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

use moddedmc_api::chunks::Chunks;

use crate::{
    ChunkPos, Selection, notices, patterns,
    saved::{self, Terrain},
};

const MAX_SIDE: u32 = 4096;
// GenerationMap uses these palette indices as the worst-first sort key.
const FULL: u8 = 0;
const UNFINISHED: u8 = 1;
const MISSING: u8 = 2;
const PARTIAL: u8 = 3;
const INVALID: u8 = 4;
const OUTSIDE: u8 = 5;
const PALETTE: [u8; 18] = [
    0x7f, 0xb2, 0x38, 0x4f, 0x8f, 0xe0, 0, 0, 0, 0xe5, 0xe5, 0x33, 0xe0, 0x3c, 0x3c, 0xff, 0xff,
    0xff,
];
static RUNNING: AtomicBool = AtomicBool::new(false);

struct Running;

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::Release);
    }
}

pub(super) fn start(
    chunks: Chunks,
    world: String,
    selection: Selection,
    recipient: Option<notices::Recipient>,
) -> io::Result<()> {
    if RUNNING.swap(true, Ordering::AcqRel) {
        return Err(io::Error::other("A generation map is already running."));
    }
    let running = Running;
    thread::Builder::new()
        .name("chunky-map".into())
        .spawn(move || {
            let result = write_map(chunks, &world, selection);
            drop(running);
            let message = match result {
                Ok((path, summary)) => {
                    let message = format!(
                        "[Chunky] Generation map for {world}: {}. {summary}",
                        path.display()
                    );
                    moddedmc_api::info(&message);
                    message
                }
                Err(error) => {
                    moddedmc_api::warn(&format!(
                        "[Chunky] Generation map for {world} failed: {error}"
                    ));
                    format!("[Chunky] Generation map for {world} failed. See the server log.")
                }
            };
            notices::queue(recipient, message);
        })?;
    Ok(())
}

struct Raster {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    counts: [u64; 5],
    scaled: bool,
}

impl Raster {
    fn write_png(&self, output: impl io::Write) -> io::Result<()> {
        let mut encoder = png::Encoder::new(output, self.width, self.height);
        encoder.set_palette(PALETTE.as_slice());
        encoder.set_color(png::ColorType::Indexed);
        // GenerationMap.write sets the outside-shape palette entry transparent.
        encoder.set_trns([255, 255, 255, 255, 255, 0].as_slice());
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&self.pixels)?;
        writer.finish()?;
        Ok(())
    }

    fn summary(&self) -> String {
        let [full, unfinished, missing, incomplete, invalid] = self.counts;
        let estimate = if self.scaled { "~" } else { "" };
        format!(
            "Full: {full}, Unlit or unsaved: {unfinished}, Incomplete: {incomplete}, Invalid: {invalid}, Not generated: {estimate}{missing}"
        )
    }
}

fn rasterize(
    selection: Selection,
    regions: Vec<(i32, i32)>,
    mut read: impl FnMut(ChunkPos) -> Option<[u8; 1024]>,
) -> io::Result<Raster> {
    let (cx, cz) = selection.center_chunk();
    let rx = selection.radius_chunks();
    let rz = if selection.shape.uses_both_radii() {
        selection.depth_chunks()
    } else {
        rx
    };
    let left = cx - rx;
    let top = cz - rz;
    let span_x = (2 * rx + 1) as u32;
    let span_z = (2 * rz + 1) as u32;
    let scale = span_x.max(span_z).div_ceil(MAX_SIDE);
    let (width, height) = (span_x.div_ceil(scale), span_z.div_ceil(scale));
    let scaled = scale > 1;
    let mut pixels = vec![if scaled { FULL } else { MISSING }; (width * height) as usize];
    // At 1:1 the palette already records presence. Only a reduced image
    // needs to distinguish fully covered pixels from partially covered ones.
    let mut present = scaled.then(|| vec![0_u32; pixels.len()]);
    let mut counts = [0_u64; 5];
    for (x, z) in regions {
        if !((left >> 5)..=((cx + rx) >> 5)).contains(&x)
            || !((top >> 5)..=((cz + rz) >> 5)).contains(&z)
        {
            continue;
        }
        let status =
            read(ChunkPos(x, z)).ok_or_else(|| io::Error::other("region status unavailable"))?;
        for (index, status) in status.into_iter().enumerate() {
            let dx = (x * 32 + (index % 32) as i32 - left) as u32;
            let dz = (z * 32 + (index / 32) as i32 - top) as u32;
            if dx >= span_x || dz >= span_z {
                continue;
            }
            let pixel = ((dz / scale) * width + dx / scale) as usize;
            let color = match Terrain::decode(status) {
                Terrain::Full { .. } => FULL,
                Terrain::Unfinished => UNFINISHED,
                Terrain::Missing => continue,
                Terrain::Partial => PARTIAL,
                Terrain::Unknown => INVALID,
            };
            if let Some(present) = &mut present {
                present[pixel] += 1;
                pixels[pixel] = pixels[pixel].max(color);
                // Saved chunks are always counted at their own coordinates.
                if selection.contains(ChunkPos(left + dx as i32, top + dz as i32)) {
                    counts[usize::from(color)] += 1;
                }
            } else {
                pixels[pixel] = color;
            }
        }
    }
    for z in 0..height {
        for x in 0..width {
            let pixel = (z * width + x) as usize;
            let covered_x = (span_x - x * scale).min(scale);
            let covered_z = (span_z - z * scale).min(scale);
            let center = ChunkPos(
                left + (x * scale + covered_x / 2) as i32,
                top + (z * scale + covered_z / 2) as i32,
            );
            if !selection.contains(center) {
                pixels[pixel] = OUTSIDE;
            } else if let Some(present) = &present {
                // Chunky estimates the missing count by pixel center at
                // reduced resolution, clipping the final row and column.
                let missing = covered_x * covered_z - present[pixel];
                if missing > 0 {
                    counts[usize::from(MISSING)] += u64::from(missing);
                    pixels[pixel] = pixels[pixel].max(MISSING);
                }
            } else {
                counts[usize::from(pixels[pixel])] += 1;
            }
        }
    }
    Ok(Raster {
        width,
        height,
        pixels,
        counts,
        scaled,
    })
}

fn write_map(
    chunks: Chunks,
    world: &str,
    selection: Selection,
) -> io::Result<(std::path::PathBuf, String)> {
    let regions = chunks
        .saved_regions(world)
        .ok_or_else(|| io::Error::other("region list unavailable"))?;
    let map = rasterize(selection, regions, |region| {
        saved::read(chunks, world, region)
    })?;
    let dir = moddedmc_api::data_dir().join("debug");
    fs::create_dir_all(&dir)?;
    let path = dir.join(patterns::world_file_name(world, "png"));
    let temp = path.with_extension("png.tmp");
    map.write_png(BufWriter::new(File::create(&temp)?))?;
    fs::rename(temp, &path)?;
    Ok((path, map.summary()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Shape;
    use moddedmc_api::abi::{
        REGION_CURRENT_VERSION, REGION_LIGHT_TAG, REGION_POSITIVE_UPDATE, REGION_STATUS_EMPTY,
        REGION_STATUS_FULL, REGION_STATUS_PARTIAL, REGION_STATUS_UNKNOWN,
    };

    const SAVED: u8 = REGION_STATUS_FULL | REGION_LIGHT_TAG | REGION_POSITIVE_UPDATE;
    const VALID_FULL: u8 = SAVED | REGION_CURRENT_VERSION;

    #[test]
    fn release_map_distinguishes_save_evidence_from_version_and_status() {
        // Chunky Fabric 1.5.123 GenerationMap.scan on a single Anvil row.
        // A false isLightOn tag still exists, and a saved Empty is present.
        let row = [
            VALID_FULL,
            SAVED,
            SAVED,
            VALID_FULL, // current, old, no version, light false
            VALID_FULL & !REGION_LIGHT_TAG,
            VALID_FULL & !REGION_POSITIVE_UPDATE, // absent update
            VALID_FULL & !REGION_POSITIVE_UPDATE, // zero update
            VALID_FULL & !REGION_POSITIVE_UPDATE, // negative update
            REGION_STATUS_PARTIAL,
            REGION_STATUS_PARTIAL, // empty, noise
            VALID_FULL,
            REGION_STATUS_UNKNOWN, // short full, wrong xPos
            VALID_FULL,
            VALID_FULL,
            REGION_STATUS_EMPTY, // lowercase status, future, absent
        ];
        let map = rasterize(
            Selection {
                center_x: 112.,
                radius: 112.,
                radius_z: Some(0.),
                shape: Shape::Rectangle,
                ..Selection::default()
            },
            vec![(0, 0)],
            |_| {
                let mut slots = [REGION_STATUS_EMPTY; 1024];
                slots[..row.len()].copy_from_slice(&row);
                Some(slots)
            },
        )
        .unwrap();
        assert_eq!(map.counts, [7, 4, 1, 2, 1]);
        assert_eq!(
            map.summary(),
            "Full: 7, Unlit or unsaved: 4, Incomplete: 2, Invalid: 1, Not generated: 1"
        );
        let expected: [u32; 15] = [
            0x7fb238, 0x7fb238, 0x7fb238, 0x7fb238, 0x4f8fe0, 0x4f8fe0, 0x4f8fe0, 0x4f8fe0,
            0xe5e533, 0xe5e533, 0x7fb238, 0xe03c3c, 0x7fb238, 0x7fb238, 0,
        ];
        let mut bytes = Vec::new();
        map.write_png(&mut bytes).unwrap();
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND);
        let mut reader = decoder.read_info().unwrap();
        let mut rgba = [0; 15 * 4];
        let info = reader.next_frame(&mut rgba).unwrap();
        assert_eq!((info.width, info.height), (15, 1));
        assert_eq!(info.color_type, png::ColorType::Rgba);
        for (&pixel, rgb) in rgba.as_chunks::<4>().0.iter().zip(expected) {
            assert_eq!(pixel, ((rgb << 8) | 255).to_be_bytes());
        }
    }

    #[test]
    fn missing_outranks_unfinished_but_not_partial_when_scaled() {
        let map = rasterize(
            Selection {
                radius: 32768.,
                radius_z: Some(0.),
                shape: Shape::Rectangle,
                ..Selection::default()
            },
            vec![(-64, 0)],
            |_| {
                let mut status = [REGION_STATUS_EMPTY; 1024];
                status[..6].copy_from_slice(&[
                    REGION_STATUS_FULL,
                    VALID_FULL,
                    REGION_STATUS_FULL,
                    REGION_STATUS_EMPTY,
                    REGION_STATUS_FULL,
                    REGION_STATUS_PARTIAL,
                ]);
                Some(status)
            },
        )
        .unwrap();
        assert_eq!(&map.pixels[..3], &[UNFINISHED, MISSING, PARTIAL]);
        assert_eq!(map.counts, [1, 3, 4092, 1, 0]);
    }

    #[test]
    fn only_in_shape_chunks_count_across_negative_region_edges() {
        let selection = Selection {
            radius: 16.,
            shape: Shape::Diamond,
            ..Selection::default()
        };
        let map = rasterize(selection, vec![(-1, 0), (0, 0)], |region| {
            let mut status = [REGION_STATUS_EMPTY; 1024];
            if region.0 == -1 {
                status[31] = VALID_FULL;
            } else {
                status[0] = REGION_STATUS_PARTIAL;
                status[1] = REGION_STATUS_UNKNOWN;
                status[33] = VALID_FULL; // diagonal, outside the diamond
            }
            Some(status)
        })
        .unwrap();
        assert_eq!(
            map.pixels,
            [
                OUTSIDE, MISSING, OUTSIDE, FULL, PARTIAL, INVALID, OUTSIDE, MISSING, OUTSIDE
            ]
        );
        assert_eq!(map.counts, [1, 0, 2, 1, 1]);
        assert!(!map.scaled);
    }

    #[test]
    fn inactive_second_radius_does_not_crop_circle_map() {
        let selection = Selection {
            radius: 32.,
            radius_z: Some(0.),
            shape: Shape::Circle,
            ..Selection::default()
        };
        let map = |selection| {
            rasterize(selection, vec![(0, -1), (0, 0)], |region| {
                let mut status = [REGION_STATUS_EMPTY; 1024];
                // Global Z=-2 and Z=2; both are full and in the circle.
                status[if region.1 == -1 { 960 } else { 64 }] = VALID_FULL;
                Some(status)
            })
            .unwrap()
        };

        let circle = map(selection);
        assert_eq!((circle.width, circle.height), (5, 5));
        assert_eq!(circle.counts, [2, 0, 19, 0, 0]);
        assert_eq!((circle.pixels[2], circle.pixels[22]), (FULL, FULL));

        let ellipse = map(Selection {
            shape: Shape::Ellipse,
            ..selection
        });
        assert_eq!((ellipse.width, ellipse.height), (5, 1));
        assert_eq!(ellipse.counts, [0, 0, 5, 0, 0]);
    }

    #[test]
    fn png_is_transparent_only_outside_the_selection() {
        let map = rasterize(
            Selection {
                radius: 16.,
                shape: Shape::Diamond,
                ..Selection::default()
            },
            Vec::new(),
            |_| unreachable!(),
        )
        .unwrap();
        let mut bytes = Vec::new();
        map.write_png(&mut bytes).unwrap();
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND);
        let mut reader = decoder.read_info().unwrap();
        let mut pixels = [0; 3 * 3 * 4];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgba);
        assert_eq!((info.width, info.height), (3, 3));
        let alphas: [u8; 9] = std::array::from_fn(|i| pixels[i * 4 + 3]);
        assert_eq!(alphas, [0, 255, 0, 255, 255, 255, 0, 255, 0]);
    }

    #[test]
    fn downsampling_keeps_incomplete_chunks_visible_next_to_missing_ones() {
        let selection = Selection {
            radius: 32768.,
            radius_z: Some(0.),
            shape: Shape::Rectangle,
            ..Selection::default()
        };
        let map = rasterize(selection, vec![(-64, 0)], |_| {
            let mut status = [REGION_STATUS_EMPTY; 1024];
            status[0] = REGION_STATUS_PARTIAL;
            status[2] = VALID_FULL;
            Some(status)
        })
        .unwrap();
        assert_eq!(&map.pixels[..2], &[PARTIAL, MISSING]);
        assert_eq!(map.counts, [1, 0, 4095, 1, 0]);
    }

    #[test]
    fn downsampled_pixels_show_worst_status_but_count_each_chunk() {
        let selection = Selection {
            radius: 32768.,
            radius_z: Some(0.),
            shape: Shape::Rectangle,
            ..Selection::default()
        };
        let map = rasterize(selection, vec![(-64, 0), (0, 0), (64, 0)], |region| {
            let mut status = [REGION_STATUS_EMPTY; 1024];
            match region.0 {
                -64 => {
                    status[0] = VALID_FULL;
                    status[1] = REGION_STATUS_PARTIAL;
                }
                0 => status[0] = REGION_STATUS_UNKNOWN,
                64 => status[0] = VALID_FULL,
                _ => unreachable!(),
            }
            Some(status)
        })
        .unwrap();
        assert_eq!((map.width, map.height), (2049, 1));
        assert_eq!(map.pixels[0], PARTIAL);
        assert_eq!(map.pixels[1024], INVALID);
        assert_eq!(map.pixels[2048], FULL);
        assert_eq!(map.counts, [2, 0, 4093, 1, 1]);
        assert!(map.summary().ends_with("Not generated: ~4093"));
    }
}
