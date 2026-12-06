use std::{
    fs::{self, File},
    io::{self, BufWriter},
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

use moddedmc_api::{
    abi::{REGION_STATUS_EMPTY, REGION_STATUS_FULL, REGION_STATUS_PARTIAL},
    chunks::Chunks,
};

use crate::{ChunkPos, Selection, patterns};

const MAX_SIDE: u32 = 4096;
const FULL: u8 = 0;
const PARTIAL: u8 = 1;
const MISSING: u8 = 2;
const UNKNOWN: u8 = 3;
const OUTSIDE: u8 = 4;
const PALETTE: [u8; 15] = [
    0x7f, 0xb2, 0x38, 0xe5, 0xe5, 0x33, 0, 0, 0, 0xe0, 0x3c, 0x3c, 0xff, 0xff, 0xff,
];
static RUNNING: AtomicBool = AtomicBool::new(false);

struct Running;

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::Release);
    }
}

pub(super) fn start(chunks: Chunks, world: String, selection: Selection) -> io::Result<()> {
    if RUNNING.swap(true, Ordering::AcqRel) {
        return Err(io::Error::other("A generation map is already running."));
    }
    let running = Running;
    thread::Builder::new()
        .name("chunky-map".into())
        .spawn(move || {
            let _running = running;
            match write_map(chunks, &world, selection) {
                Ok(path) => moddedmc_api::info(&format!(
                    "[Chunky] Generation map for {world}: {}",
                    path.display()
                )),
                Err(error) => moddedmc_api::warn(&format!(
                    "[Chunky] Generation map for {world} failed: {error}"
                )),
            }
        })?;
    Ok(())
}

fn write_map(chunks: Chunks, world: &str, selection: Selection) -> io::Result<std::path::PathBuf> {
    let (cx, cz) = selection.center_chunk();
    let rx = selection.radius_chunks();
    let rz = selection.depth_chunks();
    let left = cx - rx;
    let top = cz - rz;
    let span_x = (2 * rx + 1) as u32;
    let span_z = (2 * rz + 1) as u32;
    let scale = span_x.max(span_z).div_ceil(MAX_SIDE);
    let (width, height) = (span_x.div_ceil(scale), span_z.div_ceil(scale));
    let mut pixels = vec![FULL; (width * height) as usize];
    let mut present = vec![0_u32; pixels.len()];
    let regions = chunks
        .saved_regions(world)
        .ok_or_else(|| io::Error::other("region list unavailable"))?;
    for (x, z) in regions {
        if !((left >> 5)..=((cx + rx) >> 5)).contains(&x)
            || !((top >> 5)..=((cz + rz) >> 5)).contains(&z)
        {
            continue;
        }
        let status = patterns::region_status(chunks, world, ChunkPos(x, z))
            .ok_or_else(|| io::Error::other("region status unavailable"))?;
        for (index, status) in status.into_iter().enumerate() {
            let dx = (x * 32 + (index % 32) as i32 - left) as u32;
            let dz = (z * 32 + (index / 32) as i32 - top) as u32;
            if dx >= span_x || dz >= span_z || status == REGION_STATUS_EMPTY {
                continue;
            }
            let pixel = ((dz / scale) * width + dx / scale) as usize;
            present[pixel] += 1;
            let color = match status {
                REGION_STATUS_FULL => FULL,
                REGION_STATUS_PARTIAL => PARTIAL,
                _ => UNKNOWN,
            };
            pixels[pixel] = pixels[pixel].max(color);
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
            } else if present[pixel] < covered_x * covered_z {
                pixels[pixel] = pixels[pixel].max(MISSING);
            }
        }
    }
    let dir = moddedmc_api::data_dir().join("debug");
    fs::create_dir_all(&dir)?;
    let path = dir.join(patterns::world_file_name(world, "png"));
    let temp = path.with_extension("png.tmp");
    let mut encoder = png::Encoder::new(BufWriter::new(File::create(&temp)?), width, height);
    encoder.set_palette(PALETTE.as_slice());
    encoder.set_color(png::ColorType::Indexed);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&pixels)?;
    writer.finish()?;
    fs::rename(temp, &path)?;
    Ok(path)
}
