//! Decoder for negotiated `moddedmc:compact_chunk` v4 and v5 batches.

use pumpkin_data::{BlockStateId, packet::CURRENT_MC_VERSION};
use pumpkin_protocol::ser::{NetworkReadExt as _, NetworkReadSliceExt as _};

use crate::terrain::Section;

pub const CHANNEL: &str = "moddedmc:compact_chunk";
const VERSION_V4: u8 = 4;
const VERSION_V5: u8 = 5;
const BIOME_REPEAT_TAG: u8 = 0xFF;
const SECTION_VOLUME: usize = 4096;

const NUM_CTX: usize = 106;
const CTX_LIT2_BASE: usize = 64;
const CTX_LIT3_BASE: usize = 66;
const CTX_LIT_BASE: usize = 68;
const CTX_LIGHT_ZERO_BASE: usize = 70;
const CTX_LIGHT_NZ_BASE: usize = 102;
const MAX_ARITY: usize = 16;

const fn ctx_arity(ctx: usize) -> usize {
    if ctx < 32 {
        2
    } else if ctx < 56 {
        3
    } else if ctx < 64 {
        4
    } else if ctx < 66 {
        2
    } else if ctx < 68 {
        3
    } else if ctx < 70 {
        16
    } else if ctx < 102 {
        2
    } else {
        15
    }
}

struct RangeModel {
    freqs: [[u16; MAX_ARITY]; NUM_CTX],
    totals: [u16; NUM_CTX],
}

impl RangeModel {
    fn new() -> Self {
        let mut freqs = [[0u16; MAX_ARITY]; NUM_CTX];
        let mut totals = [0u16; NUM_CTX];
        for ctx in 0..NUM_CTX {
            let a = ctx_arity(ctx);
            for slot in freqs[ctx].iter_mut().take(a) {
                *slot = 1;
            }
            if (8..32).contains(&ctx) || (CTX_LIGHT_ZERO_BASE..CTX_LIGHT_NZ_BASE).contains(&ctx) {
                freqs[ctx][0] = 16;
                totals[ctx] = 17;
            } else {
                totals[ctx] = a as u16;
            }
        }
        Self { freqs, totals }
    }

    #[inline]
    fn update(&mut self, ctx: usize, sym: usize) {
        self.freqs[ctx][sym] += 16;
        self.totals[ctx] += 16;
        if self.totals[ctx] > 16_000 {
            let a = ctx_arity(ctx);
            let mut sum = 0u16;
            for slot in self.freqs[ctx].iter_mut().take(a) {
                *slot = (*slot + 1) >> 1;
                sum += *slot;
            }
            self.totals[ctx] = sum;
        }
    }
}

struct RangeDecoder<'a> {
    data: &'a [u8],
    pos: usize,
    range: u32,
    code: u32,
    model: RangeModel,
}

impl<'a> RangeDecoder<'a> {
    fn new(data: &'a [u8]) -> Self {
        let mut dec = Self {
            data,
            pos: 0,
            range: u32::MAX,
            code: 0,
            model: RangeModel::new(),
        };
        for _ in 0..4 {
            dec.code = (dec.code << 8) | u32::from(dec.next_byte());
        }
        dec
    }

    #[inline]
    fn next_byte(&mut self) -> u8 {
        if let Some(&b) = self.data.get(self.pos) {
            self.pos += 1;
            b
        } else {
            0
        }
    }

    #[inline]
    fn decode(&mut self, ctx: usize) -> usize {
        let tot = u32::from(self.model.totals[ctx]);
        let step = self.range / tot;
        let target = (self.code / step).min(tot - 1);
        let mut cum = 0u32;
        let mut sym = 0usize;
        let a = ctx_arity(ctx);
        while sym + 1 < a {
            let f = u32::from(self.model.freqs[ctx][sym]);
            if cum + f > target {
                break;
            }
            cum += f;
            sym += 1;
        }
        self.code = self.code.wrapping_sub(cum * step);
        self.range = u32::from(self.model.freqs[ctx][sym]) * step;
        while self.range < 0x0100_0000 {
            self.range <<= 8;
            self.code = (self.code << 8) | u32::from(self.next_byte());
        }
        self.model.update(ctx, sym);
        sym
    }
}

enum ParsedSection {
    Uniform(BlockStateId, usize),
    RangeCoded(Vec<BlockStateId>, Vec<usize>),
    Dense(Box<[BlockStateId]>),
}

struct ParsedChunk {
    x: i32,
    z: i32,
    sections: Vec<ParsedSection>,
}

fn state(id: i32) -> Result<BlockStateId, String> {
    u16::try_from(id)
        .ok()
        .and_then(BlockStateId::new)
        .ok_or_else(|| format!("invalid compact chunk block state {id}"))
}

fn var(bytes: &mut &[u8]) -> Result<i32, String> {
    bytes.get_var_int().map(|v| v.0).map_err(|e| e.to_string())
}

fn count(bytes: &mut &[u8], maximum: usize) -> Result<usize, String> {
    let raw = var(bytes)?;
    let n = usize::try_from(raw).map_err(|_| format!("negative compact chunk count {raw}"))?;
    if n > maximum {
        return Err(format!("compact chunk count {n} exceeds {maximum}"));
    }
    Ok(n)
}

#[expect(
    clippy::too_many_lines,
    reason = "mirrors compact_chunk.rs v4 section decoder"
)]
fn decode_block_section(
    palette: &[BlockStateId],
    rc: &mut RangeDecoder<'_>,
    escapes: &[u8],
    escape_pos: &mut usize,
    mtf: &mut Vec<u16>,
) -> Result<Box<[BlockStateId]>, String> {
    mtf.clear();
    mtf.extend(0..palette.len() as u16);
    let mut vals = vec![0u16; SECTION_VOLUME];
    let mut is_lit = [0u8; SECTION_VOLUME];
    let mut run = 0u32;
    let mut prev_rank_nz = 0usize;

    for i in 0..SECTION_VOLUME {
        let x = i & 15;
        let z = (i >> 4) & 15;
        let y = i >> 8;
        let l = if x > 0 { i32::from(vals[i - 1]) } else { -1 };
        let b = if z > 0 { i32::from(vals[i - 16]) } else { -1 };
        let d = if y > 0 { i32::from(vals[i - 256]) } else { -1 };
        let pl = if x > 0 { usize::from(is_lit[i - 1]) } else { 0 };
        let pz = if z > 0 {
            usize::from(is_lit[i - 16])
        } else {
            0
        };
        let py = if y > 0 {
            usize::from(is_lit[i - 256])
        } else {
            0
        };
        let sub = pl | (pz << 1) | (py << 2);

        let val: i32 = if l == b && l == d {
            let rb = match run {
                0 => 0,
                1 => 1,
                2..=7 => 2,
                _ => 3,
            };
            let sym = rc.decode(sub | (rb << 3));
            if sym == 0 {
                run += 1;
                l
            } else {
                is_lit[i] = 1;
                run = 0;
                -1
            }
        } else if l == b {
            run = 0;
            match rc.decode(32 + sub) {
                0 => l,
                1 => d,
                _ => {
                    is_lit[i] = 1;
                    -1
                }
            }
        } else if l == d {
            run = 0;
            match rc.decode(40 + sub) {
                0 => l,
                1 => b,
                _ => {
                    is_lit[i] = 1;
                    -1
                }
            }
        } else if b == d {
            run = 0;
            match rc.decode(48 + sub) {
                0 => l,
                1 => b,
                _ => {
                    is_lit[i] = 1;
                    -1
                }
            }
        } else {
            run = 0;
            match rc.decode(56 + sub) {
                0 => l,
                1 => b,
                2 => d,
                _ => {
                    is_lit[i] = 1;
                    -1
                }
            }
        };

        if is_lit[i] != 0 {
            let mut avail = 0usize;
            for &item in mtf.iter() {
                let it = i32::from(item);
                if it != l && it != b && it != d {
                    avail += 1;
                }
            }
            if avail == 0 {
                return Err("compact chunk literal had zero available palette entries".into());
            }
            let adj_rank = if avail == 1 {
                0
            } else {
                let r = if avail == 2 {
                    rc.decode(CTX_LIT2_BASE + prev_rank_nz)
                } else if avail == 3 {
                    rc.decode(CTX_LIT3_BASE + prev_rank_nz)
                } else {
                    let sym = rc.decode(CTX_LIT_BASE + prev_rank_nz);
                    if sym < 15 {
                        sym
                    } else {
                        let &esc = escapes
                            .get(*escape_pos)
                            .ok_or("compact chunk literal escape out of bounds")?;
                        *escape_pos += 1;
                        usize::from(esc)
                    }
                };
                prev_rank_nz = usize::from(r != 0);
                r
            };
            let mut seen = 0usize;
            let mut found = None;
            for (pos, &item) in mtf.iter().enumerate() {
                let it = i32::from(item);
                if it == l || it == b || it == d {
                    continue;
                }
                if seen == adj_rank {
                    found = Some((pos, item));
                    break;
                }
                seen += 1;
            }
            let (rank, target) = found.ok_or("compact chunk literal rank out of palette bounds")?;
            if rank > 0 {
                mtf.copy_within(0..rank, 1);
                mtf[0] = target;
            }
            vals[i] = target;
        } else {
            vals[i] = u16::try_from(val).map_err(|_| "compact chunk invalid neighbor value")?;
        }
    }

    let mut states = Vec::with_capacity(SECTION_VOLUME);
    for idx in vals {
        states.push(
            *palette
                .get(usize::from(idx))
                .ok_or("compact chunk decoded palette index out of range")?,
        );
    }
    Ok(states.into_boxed_slice())
}

fn skip_compact_biomes(bytes: &mut &[u8], section_index: usize) -> Result<(), String> {
    let tag = bytes.get_u8().map_err(|e| e.to_string())?;
    if tag == BIOME_REPEAT_TAG {
        if section_index == 0 {
            return Err("compact_chunk biome repeat tag on section 0".into());
        }
        return Ok(());
    }
    let bits = usize::from(tag);
    match bits {
        0 => {
            var(bytes)?;
        }
        1..=3 => {
            for _ in 0..count(bytes, 1 << bits)? {
                var(bytes)?;
            }
            let packed_len = count(bytes, 64)?;
            bytes
                .read_slice_borrowed(packed_len * 8)
                .map_err(|e| e.to_string())?;
        }
        4..=16 => {
            let packed_len = count(bytes, 64)?;
            bytes
                .read_slice_borrowed(packed_len * 8)
                .map_err(|e| e.to_string())?;
        }
        _ => return Err(format!("invalid compact biome palette width {bits}")),
    }
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "mirrors compact_chunk.rs v4 batch wire layout"
)]
pub fn decode_batch(mut bytes: &[u8]) -> Result<Vec<(i32, i32, Vec<Section>)>, String> {
    let version = bytes.get_u8().map_err(|e| e.to_string())?;
    if version != VERSION_V4 && version != VERSION_V5 {
        return Err(format!("unsupported compact_chunk version {version}"));
    }
    let chunk_count = count(&mut bytes, 256)?;
    let dict_len = count(&mut bytes, 65_536)?;
    let mut dict = Vec::with_capacity(dict_len);
    for _ in 0..dict_len {
        dict.push(state(var(&mut bytes)?)?);
    }

    let mut parsed_chunks = Vec::with_capacity(chunk_count);
    for _ in 0..chunk_count {
        let x = bytes.get_i32_be().map_err(|e| e.to_string())?;
        let z = bytes.get_i32_be().map_err(|e| e.to_string())?;
        let num_sections = usize::from(bytes.get_u8().map_err(|e| e.to_string())?);
        if num_sections > 24 {
            return Err(format!("compact chunk has {num_sections} sections"));
        }
        let mut sections = Vec::with_capacity(num_sections);
        for section_index in 0..num_sections {
            let mode = bytes.get_u8().map_err(|e| e.to_string())?;
            let section = match mode {
                0 => {
                    let idx = count(&mut bytes, dict.len())?;
                    ParsedSection::Uniform(
                        *dict
                            .get(idx)
                            .ok_or("compact chunk dict index out of range")?,
                        idx,
                    )
                }
                1 => {
                    let _bits = bytes.get_u8().map_err(|e| e.to_string())?;
                    let pal_len = count(&mut bytes, 256)?;
                    let mut pal = Vec::with_capacity(pal_len);
                    let mut dict_ids = Vec::with_capacity(pal_len);
                    for _ in 0..pal_len {
                        let idx = count(&mut bytes, dict.len())?;
                        pal.push(
                            *dict
                                .get(idx)
                                .ok_or("compact chunk dict index out of range")?,
                        );
                        dict_ids.push(idx);
                    }
                    ParsedSection::RangeCoded(pal, dict_ids)
                }
                2 => {
                    let bits = usize::from(bytes.get_u8().map_err(|e| e.to_string())?);
                    if !(1..=16).contains(&bits) {
                        return Err(format!("invalid compact block width {bits}"));
                    }
                    let pal_len = count(&mut bytes, 4096)?;
                    let mut pal = Vec::with_capacity(pal_len);
                    for _ in 0..pal_len {
                        pal.push(state(var(&mut bytes)?)?);
                    }
                    let packed_len = count(&mut bytes, 4096)?;
                    let per_word = 64 / bits;
                    let mask = (1u64 << bits) - 1;
                    let mut states = Vec::with_capacity(SECTION_VOLUME);
                    for _ in 0..packed_len {
                        let word = bytes.get_u64_be().map_err(|e| e.to_string())?;
                        for offset in 0..per_word {
                            if states.len() >= SECTION_VOLUME {
                                break;
                            }
                            let id = ((word >> (offset * bits)) & mask) as usize;
                            if pal.is_empty() {
                                states.push(state(id as i32)?);
                            } else {
                                states
                                    .push(*pal.get(id).ok_or(
                                        "compact chunk mode-2 palette index out of range",
                                    )?);
                            }
                        }
                    }
                    if states.len() != SECTION_VOLUME {
                        return Err("compact chunk mode-2 section truncated".into());
                    }
                    ParsedSection::Dense(states.into_boxed_slice())
                }
                other => return Err(format!("invalid compact chunk block mode {other}")),
            };
            sections.push(section);
            skip_compact_biomes(&mut bytes, section_index)?;
        }

        let be_count = count(&mut bytes, 65_536)?;
        for _ in 0..be_count {
            bytes.get_u8().map_err(|e| e.to_string())?;
            bytes.get_i16_be().map_err(|e| e.to_string())?;
            var(&mut bytes)?;
            bytes
                .get_nbt(&CURRENT_MC_VERSION)
                .map_err(|e| e.to_string())?;
        }
        parsed_chunks.push(ParsedChunk { x, z, sections });
    }

    // Skip light headers (bot terrain only needs block states).
    for _ in 0..chunk_count {
        let num_light_sections = usize::from(bytes.get_u8().map_err(|e| e.to_string())?);
        for _ in 0..(num_light_sections * 2) {
            let mode = bytes.get_u8().map_err(|e| e.to_string())?;
            if mode == 1 {
                bytes.get_u8().map_err(|e| e.to_string())?;
            } else if mode > 4 {
                return Err(format!("invalid compact chunk light mode {mode}"));
            }
        }
    }

    let escapes_len = count(&mut bytes, 4 * 1024 * 1024)?;
    let escapes = bytes
        .read_slice_borrowed(escapes_len)
        .map_err(|e| e.to_string())?;
    let rc_len = count(&mut bytes, 16 * 1024 * 1024)?;
    let rc_bytes = bytes
        .read_slice_borrowed(rc_len)
        .map_err(|e| e.to_string())?;

    let mut escape_pos = 0usize;
    let mut mtf = Vec::with_capacity(256);
    let mut out = Vec::with_capacity(parsed_chunks.len());
    if version == VERSION_V5 {
        let mut dec = crate::compact_chunk_v5::BinRangeDecoder::new(rc_bytes);
        let mut models = crate::compact_chunk_v5::V5BlockModels::new();
        let mut above_of = vec![-1i16; dict.len()];
        let mut dict_to_local = vec![-1i16; dict.len()];
        for chunk in parsed_chunks {
            let mut prev_top = [-1i16; 256];
            let mut sections = Vec::with_capacity(chunk.sections.len());
            for section in chunk.sections {
                let decoded = match section {
                    ParsedSection::Uniform(s, d_idx) => {
                        prev_top.fill(d_idx as i16);
                        Section::Uniform(s)
                    }
                    ParsedSection::Dense(s) => {
                        prev_top.fill(-1);
                        Section::Dense(s)
                    }
                    ParsedSection::RangeCoded(pal, dict_ids) => {
                        Section::Dense(crate::compact_chunk_v5::decode_block_section_v5(
                            &pal,
                            &dict_ids,
                            &mut prev_top,
                            &mut above_of,
                            &mut dict_to_local,
                            &mut models,
                            &mut dec,
                            escapes,
                            &mut escape_pos,
                            &mut mtf,
                        )?)
                    }
                };
                sections.push(decoded);
            }
            out.push((chunk.x, chunk.z, sections));
        }
    } else {
        let mut rc = RangeDecoder::new(rc_bytes);
        for chunk in parsed_chunks {
            let mut sections = Vec::with_capacity(chunk.sections.len());
            for section in chunk.sections {
                let decoded = match section {
                    ParsedSection::Uniform(s, _) => Section::Uniform(s),
                    ParsedSection::Dense(s) => Section::Dense(s),
                    ParsedSection::RangeCoded(pal, _) => Section::Dense(decode_block_section(
                        &pal,
                        &mut rc,
                        escapes,
                        &mut escape_pos,
                        &mut mtf,
                    )?),
                };
                sections.push(decoded);
            }
            out.push((chunk.x, chunk.z, sections));
        }
    }
    Ok(out)
}
