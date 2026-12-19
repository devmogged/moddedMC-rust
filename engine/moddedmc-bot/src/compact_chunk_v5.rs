//! Decoder for negotiated `moddedmc:compact_chunk` v5 block sections.

use pumpkin_data::BlockStateId;

const SECTION_VOLUME: usize = 4096;

#[inline]
const fn update_prob(prob: &mut u16, bit: u32) {
    if bit == 0 {
        *prob += (4096 - *prob) >> 4;
    } else {
        *prob -= *prob >> 4;
    }
}

pub struct BinRangeDecoder<'a> {
    data: &'a [u8],
    pos: usize,
    range: u32,
    code: u32,
}

impl<'a> BinRangeDecoder<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        let mut dec = Self {
            data,
            pos: 0,
            range: u32::MAX,
            code: 0,
        };
        for _ in 0..4 {
            dec.code = (dec.code << 8) | u32::from(dec.next_byte());
        }
        dec
    }

    #[inline]
    const fn next_byte(&mut self) -> u8 {
        if self.pos < self.data.len() {
            let b = self.data[self.pos];
            self.pos += 1;
            b
        } else {
            0
        }
    }

    #[inline]
    fn decode_bit(&mut self, prob: &mut u16) -> u32 {
        let bound = (self.range >> 12) * u32::from(*prob);
        let bit = if self.code < bound {
            self.range = bound;
            0
        } else {
            self.code -= bound;
            self.range -= bound;
            1
        };
        update_prob(prob, bit);
        while self.range < 0x0100_0000 {
            self.range <<= 8;
            self.code = (self.code << 8) | u32::from(self.next_byte());
        }
        bit
    }

    #[inline]
    fn decode_tree4(&mut self, probs: &mut [u16; 16]) -> usize {
        let mut node = 1usize;
        for _ in 0..4 {
            let bit = self.decode_bit(&mut probs[node]);
            node = (node << 1) | (bit as usize);
        }
        node - 16
    }
}

pub struct V5BlockModels {
    ae: [u16; 64],
    c0: [u16; 512],
    c1: [u16; 512],
    c2: [u16; 256],
    c3: [u16; 256],
    c4: [u16; 128],
    aec: [u16; 64],
    lu: [[u16; 4]; 8],
    lb: [[u16; 16]; 8],
    le: [u16; 8],
}

impl V5BlockModels {
    pub const fn new() -> Self {
        Self {
            ae: [3584; 64],
            c0: [2048; 512],
            c1: [2048; 512],
            c2: [2048; 256],
            c3: [2048; 256],
            c4: [2048; 128],
            aec: [2048; 64],
            lu: [[2048; 4]; 8],
            lb: [[2048; 16]; 8],
            le: [2048; 8],
        }
    }

    #[inline]
    fn decode_lit(
        &mut self,
        dec: &mut BinRangeDecoder<'_>,
        escapes: &[u8],
        escape_pos: &mut usize,
        mtf: &mut [u16],
        excluded: &[i16],
        prev_lit: usize,
    ) -> Result<u16, String> {
        let rem = mtf.len().saturating_sub(excluded.len());
        let adj_rank = if rem <= 1 {
            0
        } else {
            let lctx = (prev_lit << 2) | (usize::from(rem > 4) << 1) | usize::from(rem > 16);
            let mut rank = None;
            for (u, prob) in self.lu[lctx].iter_mut().enumerate().take(3) {
                if rem == u + 1 {
                    rank = Some(u);
                    break;
                }
                if dec.decode_bit(prob) == 0 {
                    rank = Some(u);
                    break;
                }
            }
            if let Some(r) = rank {
                r
            } else {
                let tail_rem = rem - 3;
                if tail_rem <= 1 {
                    3
                } else if tail_rem <= 16 || dec.decode_bit(&mut self.le[lctx]) == 0 {
                    3 + dec.decode_tree4(&mut self.lb[lctx])
                } else {
                    let esc = *escapes
                        .get(*escape_pos)
                        .ok_or("compact chunk v5 literal escape stream truncated")?;
                    *escape_pos += 1;
                    usize::from(esc)
                }
            }
        };

        let mut seen = 0usize;
        let mut chosen_pos = None;
        for (pos, &item) in mtf.iter().enumerate() {
            if excluded.contains(&(item as i16)) {
                continue;
            }
            if seen == adj_rank {
                chosen_pos = Some(pos);
                break;
            }
            seen += 1;
        }
        let pos = chosen_pos.ok_or("compact chunk v5 literal rank out of range")?;
        let val = mtf[pos];
        if pos > 0 {
            mtf.copy_within(0..pos, 1);
            mtf[0] = val;
        }
        Ok(val)
    }
}

#[expect(clippy::too_many_arguments, clippy::too_many_lines)]
pub fn decode_block_section_v5(
    palette: &[BlockStateId],
    sec_dict_ids: &[usize],
    prev_top: &mut [i16; 256],
    above_of: &mut [i16],
    dict_to_local: &mut [i16],
    models: &mut V5BlockModels,
    dec: &mut BinRangeDecoder<'_>,
    escapes: &[u8],
    escape_pos: &mut usize,
    mtf: &mut Vec<u16>,
) -> Result<Box<[BlockStateId]>, String> {
    let pal_len = palette.len();
    mtf.clear();
    mtf.extend(0..pal_len as u16);

    for (loc, &d_idx) in sec_dict_ids.iter().enumerate() {
        dict_to_local[d_idx] = loc as i16;
    }

    let mut grid = [-1i16; 4352];
    for xz in 0..256 {
        let pt = prev_top[xz];
        if pt >= 0 && (pt as usize) < dict_to_local.len() {
            grid[xz] = dict_to_local[pt as usize];
        }
    }
    let mut is_lit = [0u8; 4352];
    let mut run = 0u32;
    let mut prev_lit = 0usize;

    for i in 256..4352 {
        let x = i & 15;
        let z = (i >> 4) & 15;
        let l = if x > 0 { grid[i - 1] } else { -1 };
        let b = if z > 0 { grid[i - 16] } else { -1 };
        let d = grid[i - 256];
        let pl = if x > 0 { is_lit[i - 1] } else { 0 };
        let pz = if z > 0 { is_lit[i - 16] } else { 0 };
        let py = is_lit[i - 256];
        let sub = usize::from(pl | (pz << 1) | (py << 2));
        let dr = if x < 15 { grid[i - 255] } else { -1 };
        let df = if z < 15 { grid[i - 240] } else { -1 };
        let ab_loc = if d >= 0 {
            let ab_d = above_of[sec_dict_ids[d as usize]];
            if ab_d >= 0 && (ab_d as usize) < dict_to_local.len() {
                dict_to_local[ab_d as usize]
            } else {
                -1
            }
        } else {
            -1
        };

        let val = if l >= 0 && l == b && l == d {
            let rb = match run {
                0 => 0,
                1 => 1,
                2..=7 => 2,
                _ => 3,
            };
            let eq_ahead = usize::from(dr == l && df == l);
            let ctx = sub | (rb << 3) | (eq_ahead << 5);
            if dec.decode_bit(&mut models.ae[ctx]) == 0 {
                run += 1;
                l
            } else {
                run = 0;
                let mut extra = [-1i16; 4];
                let mut ne = 0usize;
                for cand in [ab_loc, dr, df, mtf[0] as i16] {
                    if cand >= 0 && cand != l && !extra[..ne].contains(&cand) {
                        extra[ne] = cand;
                        ne += 1;
                    }
                }
                let mut found = None;
                for (ci, &cand) in extra[..ne].iter().enumerate() {
                    let actx = (ci << 4) | (sub << 1) | usize::from(cand == ab_loc);
                    if dec.decode_bit(&mut models.aec[actx]) == 0 {
                        found = Some(cand);
                        break;
                    }
                }
                if let Some(v) = found {
                    v
                } else {
                    is_lit[i] = 1;
                    let mut excl = [0i16; 5];
                    excl[0] = l;
                    excl[1..=ne].copy_from_slice(&extra[..ne]);
                    models.decode_lit(dec, escapes, escape_pos, mtf, &excl[..=ne], prev_lit)? as i16
                }
            }
        } else {
            run = 0;
            let hl = if x > 0 && z > 0 { grid[i - 17] } else { -1 };
            let vw = if x > 0 { grid[i - 257] } else { -1 };
            let vf = if z > 0 { grid[i - 272] } else { -1 };
            let g1 = if hl >= 0 && hl == l && b >= 0 && b != l {
                b
            } else if hl >= 0 && hl == b && l >= 0 && l != b {
                l
            } else {
                -1
            };
            let g2 = if vw >= 0 && vw == l && d >= 0 && d != l {
                d
            } else if vw >= 0 && vw == d && l >= 0 && l != d {
                l
            } else {
                -1
            };
            let g3 = if vf >= 0 && vf == b && d >= 0 && d != b {
                d
            } else if vf >= 0 && vf == d && b >= 0 && b != d {
                b
            } else {
                -1
            };

            let mut cands = [-1i16; 5];
            let mut weights = [0i32; 5];
            let mut nc = 0usize;
            for (v, bw) in [(l, 6), (b, 6), (d, 5), (dr, 2), (df, 2), (ab_loc, 3)] {
                if v < 0 {
                    continue;
                }
                if let Some(pos) = cands[..nc].iter().position(|&c| c == v) {
                    weights[pos] += bw;
                } else if nc < 5 {
                    cands[nc] = v;
                    weights[nc] = bw;
                    nc += 1;
                }
            }
            for k in 0..nc {
                let c = cands[k];
                if c == g1 {
                    weights[k] += 4;
                }
                if c == g2 {
                    weights[k] += 4;
                }
                if c == g3 {
                    weights[k] += 4;
                }
            }
            for k in 1..nc {
                let cv = cands[k];
                let wv = weights[k];
                let mut j = k;
                while j > 0 && weights[j - 1] < wv {
                    cands[j] = cands[j - 1];
                    weights[j] = weights[j - 1];
                    j -= 1;
                }
                cands[j] = cv;
                weights[j] = wv;
            }

            let mut found = None;
            for (ci, &c) in cands[..nc].iter().enumerate() {
                let in_l = usize::from(c == l);
                let in_b = usize::from(c == b);
                let in_d = usize::from(c == d);
                let grad = usize::from(c == g1 || c == g2 || c == g3);
                let ahead = usize::from(c == dr || c == df);
                let ab = usize::from(c == ab_loc);
                let prob = match ci {
                    0 => {
                        &mut models.c0[(sub << 6)
                            | (in_l << 5)
                            | (in_b << 4)
                            | (in_d << 3)
                            | (grad << 2)
                            | (ahead << 1)
                            | ab]
                    }
                    1 => {
                        &mut models.c1[(sub << 6)
                            | (in_l << 5)
                            | (in_b << 4)
                            | (in_d << 3)
                            | (grad << 2)
                            | (ahead << 1)
                            | ab]
                    }
                    2 => {
                        &mut models.c2[(sub << 5)
                            | (in_l << 4)
                            | (in_b << 3)
                            | (in_d << 2)
                            | ((grad | ahead) << 1)
                            | ab]
                    }
                    3 => {
                        &mut models.c3[(sub << 5)
                            | (in_l << 4)
                            | (in_b << 3)
                            | (in_d << 2)
                            | ((grad | ahead) << 1)
                            | ab]
                    }
                    _ => {
                        &mut models.c4[(sub << 4)
                            | ((in_l | in_b | in_d) << 3)
                            | (grad << 2)
                            | (ahead << 1)
                            | ab]
                    }
                };
                if dec.decode_bit(prob) == 0 {
                    found = Some(c);
                    break;
                }
            }
            if let Some(v) = found {
                v
            } else {
                is_lit[i] = 1;
                models.decode_lit(dec, escapes, escape_pos, mtf, &cands[..nc], prev_lit)? as i16
            }
        };

        grid[i] = val;
        if d >= 0 && val != d {
            above_of[sec_dict_ids[d as usize]] = sec_dict_ids[val as usize] as i16;
        }
        prev_lit = usize::from(is_lit[i] != 0);
    }

    for (xz, slot) in prev_top.iter_mut().enumerate() {
        *slot = sec_dict_ids[grid[256 + 3840 + xz] as usize] as i16;
    }
    for &d_idx in sec_dict_ids {
        dict_to_local[d_idx] = -1;
    }

    let mut out = Vec::with_capacity(SECTION_VOLUME);
    for &loc in &grid[256..4352] {
        out.push(
            *palette
                .get(loc as usize)
                .ok_or("compact chunk v5 palette index out of range")?,
        );
    }
    Ok(out.into_boxed_slice())
}
