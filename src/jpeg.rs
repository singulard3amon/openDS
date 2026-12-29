//! Baseline JPEG decoder for the converted movies (`tools/convert_movies.sh`: ffmpeg's
//! Motion-JPEG, yuvj420p): 8-bit Huffman frames (SOF0/SOF1), DQT, DHT (the
//! standard tables of ITU T.81 Annex K when a frame has none, as some MJPEG writers do), DRI
//! restart markers, one interleaved scan, sampling up to 2x2. The output is the Y, Cb and Cr
//! planes (full-range, JFIF), which the movie player hands to the GPU as three textures; the
//! shader does the chroma upsampling and the colour conversion ([`Planes::to_rgba`] for tests).
use crate::{fmt_err, Result};

/// A decoded frame: Y at `w` x `h`, Cb and Cr at `cw` x `ch` (half of it each way for 4:2:0).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Planes {
    pub w: usize,
    pub h: usize,
    pub cw: usize,
    pub ch: usize,
    pub y: Vec<u8>,
    pub cb: Vec<u8>,
    pub cr: Vec<u8>,
}

impl Planes {
    /// RGBA by JFIF's full-range conversion, chroma by nearest sample.
    pub fn to_rgba(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.w * self.h * 4);
        for j in 0..self.h {
            let cj = (j * self.ch / self.h.max(1)).min(self.ch.saturating_sub(1));
            for i in 0..self.w {
                let ci = (i * self.cw / self.w.max(1)).min(self.cw.saturating_sub(1));
                let y = self.y[j * self.w + i] as f32;
                let (cb, cr) = (self.cb[cj * self.cw + ci] as f32 - 128.0, self.cr[cj * self.cw + ci] as f32 - 128.0);
                let c = |v: f32| v.round().clamp(0.0, 255.0) as u8;
                out.extend_from_slice(&[c(y + 1.402 * cr), c(y - 0.344136 * cb - 0.714136 * cr), c(y + 1.772 * cb), 255]);
            }
        }
        out
    }
}

/// Zig-zag order: the n-th coefficient of a scan is block entry ZIGZAG[n].
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58,
    59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// T.81 Annex K.3: the standard Huffman tables (code counts per length 1-16, then symbols).
const STD_DC_LUMA: ([u8; 16], &[u8]) = ([0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0], &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
const STD_DC_CHROMA: ([u8; 16], &[u8]) = ([0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0], &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
const STD_AC_LUMA: ([u8; 16], &[u8]) = (
    [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d],
    &[
        0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52,
        0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45,
        0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83,
        0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6,
        0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8,
        0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
    ],
);
const STD_AC_CHROMA: ([u8; 16], &[u8]) = (
    [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77],
    &[
        0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71, 0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33,
        0x52, 0xf0, 0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44,
        0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a,
        0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4,
        0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7,
        0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
    ],
);

/// A canonical Huffman table: a 9-bit lookup for short codes, the per-length limits for the rest.
#[derive(Clone)]
struct Huffman {
    /// (code length, symbol) for every 9-bit prefix; length 0 = longer code.
    fast: Vec<(u8, u8)>,
    /// Largest code of each length (-1 none), and the index of its first symbol.
    maxcode: [i32; 18],
    valptr: [i32; 17],
    mincode: [i32; 17],
    symbols: Vec<u8>,
}

const FAST_BITS: u32 = 9;

impl Huffman {
    fn new(counts: &[u8; 16], symbols: &[u8]) -> Result<Huffman> {
        let total: usize = counts.iter().map(|&c| c as usize).sum();
        if total > symbols.len() || total > 256 {
            return fmt_err("jpeg: bad Huffman table");
        }
        let mut h = Huffman { fast: vec![(0, 0); 1 << FAST_BITS], maxcode: [-1; 18], valptr: [0; 17], mincode: [0; 17], symbols: symbols[..total].to_vec() };
        let (mut code, mut k) = (0i32, 0usize);
        for len in 1..=16usize {
            let n = counts[len - 1] as usize;
            h.valptr[len] = k as i32;
            h.mincode[len] = code;
            for _ in 0..n {
                if len as u32 <= FAST_BITS {
                    let shift = FAST_BITS - len as u32;
                    for f in 0..(1usize << shift) {
                        h.fast[((code as usize) << shift) | f] = (len as u8, h.symbols[k]);
                    }
                }
                code += 1;
                k += 1;
            }
            h.maxcode[len] = if n > 0 { code - 1 } else { -1 };
            code <<= 1;
        }
        h.maxcode[17] = i32::MAX;
        Ok(h)
    }
}

/// Entropy-coded data with byte stuffing (0xFF 0x00); a marker ends it (zeros are read after).
struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
    acc: u64,
    n: u32,
    marker: bool,
}

impl<'a> Bits<'a> {
    fn fill(&mut self) {
        while self.n <= 56 {
            let mut b = 0u8;
            if !self.marker && self.pos < self.d.len() {
                b = self.d[self.pos];
                if b == 0xFF {
                    let next = self.d.get(self.pos + 1).copied().unwrap_or(0);
                    if next == 0 {
                        self.pos += 2;
                    } else {
                        self.marker = true;
                        b = 0;
                    }
                } else {
                    self.pos += 1;
                }
            }
            self.acc |= (b as u64) << (56 - self.n);
            self.n += 8;
        }
    }
    fn peek(&mut self, k: u32) -> u32 {
        if self.n < k {
            self.fill();
        }
        (self.acc >> (64 - k)) as u32
    }
    fn skip(&mut self, k: u32) {
        self.acc <<= k;
        self.n -= k;
    }
    fn get(&mut self, k: u32) -> u32 {
        if k == 0 {
            return 0;
        }
        let v = self.peek(k);
        self.skip(k);
        v
    }
    fn decode(&mut self, h: &Huffman) -> Result<u8> {
        let p = self.peek(FAST_BITS) as usize;
        let (len, sym) = h.fast[p];
        if len > 0 {
            self.skip(len as u32);
            return Ok(sym);
        }
        let v = self.peek(16) as i32;
        for len in (FAST_BITS as usize + 1)..=16 {
            let code = v >> (16 - len);
            if code <= h.maxcode[len] {
                self.skip(len as u32);
                let i = h.valptr[len] + code - h.mincode[len];
                return h.symbols.get(i as usize).copied().ok_or(crate::Error::Format("jpeg: bad code".into()));
            }
        }
        fmt_err("jpeg: bad Huffman code")
    }
    /// A `k`-bit magnitude as a signed coefficient (T.81 F.2.2.1 EXTEND).
    fn receive_extend(&mut self, k: u8) -> i32 {
        if k == 0 {
            return 0;
        }
        let v = self.get(k as u32) as i32;
        if v < 1 << (k - 1) {
            v - (1 << k) + 1
        } else {
            v
        }
    }
    /// Drops the bits left of the current byte and the restart marker after them.
    fn restart(&mut self) {
        self.acc = 0;
        self.n = 0;
        if self.marker || self.d.get(self.pos) == Some(&0xFF) {
            let mut p = self.pos;
            while p + 1 < self.d.len() && !(self.d[p] == 0xFF && (0xD0..=0xD7).contains(&self.d[p + 1])) {
                p += 1;
            }
            self.pos = (p + 2).min(self.d.len());
        }
        self.marker = false;
    }
}

/// The IDCT's basis: C(u) cos((2x+1) u pi / 16) / 2.
fn idct_table() -> &'static [[f32; 8]; 8] {
    static T: std::sync::OnceLock<[[f32; 8]; 8]> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut t = [[0.0; 8]; 8];
        for (x, row) in t.iter_mut().enumerate() {
            for (u, v) in row.iter_mut().enumerate() {
                let c = if u == 0 { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
                *v = c * ((2 * x + 1) as f32 * u as f32 * std::f32::consts::PI / 16.0).cos() / 2.0;
            }
        }
        t
    })
}

/// 8x8 inverse DCT of dequantised coefficients (row-major), level-shifted into `out`.
fn idct(c: &[f32; 64], out: &mut [u8], stride: usize) {
    let t = idct_table();
    // Only DC: a flat block (most of a movie's blocks).
    if c[1..].iter().all(|&v| v == 0.0) {
        let v = (c[0] / 8.0 + 128.0).round().clamp(0.0, 255.0) as u8;
        for y in 0..8 {
            out[y * stride..y * stride + 8].fill(v);
        }
        return;
    }
    let mut tmp = [0.0f32; 64];
    for v in 0..8 {
        let row = &c[v * 8..v * 8 + 8];
        if row.iter().all(|&a| a == 0.0) {
            continue;
        }
        for x in 0..8 {
            tmp[v * 8 + x] = (0..8).map(|u| t[x][u] * row[u]).sum();
        }
    }
    for x in 0..8 {
        for y in 0..8 {
            let s: f32 = (0..8).map(|v| t[y][v] * tmp[v * 8 + x]).sum();
            out[y * stride + x] = (s + 128.0).round().clamp(0.0, 255.0) as u8;
        }
    }
}

struct Comp {
    id: u8,
    h: usize,
    v: usize,
    tq: usize,
    td: usize,
    ta: usize,
    /// Its plane, padded to whole MCUs.
    pw: usize,
    ph: usize,
    plane: Vec<u8>,
    pred: i32,
}

/// Decodes one baseline JPEG.
pub fn decode(d: &[u8]) -> Result<Planes> {
    if d.len() < 4 || d[0] != 0xFF || d[1] != 0xD8 {
        return fmt_err("jpeg: no SOI");
    }
    let mut q = [[0u16; 64]; 4];
    let mut dc: [Option<Huffman>; 4] = [None, None, None, None];
    let mut ac: [Option<Huffman>; 4] = [None, None, None, None];
    let mut comps: Vec<Comp> = Vec::new();
    let (mut w, mut h, mut restart) = (0usize, 0usize, 0usize);
    let mut p = 2;
    let u16at = |p: usize| -> Result<usize> { d.get(p..p + 2).map(|b| u16::from_be_bytes([b[0], b[1]]) as usize).ok_or(crate::Error::Format("jpeg: truncated".into())) };
    loop {
        while p < d.len() && d[p] != 0xFF {
            p += 1;
        }
        while p < d.len() && d[p] == 0xFF {
            p += 1;
        }
        let Some(&m) = d.get(p) else { return fmt_err("jpeg: no scan") };
        p += 1;
        if m == 0xD9 {
            return fmt_err("jpeg: no scan");
        }
        if (0xD0..=0xD7).contains(&m) || m == 0x01 {
            continue;
        }
        let len = u16at(p)?;
        let seg = d.get(p + 2..p + len).ok_or(crate::Error::Format("jpeg: truncated segment".into()))?;
        match m {
            0xDB => {
                let mut s = seg;
                while !s.is_empty() {
                    let (pq, tq) = ((s[0] >> 4) as usize, (s[0] & 15) as usize & 3);
                    let n = if pq == 0 { 64 } else { 128 };
                    let Some(v) = s.get(1..1 + n) else { return fmt_err("jpeg: bad DQT") };
                    for k in 0..64 {
                        q[tq][ZIGZAG[k]] = if pq == 0 { v[k] as u16 } else { u16::from_be_bytes([v[2 * k], v[2 * k + 1]]) };
                    }
                    s = &s[1 + n..];
                }
            }
            0xC4 => {
                let mut s = seg;
                while s.len() >= 17 {
                    let (tc, th) = (s[0] >> 4, (s[0] & 15) as usize & 3);
                    let counts: [u8; 16] = s[1..17].try_into().unwrap();
                    let total: usize = counts.iter().map(|&c| c as usize).sum();
                    let Some(sym) = s.get(17..17 + total) else { return fmt_err("jpeg: bad DHT") };
                    let t = Huffman::new(&counts, sym)?;
                    if tc == 0 {
                        dc[th] = Some(t);
                    } else {
                        ac[th] = Some(t);
                    }
                    s = &s[17 + total..];
                }
            }
            0xDD => restart = u16at(p + 2)?,
            0xC0 | 0xC1 => {
                if seg.len() < 6 || seg[0] != 8 {
                    return fmt_err("jpeg: only 8-bit frames");
                }
                h = u16::from_be_bytes([seg[1], seg[2]]) as usize;
                w = u16::from_be_bytes([seg[3], seg[4]]) as usize;
                let n = seg[5] as usize;
                for i in 0..n {
                    let Some(c) = seg.get(6 + 3 * i..9 + 3 * i) else { return fmt_err("jpeg: bad SOF") };
                    let (hs, vs) = ((c[1] >> 4) as usize, (c[1] & 15) as usize);
                    if !(1..=2).contains(&hs) || !(1..=2).contains(&vs) {
                        return fmt_err("jpeg: sampling over 2x2");
                    }
                    comps.push(Comp { id: c[0], h: hs, v: vs, tq: (c[2] & 3) as usize, td: 0, ta: 0, pw: 0, ph: 0, plane: Vec::new(), pred: 0 });
                }
            }
            0xC2 | 0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return fmt_err("jpeg: only baseline frames"),
            0xDA => {
                if comps.is_empty() || w == 0 || h == 0 {
                    return fmt_err("jpeg: scan before frame");
                }
                let ns = seg[0] as usize;
                for i in 0..ns {
                    let (cid, t) = (seg[1 + 2 * i], seg[2 + 2 * i]);
                    let Some(c) = comps.iter_mut().find(|c| c.id == cid) else { return fmt_err("jpeg: scan of an unknown component") };
                    c.td = (t >> 4) as usize & 3;
                    c.ta = (t & 15) as usize & 3;
                }
                if ns != comps.len() {
                    return fmt_err("jpeg: only one interleaved scan");
                }
                // The standard tables where the frame has none (Motion-JPEG's habit).
                let std = |t: ([u8; 16], &[u8])| Huffman::new(&t.0, t.1).ok();
                for (i, (sd, sa)) in [(STD_DC_LUMA, STD_AC_LUMA), (STD_DC_CHROMA, STD_AC_CHROMA)].into_iter().enumerate() {
                    if dc[i].is_none() {
                        dc[i] = std(sd);
                    }
                    if ac[i].is_none() {
                        ac[i] = std(sa);
                    }
                }
                return scan(&d[p + len..], w, h, restart, &mut comps, &q, &dc, &ac);
            }
            _ => {}
        }
        p += len;
    }
}

#[allow(clippy::too_many_arguments)]
fn scan(d: &[u8], w: usize, h: usize, restart: usize, comps: &mut [Comp], q: &[[u16; 64]; 4], dc: &[Option<Huffman>; 4], ac: &[Option<Huffman>; 4]) -> Result<Planes> {
    let hmax = comps.iter().map(|c| c.h).max().unwrap_or(1);
    let vmax = comps.iter().map(|c| c.v).max().unwrap_or(1);
    let (mcux, mcuy) = (w.div_ceil(8 * hmax), h.div_ceil(8 * vmax));
    for c in comps.iter_mut() {
        c.pw = mcux * c.h * 8;
        c.ph = mcuy * c.v * 8;
        c.plane = vec![0; c.pw * c.ph];
    }
    let mut bits = Bits { d, pos: 0, acc: 0, n: 0, marker: false };
    let mut coef = [0.0f32; 64];
    let mut left = restart;
    for my in 0..mcuy {
        for mx in 0..mcux {
            if restart > 0 {
                if left == 0 {
                    bits.restart();
                    for c in comps.iter_mut() {
                        c.pred = 0;
                    }
                    left = restart;
                }
                left -= 1;
            }
            for c in comps.iter_mut() {
                let (Some(hd), Some(ha)) = (dc[c.td].as_ref(), ac[c.ta].as_ref()) else { return fmt_err("jpeg: missing Huffman table") };
                let qt = &q[c.tq];
                for by in 0..c.v {
                    for bx in 0..c.h {
                        coef.fill(0.0);
                        let t = bits.decode(hd)?;
                        c.pred += bits.receive_extend(t);
                        coef[0] = (c.pred * qt[0] as i32) as f32;
                        let mut k = 1;
                        while k < 64 {
                            let rs = bits.decode(ha)?;
                            let (r, s) = ((rs >> 4) as usize, rs & 15);
                            if s == 0 {
                                if r != 15 {
                                    break;
                                }
                                k += 16;
                                continue;
                            }
                            k += r;
                            if k > 63 {
                                return fmt_err("jpeg: coefficient past 63");
                            }
                            let z = ZIGZAG[k];
                            coef[z] = (bits.receive_extend(s) * qt[z] as i32) as f32;
                            k += 1;
                        }
                        let (x0, y0) = ((mx * c.h + bx) * 8, (my * c.v + by) * 8);
                        let pw = c.pw;
                        idct(&coef, &mut c.plane[y0 * pw + x0..], pw);
                    }
                }
            }
        }
    }
    let crop = |c: &Comp, cw: usize, ch: usize| -> Vec<u8> { (0..ch).flat_map(|j| c.plane[j * c.pw..j * c.pw + cw].iter().copied()).collect() };
    let y = crop(&comps[0], w, h);
    if comps.len() < 3 {
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        return Ok(Planes { w, h, cw, ch, y, cb: vec![128; cw * ch], cr: vec![128; cw * ch] });
    }
    let (cw, ch) = ((w * comps[1].h).div_ceil(hmax), (h * comps[1].v).div_ceil(vmax));
    Ok(Planes { w, h, cw, ch, cb: crop(&comps[1], cw, ch), cr: crop(&comps[2], cw, ch), y })
}

/// The JPEG frames of a Motion-JPEG stream, read as they come (each from its SOI to its EOI).
pub struct MjpegReader<R: std::io::Read> {
    r: R,
    buf: Vec<u8>,
    start: usize,
    eof: bool,
}

impl<R: std::io::Read> MjpegReader<R> {
    pub fn new(r: R) -> Self {
        MjpegReader { r, buf: Vec::new(), start: 0, eof: false }
    }

    /// The next frame's bytes, or None at the end.
    pub fn next_frame(&mut self) -> Option<Vec<u8>> {
        loop {
            // A frame is SOI .. EOI; scan data never holds 0xFF 0xD9 (stuffing), only markers do.
            let b = &self.buf[self.start..];
            if let Some(s) = b.windows(2).position(|w| w == [0xFF, 0xD8]) {
                if let Some(e) = b[s + 2..].windows(2).position(|w| w == [0xFF, 0xD9]) {
                    let f = b[s..s + 2 + e + 2].to_vec();
                    self.start += s + 2 + e + 2;
                    return Some(f);
                }
            }
            if self.eof {
                return None;
            }
            self.buf.drain(..self.start);
            self.start = 0;
            let mut chunk = [0u8; 1 << 16];
            match self.r.read(&mut chunk) {
                Ok(0) => self.eof = true,
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                // A signal broke the read off: try again (only real errors end the movie).
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => self.eof = true,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 16x16 4:2:0 baseline JPEG (`ffmpeg -f lavfi -i testsrc2=s=16x16 -frames:v 1 -q:v 2
    /// -pix_fmt yuvj420p`), with ffmpeg's own decode of it, Y then Cb then Cr.
    const JPEG_HEX: &str = include_str!("../tests/data/jpeg16.hex");
    const PLANES_HEX: &str = include_str!("../tests/data/jpeg16_planes.hex");

    fn unhex(s: &str) -> Vec<u8> {
        let s: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn decodes_like_ffmpeg() {
        let p = decode(&unhex(JPEG_HEX)).unwrap();
        assert_eq!((p.w, p.h, p.cw, p.ch), (16, 16, 8, 8));
        let want = unhex(PLANES_HEX);
        let got: Vec<u8> = p.y.iter().chain(&p.cb).chain(&p.cr).copied().collect();
        assert_eq!(got.len(), want.len());
        let worst = got.iter().zip(&want).map(|(a, b)| (*a as i32 - *b as i32).abs()).max().unwrap();
        assert!(worst <= 2, "largest difference {worst}");
        // Not flat: the test card has colour bars.
        assert!(p.y.iter().max().unwrap() - p.y.iter().min().unwrap() > 100);
    }

    #[test]
    fn standard_tables_stand_in_for_a_missing_dht() {
        // The test card coded with the standard tables (`-huffman default`; ffmpeg's own are
        // optimised per frame), then with its DHT segments cut out, as some MJPEG writers do.
        let std = unhex(include_str!("../tests/data/jpeg16_std.hex"));
        let mut d = std.clone();
        while let Some(i) = d.windows(2).position(|w| w == [0xFF, 0xC4]) {
            let len = u16::from_be_bytes([d[i + 2], d[i + 3]]) as usize;
            d.drain(i..i + 2 + len);
        }
        assert!(d.len() < std.len());
        assert_eq!(decode(&d).unwrap(), decode(&std).unwrap());
        let worst = decode(&std).unwrap().y.iter().zip(&decode(&unhex(JPEG_HEX)).unwrap().y).map(|(a, b)| (*a as i32 - *b as i32).abs()).max().unwrap();
        assert!(worst <= 2, "same picture: {worst}");
    }

    #[test]
    fn mjpeg_stream_splits_into_frames() {
        let one = unhex(JPEG_HEX);
        let stream: Vec<u8> = [one.clone(), one.clone(), one.clone()].concat();
        let mut r = MjpegReader::new(std::io::Cursor::new(stream));
        let mut n = 0;
        while let Some(f) = r.next_frame() {
            assert_eq!(f, one);
            n += 1;
        }
        assert_eq!(n, 3);
        assert!(decode(b"\xFF\xD8\xFF\xD9").is_err());
    }
}
