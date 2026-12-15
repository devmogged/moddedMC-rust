//! Repack pre-26.3 sign entity sheets for the block atlas and sign editor.

use std::io::Cursor;

use super::Pack;

impl Pack {
    pub(super) fn legacy_signs(&mut self, namespace: &str, wood: &str) {
        let prefix = format!("assets/{namespace}/textures");
        for (folder, sprite, faces) in
            [("", "standing", STANDING), ("hanging/", "hanging", HANGING)]
        {
            let path = format!("{prefix}/entity/signs/{folder}{wood}.png");
            let Some(bytes) = self.read_asset(namespace, &path) else {
                continue;
            };
            let Some(sheet) = Sheet::decode(&bytes) else {
                tracing::warn!("moddedmc: invalid legacy sign sheet {path}");
                continue;
            };
            if let Some(image) = sheet.project(32, 32, faces) {
                self.files
                    .insert(format!("{prefix}/block/sign/{sprite}/{wood}.png"), image);
            }
            if folder.is_empty()
                && let Some(image) = sheet.project(24, 26, EDITOR)
            {
                self.files
                    .insert(format!("{prefix}/gui/signs/{wood}.png"), image);
            }
        }
    }
}

// Source origin, destination origin and signed size. Negative axes reverse the
// source inside the rectangle. The wall and ceiling models share one sprite.
type Face = ([usize; 2], [usize; 2], [i8; 2]);
const EDITOR: &[Face] = &[([2, 2], [0, 0], [24, 12]), ([2, 16], [11, 12], [2, 14])];
const STANDING: &[Face] = &[
    ([2, 0], [0, 0], [24, 2]),
    ([2, 2], [0, 2], [26, 12]),
    ([28, 2], [0, 16], [24, 12]),
    ([0, 2], [24, 16], [2, 12]),
    ([26, 0], [0, 28], [24, -2]),
    ([2, 16], [28, 0], [4, 14]),
    ([6, 16], [28, 16], [2, 14]),
    ([0, 16], [30, 16], [2, 14]),
    ([4, 14], [28, 30], [2, -2]),
];
const HANGING: &[Face] = &[
    ([0, 14], [0, 16], [32, 10]),
    ([2, 12], [2, 14], [14, 2]),
    ([16, 12], [2, 26], [14, -2]),
    ([14, 6], [20, 0], [12, 6]),
    ([0, 6], [22, 7], [3, 6]),
    ([6, 7], [28, 8], [3, 4]),
    ([4, 0], [0, 0], [16, 4]),
    ([4, 4], [0, 4], [20, 2]),
    ([24, 4], [0, 7], [16, 2]),
    ([0, 4], [16, 7], [4, 2]),
    ([20, 0], [0, 9], [-16, -4]),
];

struct Sheet {
    scale: usize,
    pixels: Vec<u8>,
}

impl Sheet {
    fn decode(bytes: &[u8]) -> Option<Self> {
        let mut decoder = png::Decoder::new(Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::ALPHA | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().ok()?;
        let info = reader.info();
        let scale = info.height / 32;
        if !(1..=8).contains(&scale)
            || info.height != 32 * scale
            || info.width != 64 * scale
            || info.animation_control.is_some()
        {
            return None;
        }
        let mut pixels = vec![0; reader.output_buffer_size()?];
        let frame = reader.next_frame(&mut pixels).ok()?;
        let pixels = match frame.color_type {
            png::ColorType::Rgba => pixels,
            png::ColorType::GrayscaleAlpha => pixels
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|&[v, a]| [v, v, v, a])
                .collect(),
            _ => return None,
        };
        Some(Self {
            scale: scale as usize,
            pixels,
        })
    }

    fn project(&self, width: usize, height: usize, faces: &[Face]) -> Option<Vec<u8>> {
        let scale = self.scale;
        let (width, height) = (width * scale, height * scale);
        let mut output = vec![[0u8; 4]; width * height];
        let source = self.pixels.as_chunks::<4>().0;
        for &([x, y], [u, v], [w, h]) in faces {
            let cols = usize::from(w.unsigned_abs()) * scale;
            let rows = usize::from(h.unsigned_abs()) * scale;
            for j in 0..rows {
                let sy = y * scale + if h < 0 { rows - 1 - j } else { j };
                for i in 0..cols {
                    let sx = x * scale + if w < 0 { cols - 1 - i } else { i };
                    output[(v * scale + j) * width + u * scale + i] = source[sy * 64 * scale + sx];
                }
            }
        }
        let mut data = Vec::new();
        let mut encoder =
            png::Encoder::new(&mut data, width.try_into().ok()?, height.try_into().ok()?);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(output.as_flattened()).ok()?;
        writer.finish().ok()?;
        Some(data)
    }
}

#[test]
fn scaled_sheet_keeps_chains_reversed_edges_and_centred_editor_post()
-> Result<(), Box<dyn std::error::Error>> {
    let mut input = Vec::new();
    let mut encoder = png::Encoder::new(&mut input, 128, 64);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header()?;
    let coords: Vec<_> = (0..64u8)
        .flat_map(|y| (0..128u8).flat_map(move |x| [x, y, 0, 255]))
        .collect();
    writer.write_image_data(&coords)?;
    writer.finish()?;
    let sheet = Sheet::decode(&input).ok_or("invalid test sheet")?;
    let read = |bytes: Vec<u8>| -> Result<_, Box<dyn std::error::Error>> {
        let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info()?;
        let mut pixels = vec![0; reader.output_buffer_size().ok_or("oversized")?];
        let frame = reader.next_frame(&mut pixels)?;
        Ok(move |x: usize, y: usize| pixels.as_chunks::<4>().0[frame.width as usize * y + x])
    };
    let hanging = read(
        sheet
            .project(32, 32, HANGING)
            .ok_or("missing hanging sprite")?,
    )?;
    assert_eq!(hanging(45, 14), [1, 12, 0, 255]);
    assert_eq!(hanging(0, 18), [71, 7, 0, 255]);
    let board = read(sheet.project(32, 32, STANDING).ok_or("missing sprite")?)?;
    assert_eq!(board(0, 56), [52, 3, 0, 255]);
    let editor = read(sheet.project(24, 26, EDITOR).ok_or("missing editor")?)?;
    assert_eq!(editor(21, 24), [0; 4]);
    assert_eq!(editor(22, 24), [4, 32, 0, 255]);
    assert!(Sheet::decode(&input[..16]).is_none());
    Ok(())
}
