package dev.moddedmc.companion;

import java.util.Arrays;

/**
 * Decoder for {@code moddedmc:compact_chunk} v5 ({@link Protocol#COMPACT_CHUNKS_V5}).
 * Mirrors {@code compact_chunk_v5.rs} bit-for-bit using a 12-bit adaptive binary range coder.
 */
final class CompactChunkV5 {
    private static final int SECTION_VOLUME = 4096;

    private CompactChunkV5() {}

    static final class BinRangeDecoder {
        private final byte[] data;
        private int pos;
        private long range = 0xFFFF_FFFFL;
        private long code = 0L;

        BinRangeDecoder(byte[] data) {
            this.data = data;
            for (int i = 0; i < 4; i++) {
                code = ((code << 8) | nextByte()) & 0xFFFF_FFFFL;
            }
        }

        private int nextByte() {
            return pos < data.length ? (data[pos++] & 0xFF) : 0;
        }

        int decodeBit(int[] probs, int idx) {
            int p = probs[idx];
            long bound = (range >>> 12) * p;
            int bit;
            if (code < bound) {
                range = bound;
                probs[idx] = p + ((4096 - p) >>> 4);
                bit = 0;
            } else {
                code = (code - bound) & 0xFFFF_FFFFL;
                range = (range - bound) & 0xFFFF_FFFFL;
                probs[idx] = p - (p >>> 4);
                bit = 1;
            }
            while (range < 0x0100_0000L) {
                range = (range << 8) & 0xFFFF_FFFFL;
                code = ((code << 8) | nextByte()) & 0xFFFF_FFFFL;
            }
            return bit;
        }

        int decodeTree4(int[] probs, int base) {
            int node = 1;
            for (int s = 0; s < 4; s++) {
                int bit = decodeBit(probs, base + node);
                node = (node << 1) | bit;
            }
            return node - 16;
        }
    }

    static final class BlockModels {
        final int[] ae = new int[64];
        final int[] c0 = new int[512];
        final int[] c1 = new int[512];
        final int[] c2 = new int[256];
        final int[] c3 = new int[256];
        final int[] c4 = new int[128];
        final int[] aec = new int[64];
        final int[] lu = new int[8 * 4];
        final int[] lb = new int[8 * 16];
        final int[] le = new int[8];

        BlockModels() {
            Arrays.fill(ae, 3584);
            Arrays.fill(c0, 2048);
            Arrays.fill(c1, 2048);
            Arrays.fill(c2, 2048);
            Arrays.fill(c3, 2048);
            Arrays.fill(c4, 2048);
            Arrays.fill(aec, 2048);
            Arrays.fill(lu, 2048);
            Arrays.fill(lb, 2048);
            Arrays.fill(le, 2048);
        }

        private static boolean contains(int[] arr, int len, int val) {
            for (int k = 0; k < len; k++) {
                if (arr[k] == val) {
                    return true;
                }
            }
            return false;
        }

        int decodeLit(
                BinRangeDecoder dec,
                byte[] escapes,
                int[] escapePos,
                int[] mtf,
                int palLen,
                int[] excluded,
                int exclLen,
                int prevLit) {
            int rem = Math.max(0, palLen - exclLen);
            int adjRank;
            if (rem <= 1) {
                adjRank = 0;
            } else {
                int lctx = (prevLit << 2) | (rem > 4 ? 2 : 0) | (rem > 16 ? 1 : 0);
                int luBase = lctx << 2;
                int rank = -1;
                for (int u = 0; u < 3; u++) {
                    if (rem == u + 1 || dec.decodeBit(lu, luBase + u) == 0) {
                        rank = u;
                        break;
                    }
                }
                if (rank >= 0) {
                    adjRank = rank;
                } else {
                    int tailRem = rem - 3;
                    if (tailRem <= 1) {
                        adjRank = 3;
                    } else if (tailRem <= 16 || dec.decodeBit(le, lctx) == 0) {
                        adjRank = 3 + dec.decodeTree4(lb, lctx << 4);
                    } else {
                        if (escapePos[0] >= escapes.length) {
                            throw new IllegalArgumentException("compact_chunk v5 literal escape stream truncated");
                        }
                        adjRank = escapes[escapePos[0]++] & 0xFF;
                    }
                }
            }

            int seen = 0;
            int chosenPos = -1;
            for (int pos = 0; pos < palLen; pos++) {
                int item = mtf[pos];
                if (contains(excluded, exclLen, item)) {
                    continue;
                }
                if (seen == adjRank) {
                    chosenPos = pos;
                    break;
                }
                seen++;
            }
            if (chosenPos < 0) {
                throw new IllegalArgumentException("compact_chunk v5 literal rank out of range: " + adjRank);
            }
            int val = mtf[chosenPos];
            if (chosenPos > 0) {
                System.arraycopy(mtf, 0, mtf, 1, chosenPos);
                mtf[0] = val;
            }
            return val;
        }
    }

    static int[] decodeBlockSection(
            int palLen,
            int[] secDictIds,
            int[] prevTop,
            int[] aboveOf,
            int[] dictToLocal,
            BlockModels models,
            BinRangeDecoder dec,
            byte[] escapes,
            int[] escapePos,
            int[] mtf) {
        for (int i = 0; i < palLen; i++) {
            mtf[i] = i;
            dictToLocal[secDictIds[i]] = i;
        }

        int[] grid = new int[4352];
        Arrays.fill(grid, -1);
        for (int xz = 0; xz < 256; xz++) {
            int pt = prevTop[xz];
            if (pt >= 0 && pt < dictToLocal.length) {
                grid[xz] = dictToLocal[pt];
            }
        }
        byte[] isLit = new byte[4352];
        int run = 0;
        int prevLit = 0;
        int[] extra = new int[4];
        int[] excl = new int[5];
        int[] cands = new int[5];
        int[] weights = new int[5];

        for (int i = 256; i < 4352; i++) {
            int x = i & 15;
            int z = (i >> 4) & 15;
            int l = x > 0 ? grid[i - 1] : -1;
            int b = z > 0 ? grid[i - 16] : -1;
            int d = grid[i - 256];
            int pl = x > 0 ? isLit[i - 1] : 0;
            int pz = z > 0 ? isLit[i - 16] : 0;
            int py = isLit[i - 256];
            int sub = pl | (pz << 1) | (py << 2);
            int dr = x < 15 ? grid[i - 255] : -1;
            int df = z < 15 ? grid[i - 240] : -1;
            int abLoc = -1;
            if (d >= 0) {
                int abD = aboveOf[secDictIds[d]];
                if (abD >= 0 && abD < dictToLocal.length) {
                    abLoc = dictToLocal[abD];
                }
            }

            int val;
            if (l >= 0 && l == b && l == d) {
                int rb = run == 0 ? 0 : (run == 1 ? 1 : (run <= 7 ? 2 : 3));
                int eqAhead = (dr == l && df == l) ? 1 : 0;
                int ctx = sub | (rb << 3) | (eqAhead << 5);
                if (dec.decodeBit(models.ae, ctx) == 0) {
                    run++;
                    val = l;
                } else {
                    run = 0;
                    int ne = 0;
                    int[] src = {abLoc, dr, df, mtf[0]};
                    for (int cand : src) {
                        if (cand >= 0 && cand != l && !contains(extra, ne, cand)) {
                            extra[ne++] = cand;
                        }
                    }
                    int found = -1;
                    for (int ci = 0; ci < ne; ci++) {
                        int cand = extra[ci];
                        int actx = (ci << 4) | (sub << 1) | (cand == abLoc ? 1 : 0);
                        if (dec.decodeBit(models.aec, actx) == 0) {
                            found = cand;
                            break;
                        }
                    }
                    if (found >= 0) {
                        val = found;
                    } else {
                        isLit[i] = 1;
                        excl[0] = l;
                        System.arraycopy(extra, 0, excl, 1, ne);
                        val = models.decodeLit(dec, escapes, escapePos, mtf, palLen, excl, ne + 1, prevLit);
                    }
                }
            } else {
                run = 0;
                int hl = (x > 0 && z > 0) ? grid[i - 17] : -1;
                int vw = x > 0 ? grid[i - 257] : -1;
                int vf = z > 0 ? grid[i - 272] : -1;
                int g1 = (hl >= 0 && hl == l && b >= 0 && b != l) ? b
                        : ((hl >= 0 && hl == b && l >= 0 && l != b) ? l : -1);
                int g2 = (vw >= 0 && vw == l && d >= 0 && d != l) ? d
                        : ((vw >= 0 && vw == d && l >= 0 && l != d) ? l : -1);
                int g3 = (vf >= 0 && vf == b && d >= 0 && d != b) ? d
                        : ((vf >= 0 && vf == d && b >= 0 && b != d) ? b : -1);

                int nc = 0;
                nc = addCand(cands, weights, nc, l, 6);
                nc = addCand(cands, weights, nc, b, 6);
                nc = addCand(cands, weights, nc, d, 5);
                nc = addCand(cands, weights, nc, dr, 2);
                nc = addCand(cands, weights, nc, df, 2);
                nc = addCand(cands, weights, nc, abLoc, 3);
                for (int k = 0; k < nc; k++) {
                    int c = cands[k];
                    if (c == g1) weights[k] += 4;
                    if (c == g2) weights[k] += 4;
                    if (c == g3) weights[k] += 4;
                }
                for (int k = 1; k < nc; k++) {
                    int cv = cands[k];
                    int wv = weights[k];
                    int j = k;
                    while (j > 0 && weights[j - 1] < wv) {
                        cands[j] = cands[j - 1];
                        weights[j] = weights[j - 1];
                        j--;
                    }
                    cands[j] = cv;
                    weights[j] = wv;
                }

                int found = -1;
                for (int ci = 0; ci < nc; ci++) {
                    int c = cands[ci];
                    int inL = c == l ? 1 : 0;
                    int inB = c == b ? 1 : 0;
                    int inD = c == d ? 1 : 0;
                    int grad = (c == g1 || c == g2 || c == g3) ? 1 : 0;
                    int ahead = (c == dr || c == df) ? 1 : 0;
                    int ab = c == abLoc ? 1 : 0;
                    int bit;
                    if (ci == 0) {
                        int idx = (sub << 6) | (inL << 5) | (inB << 4) | (inD << 3)
                                | (grad << 2) | (ahead << 1) | ab;
                        bit = dec.decodeBit(models.c0, idx);
                    } else if (ci == 1) {
                        int idx = (sub << 6) | (inL << 5) | (inB << 4) | (inD << 3)
                                | (grad << 2) | (ahead << 1) | ab;
                        bit = dec.decodeBit(models.c1, idx);
                    } else if (ci == 2) {
                        int idx = (sub << 5) | (inL << 4) | (inB << 3) | (inD << 2)
                                | ((grad | ahead) << 1) | ab;
                        bit = dec.decodeBit(models.c2, idx);
                    } else if (ci == 3) {
                        int idx = (sub << 5) | (inL << 4) | (inB << 3) | (inD << 2)
                                | ((grad | ahead) << 1) | ab;
                        bit = dec.decodeBit(models.c3, idx);
                    } else {
                        int idx = (sub << 4) | ((inL | inB | inD) << 3)
                                | (grad << 2) | (ahead << 1) | ab;
                        bit = dec.decodeBit(models.c4, idx);
                    }
                    if (bit == 0) {
                        found = c;
                        break;
                    }
                }
                if (found >= 0) {
                    val = found;
                } else {
                    isLit[i] = 1;
                    val = models.decodeLit(dec, escapes, escapePos, mtf, palLen, cands, nc, prevLit);
                }
            }

            grid[i] = val;
            if (d >= 0 && val != d) {
                aboveOf[secDictIds[d]] = secDictIds[val];
            }
            prevLit = isLit[i] != 0 ? 1 : 0;
        }

        for (int xz = 0; xz < 256; xz++) {
            prevTop[xz] = secDictIds[grid[256 + 3840 + xz]];
        }
        for (int i = 0; i < palLen; i++) {
            dictToLocal[secDictIds[i]] = -1;
        }
        int[] vals = new int[SECTION_VOLUME];
        System.arraycopy(grid, 256, vals, 0, SECTION_VOLUME);
        return vals;
    }

    private static boolean contains(int[] arr, int len, int val) {
        for (int k = 0; k < len; k++) {
            if (arr[k] == val) {
                return true;
            }
        }
        return false;
    }

    private static int addCand(int[] cands, int[] weights, int nc, int v, int bw) {
        if (v < 0) {
            return nc;
        }
        for (int k = 0; k < nc; k++) {
            if (cands[k] == v) {
                weights[k] += bw;
                return nc;
            }
        }
        if (nc < 5) {
            cands[nc] = v;
            weights[nc] = bw;
            return nc + 1;
        }
        return nc;
    }

    static final class LightModels {
        final int[] resZero = new int[64];
        final int[] resMatch = new int[4];
        final int[] resTree = new int[4 * 16];
        final int[] nibZero = new int[32];
        final int[] nibTree = new int[4 * 16];

        LightModels() {
            Arrays.fill(resZero, 3800);
            Arrays.fill(resMatch, 2048);
            Arrays.fill(resTree, 2048);
            Arrays.fill(nibZero, 3800);
            Arrays.fill(nibTree, 2048);
        }

        void decodeResidual(byte[] res, boolean sky, BinRangeDecoder dec) {
            int sb = sky ? 1 : 0;
            int zrun = 0;
            for (int step = 0; step < SECTION_VOLUME; step++) {
                int yScan = step >> 8;
                int y = sky ? (15 - yScan) : yScan;
                int z = (step >> 4) & 15;
                int x = step & 15;
                int i = (y << 8) | (z << 4) | x;
                int l = x > 0 ? (res[i - 1] & 0xF) : 0;
                int b = z > 0 ? (res[i - 16] & 0xF) : 0;
                int d = yScan > 0 ? (res[sky ? (i + 256) : (i - 256)] & 0xF) : 0;
                int pnz = (l | b | d) != 0 ? 1 : 0;
                int cntNz = (l != 0 ? 1 : 0) + (b != 0 ? 1 : 0) + (d != 0 ? 1 : 0);
                int border = (x == 0 || x == 15 || z == 0 || z == 15) ? 1 : 0;
                int rb = zrun == 0 ? 0 : (zrun <= 3 ? 1 : (zrun <= 15 ? 2 : 3));
                int zctx = (sb << 5) | (Math.min(cntNz, 3) << 3) | (border << 2) | rb;
                if (dec.decodeBit(resZero, zctx) == 0) {
                    res[i] = 0;
                    zrun++;
                } else {
                    zrun = 0;
                    int nbr = (d != 0 && (d == l || d == b)) ? d
                            : (l != 0 ? l : (d != 0 ? d : b));
                    if (nbr != 0) {
                        int mctx = (sb << 1) | (cntNz >= 2 ? 1 : 0);
                        if (dec.decodeBit(resMatch, mctx) == 0) {
                            res[i] = (byte) nbr;
                            continue;
                        }
                    }
                    int v = dec.decodeTree4(resTree, ((sb << 1) | pnz) << 4) + 1;
                    res[i] = (byte) v;
                }
            }
        }

        void decodeNibbles(byte[] nibs, boolean sky, BinRangeDecoder dec) {
            int sb = sky ? 1 : 0;
            int zrun = 0;
            for (int step = 0; step < SECTION_VOLUME; step++) {
                int yScan = step >> 8;
                int y = sky ? (15 - yScan) : yScan;
                int z = (step >> 4) & 15;
                int x = step & 15;
                int i = (y << 8) | (z << 4) | x;
                int l = x > 0 ? (nibs[i - 1] & 0xF)
                        : (z > 0 ? (nibs[i - 16] & 0xF)
                                : (yScan > 0 ? (nibs[sky ? (i + 256) : (i - 256)] & 0xF) : 0));
                int b = z > 0 ? (nibs[i - 16] & 0xF) : l;
                int d = yScan > 0 ? (nibs[sky ? (i + 256) : (i - 256)] & 0xF) : l;
                int allEq = (l == b && l == d) ? 1 : 0;
                int pred;
                if (allEq != 0) {
                    pred = l;
                } else if (sky) {
                    if (d == l || d == b) {
                        pred = d;
                    } else if (l == b) {
                        pred = l;
                    } else {
                        pred = d;
                    }
                } else {
                    pred = Math.max(0, Math.max(l, Math.max(b, d)) - 1);
                }
                int rb = zrun == 0 ? 0 : (zrun <= 3 ? 1 : (zrun <= 15 ? 2 : 3));
                int extreme = (pred == 0 || pred == 15) ? 1 : 0;
                int zctx = (sb << 4) | (allEq << 3) | (extreme << 2) | rb;
                if (dec.decodeBit(nibZero, zctx) == 0) {
                    nibs[i] = (byte) pred;
                    zrun++;
                } else {
                    int delta = dec.decodeTree4(nibTree, ((sb << 1) | allEq) << 4) + 1;
                    nibs[i] = (byte) ((pred + delta) & 0xF);
                    zrun = 0;
                }
            }
        }
    }
}
