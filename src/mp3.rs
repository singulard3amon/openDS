//! MPEG-1 / MPEG-2 (LSF) / MPEG-2.5 Layer III decoder for the MP3 samples in DS1's FSB4
//! sound banks (`fev::parse_fsb`): mono and stereo, MS stereo, long/short/mixed blocks and the
//! bit reservoir. Intensity stereo is not implemented; such frames decode as if it were off
//! ([`Stats::intensity`] counts them). FSB pads frames to 4 bytes, so the frame walker resyncs
//! on the next header after each frame.
//!
//! Written from the ISO 11172-3 / 13818-3 description; verified against macOS's decoder on
//! samples from the game (see `tests/real_data.rs`).
use crate::mp3_tables as t;
use std::f32::consts::PI;
use std::sync::OnceLock;

/// Decoded audio: interleaved signed 16-bit samples.
#[derive(Debug, Clone, Default)]
pub struct Pcm {
    pub rate: u32,
    pub channels: u16,
    pub samples: Vec<i16>,
}

impl Pcm {
    /// Sample frames (samples per channel).
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels.max(1) as usize
    }
}

/// Decoding diagnostics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    pub frames: usize,
    pub granules: usize,
    /// Granules whose big values ran past `part2_3_length` (a corrupt stream or a wrong table).
    pub misaligned: usize,
    /// Granules whose last count1 quadruple ran past the end and was dropped (encoders do this;
    /// decoders discard the quadruple).
    pub count1_overrun: usize,
    /// Frames that could not be decoded (bit reservoir not filled yet).
    pub skipped: usize,
    /// Frames using intensity stereo (decoded without it).
    pub intensity: usize,
    /// Big-value tables (bit n = table n) and count1 tables (bit 32 = A, 33 = B) used by
    /// misaligned granules.
    pub bad_tables: u64,
}

const RATES: [u32; 9] = [44100, 48000, 32000, 22050, 24000, 16000, 11025, 12000, 8000];
const BITRATE1: [u32; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
const BITRATE2: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];

/// Scale factor band boundaries (lines) per sample rate index: long blocks, short blocks.
const SFB_LONG: [[u16; 23]; 9] = [
    [0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 52, 62, 74, 90, 110, 134, 162, 196, 238, 288, 342, 418, 576],
    [0, 4, 8, 12, 16, 20, 24, 30, 36, 42, 50, 60, 72, 88, 106, 128, 156, 190, 230, 276, 330, 384, 576],
    [0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 54, 66, 82, 102, 126, 156, 194, 240, 296, 364, 448, 550, 576],
    [0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464, 522, 576],
    [0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 114, 136, 162, 194, 232, 278, 332, 394, 464, 540, 576],
    [0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464, 522, 576],
    [0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464, 522, 576],
    [0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464, 522, 576],
    [0, 12, 24, 36, 48, 60, 72, 88, 108, 132, 160, 192, 232, 280, 336, 400, 476, 566, 568, 570, 572, 574, 576],
];
const SFB_SHORT: [[u16; 14]; 9] = [
    [0, 4, 8, 12, 16, 22, 30, 40, 52, 66, 84, 106, 136, 192],
    [0, 4, 8, 12, 16, 22, 28, 38, 50, 64, 80, 100, 126, 192],
    [0, 4, 8, 12, 16, 22, 30, 42, 58, 78, 104, 138, 180, 192],
    [0, 4, 8, 12, 18, 24, 32, 42, 56, 74, 100, 132, 174, 192],
    [0, 4, 8, 12, 18, 26, 36, 48, 62, 80, 104, 136, 180, 192],
    [0, 4, 8, 12, 18, 26, 36, 48, 62, 80, 104, 134, 174, 192],
    [0, 4, 8, 12, 18, 26, 36, 48, 62, 80, 104, 134, 174, 192],
    [0, 4, 8, 12, 18, 26, 36, 48, 62, 80, 104, 134, 174, 192],
    [0, 8, 16, 24, 36, 52, 72, 96, 124, 160, 162, 164, 166, 192],
];
const PRETAB: [u8; 22] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 3, 2, 0];
/// MPEG-1 scalefac_compress -> (slen1, slen2).
const SLEN: [[u8; 16]; 2] = [[0, 0, 0, 0, 3, 1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4], [0, 1, 2, 3, 0, 1, 2, 3, 1, 2, 3, 1, 2, 3, 2, 3]];
/// MPEG-2 scale factor counts per [table][block kind: long, short, mixed][group].
const NR_OF_SFB: [[[u8; 4]; 3]; 6] = [
    [[6, 5, 5, 5], [9, 9, 9, 9], [6, 9, 9, 9]],
    [[6, 5, 7, 3], [9, 9, 12, 6], [6, 9, 12, 6]],
    [[11, 10, 0, 0], [18, 18, 0, 0], [15, 18, 0, 0]],
    [[7, 7, 7, 0], [12, 12, 12, 0], [6, 15, 12, 0]],
    [[6, 6, 6, 3], [12, 9, 9, 6], [6, 12, 9, 6]],
    [[8, 8, 5, 0], [15, 12, 9, 0], [6, 18, 9, 0]],
];
/// Linbits of big-value tables 0..31.
const LINBITS: [u8; 32] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 6, 8, 10, 13, 4, 5, 6, 7, 8, 9, 11, 13];

/// ISO 11172-3 synthesis window D[0..=256] x 65536; the rest follows by symmetry.
const ENWINDOW: [i32; 257] = [
    0, -1, -1, -1, -1, -1, -1, -2, -2, -2, -2, -3, -3, -4, -4, -5, -5, -6, -7, -7, -8, -9, -10, -11, -13, -14, -16, -17, -19, -21, -24, -26, //
    29, 31, 35, 38, 41, 45, 49, 53, 58, 63, 68, 73, 79, 85, 91, 97, 104, 111, 117, 125, 132, 139, 147, 154, 161, 169, 176, 183, 190, 196, 202, 208, //
    -213, -218, -222, -225, -227, -228, -228, -227, -224, -221, -215, -208, -200, -189, -177, -163, -146, -127, -106, -83, -57, -29, 2, 36, 72, 111, 153, 197, 244, 294, 347, 401, //
    459, 519, 581, 645, 711, 779, 848, 919, 991, 1064, 1137, 1210, 1283, 1356, 1428, 1498, 1567, 1634, 1698, 1759, 1817, 1870, 1919, 1962, 2001, 2032, 2057, 2075, 2085, 2087, 2080, 2063, //
    -2037, -2000, -1952, -1893, -1822, -1739, -1644, -1535, -1414, -1280, -1131, -970, -794, -605, -402, -185, 45, 288, 545, 814, 1095, 1388, 1692, 2006, 2330, 2663, 3004, 3351, 3705, 4063, 4425, 4788, //
    5153, 5517, 5879, 6237, 6589, 6935, 7271, 7597, 7910, 8209, 8491, 8755, 8998, 9219, 9416, 9585, 9727, 9838, 9916, 9959, 9966, 9935, 9863, 9750, 9592, 9389, 9139, 8840, 8492, 8092, 7640, 7134, //
    -6574, -5959, -5288, -4561, -3776, -2935, -2037, -1082, -70, 998, 2122, 3300, 4533, 5818, 7154, 8540, 9975, 11455, 12980, 14548, 16155, 17799, 19478, 21189, 22929, 24694, 26482, 28289, 30112, 31947, 33791, 35640, //
    37489, 39336, 41176, 43006, 44821, 46617, 48390, 50137, 51853, 53534, 55178, 56778, 58333, 59838, 61289, 62684, 64019, 65290, 66494, 67629, 68692, 69679, 70590, 71420, 72169, 72835, 73415, 73908, 74313, 74630, 74856, 74992, //
    75038,
];

/// A frame header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub mpeg1: bool,
    /// Index into the rate and band tables (0..9).
    sr: usize,
    pub rate: u32,
    pub channels: usize,
    /// 0 stereo, 1 joint stereo, 2 dual channel, 3 mono.
    pub mode: u8,
    pub mode_ext: u8,
    pub crc: bool,
    /// Frame length in bytes, header included.
    pub len: usize,
}

impl Header {
    pub fn parse(d: &[u8]) -> Option<Header> {
        if d.len() < 4 || d[0] != 0xFF || d[1] & 0xE0 != 0xE0 {
            return None;
        }
        let ver = (d[1] >> 3) & 3;
        let (br, sri) = ((d[2] >> 4) as usize, ((d[2] >> 2) & 3) as usize);
        if ver == 1 || (d[1] >> 1) & 3 != 1 || br == 0 || br == 15 || sri == 3 {
            return None;
        }
        let mpeg1 = ver == 3;
        let sr = sri + match ver {
            3 => 0,
            2 => 3,
            _ => 6,
        };
        let rate = RATES[sr];
        let pad = ((d[2] >> 1) & 1) as usize;
        let len = if mpeg1 { 144_000 * BITRATE1[br] / rate } else { 72_000 * BITRATE2[br] / rate } as usize + pad;
        let mode = d[3] >> 6;
        Some(Header { mpeg1, sr, rate, channels: if mode == 3 { 1 } else { 2 }, mode, mode_ext: (d[3] >> 4) & 3, crc: d[1] & 1 == 0, len })
    }

    /// Samples per channel in one frame.
    pub fn samples(&self) -> usize {
        if self.mpeg1 { 1152 } else { 576 }
    }

    fn side_len(&self) -> usize {
        match (self.mpeg1, self.channels) {
            (true, 1) => 17,
            (true, _) => 32,
            (false, 1) => 9,
            (false, _) => 17,
        }
    }
}

/// The next frame header at or after `pos` (FSB pads frames to 4 bytes; a few bytes of
/// padding or junk are skipped). Only headers matching `like`'s rate and channels count.
pub fn next_frame(d: &[u8], mut pos: usize, like: Option<&Header>) -> Option<(usize, Header)> {
    while pos + 4 <= d.len() {
        if let Some(h) = Header::parse(&d[pos..]) {
            if like.is_none_or(|l| l.rate == h.rate && l.channels == h.channels) && pos + h.len <= d.len() {
                return Some((pos, h));
            }
        }
        pos += 1;
    }
    None
}

struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    fn get(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let byte = self.pos >> 3;
        let mut w = 0u64;
        for k in 0..5 {
            w = (w << 8) | *self.d.get(byte + k).unwrap_or(&0) as u64;
        }
        let shift = 40 - (self.pos & 7) as u32 - n;
        self.pos += n as usize;
        ((w >> shift) & ((1u64 << n) - 1)) as u32
    }

    fn bit(&mut self) -> usize {
        let b = self.d.get(self.pos >> 3).map_or(0, |b| (b >> (7 - (self.pos & 7))) & 1);
        self.pos += 1;
        b as usize
    }
}

/// A Huffman decoding tree: nodes of two children; a leaf is `-(symbol + 1)`.
struct Tree(Vec<[i32; 2]>);

impl Tree {
    fn new(codes: &[u16], bits: &[u8]) -> Tree {
        let mut n = vec![[0i32; 2]];
        for (sym, (&c, &l)) in codes.iter().zip(bits).enumerate() {
            let mut node = 0;
            for b in (0..l).rev() {
                // u32: codes run up to 19 bits (tables 13 and 16), longer than the u16 they
                // are stored in.
                let bit = ((c as u32 >> b) & 1) as usize;
                if b == 0 {
                    n[node][bit] = -(sym as i32) - 1;
                } else {
                    if n[node][bit] <= 0 {
                        n.push([0, 0]);
                        n[node][bit] = (n.len() - 1) as i32;
                    }
                    node = n[node][bit] as usize;
                }
            }
        }
        Tree(n)
    }

    fn decode(&self, b: &mut Bits) -> usize {
        let mut node = 0;
        // A complete code always reaches a leaf; the bound guards corrupt trees.
        for _ in 0..24 {
            let v = self.0[node][b.bit()];
            if v < 0 {
                return (-v - 1) as usize;
            }
            node = v as usize;
        }
        0
    }
}

struct Tables {
    /// Big-value trees and their row size, by table number 0..=24 (with gaps).
    big: Vec<Option<(Tree, usize)>>,
    quad_a: Tree,
    pow43: Vec<f32>,
    /// IMDCT cosines: long (36 x 18), short (12 x 6).
    cos_l: Vec<f32>,
    cos_s: Vec<f32>,
    /// Block windows per type 0..3 (type 2 holds the 12-tap short window).
    win: [[f32; 36]; 4],
    /// Synthesis matrixing N[i][k] (64 x 32) and window D[512].
    n: Vec<f32>,
    d: Vec<f32>,
    /// Alias reduction butterflies.
    cs: [f32; 8],
    ca: [f32; 8],
}

fn tables() -> &'static Tables {
    static T: OnceLock<Tables> = OnceLock::new();
    T.get_or_init(|| {
        let mut big: Vec<Option<(Tree, usize)>> = (0..25).map(|_| None).collect();
        let defs: [(usize, &[u16], &[u8], usize); 15] = [
            (1, &t::CODES_1, &t::BITS_1, 2),
            (2, &t::CODES_2, &t::BITS_2, 3),
            (3, &t::CODES_3, &t::BITS_3, 3),
            (5, &t::CODES_5, &t::BITS_5, 4),
            (6, &t::CODES_6, &t::BITS_6, 4),
            (7, &t::CODES_7, &t::BITS_7, 6),
            (8, &t::CODES_8, &t::BITS_8, 6),
            (9, &t::CODES_9, &t::BITS_9, 6),
            (10, &t::CODES_10, &t::BITS_10, 8),
            (11, &t::CODES_11, &t::BITS_11, 8),
            (12, &t::CODES_12, &t::BITS_12, 8),
            (13, &t::CODES_13, &t::BITS_13, 16),
            (15, &t::CODES_15, &t::BITS_15, 16),
            (16, &t::CODES_16, &t::BITS_16, 16),
            (24, &t::CODES_24, &t::BITS_24, 16),
        ];
        for (i, c, b, size) in defs {
            big[i] = Some((Tree::new(c, b), size));
        }
        let pow43 = (0..8207).map(|i| (i as f32).powf(4.0 / 3.0)).collect();
        let mut cos_l = vec![0.0; 36 * 18];
        for i in 0..36 {
            for k in 0..18 {
                cos_l[i * 18 + k] = (PI / 72.0 * (2 * i + 1 + 18) as f32 * (2 * k + 1) as f32).cos();
            }
        }
        let mut cos_s = vec![0.0; 12 * 6];
        for i in 0..12 {
            for k in 0..6 {
                cos_s[i * 6 + k] = (PI / 24.0 * (2 * i + 1 + 6) as f32 * (2 * k + 1) as f32).cos();
            }
        }
        let mut win = [[0.0f32; 36]; 4];
        for i in 0..36 {
            let long = (PI / 36.0 * (i as f32 + 0.5)).sin();
            win[0][i] = long;
            win[1][i] = match i {
                0..=17 => long,
                18..=23 => 1.0,
                24..=29 => (PI / 12.0 * (i as f32 - 18.0 + 0.5)).sin(),
                _ => 0.0,
            };
            win[3][i] = match i {
                0..=5 => 0.0,
                6..=11 => (PI / 12.0 * (i as f32 - 6.0 + 0.5)).sin(),
                12..=17 => 1.0,
                _ => long,
            };
            if i < 12 {
                win[2][i] = (PI / 12.0 * (i as f32 + 0.5)).sin();
            }
        }
        let mut n = vec![0.0; 64 * 32];
        for i in 0..64 {
            for k in 0..32 {
                n[i * 32 + k] = (((16 + i) * (2 * k + 1)) as f32 * PI / 64.0).cos();
            }
        }
        let mut d = vec![0.0; 512];
        for i in 0..257 {
            // For the direct ISO matrixing used here the taps take the opposite sign, all but
            // the centre one: then the prototype filter h[i] = D[i] * (-1)^(i / 64) is smooth
            // through h[255..=257], and a DC input comes out as the same DC (unit test).
            let v = if i == 256 { 1.0 } else { -1.0 } * ENWINDOW[i] as f32 / 65536.0;
            d[i] = v;
            if i != 0 && i != 256 {
                d[512 - i] = if i % 64 == 0 { v } else { -v };
            }
        }
        let ci = [-0.6f32, -0.535, -0.33, -0.185, -0.095, -0.041, -0.0142, -0.0037];
        let (mut cs, mut ca) = ([0.0; 8], [0.0; 8]);
        for i in 0..8 {
            let q = (1.0 + ci[i] * ci[i]).sqrt();
            cs[i] = 1.0 / q;
            ca[i] = ci[i] / q;
        }
        Tables { big, quad_a: Tree::new(&t::CODES_A, &t::BITS_A), pow43, cos_l, cos_s, win, n, d, cs, ca }
    })
}

#[derive(Debug, Clone, Copy, Default)]
struct Granule {
    part23: usize,
    big_values: usize,
    global_gain: i32,
    sfc: u32,
    switched: bool,
    block_type: u8,
    mixed: bool,
    table: [u8; 3],
    subblock_gain: [i32; 3],
    region0: usize,
    region1: usize,
    preflag: bool,
    sf_scale: bool,
    count1_table: bool,
}

/// Per-channel state carried between frames.
#[derive(Clone)]
struct Channel {
    /// IMDCT overlap per subband.
    overlap: [[f32; 18]; 32],
    /// Synthesis FIFO.
    v: Vec<f32>,
    v_off: usize,
    /// Scale factors of the previous granule (MPEG-1 scfsi reuse): long, short.
    sf_l: [u8; 22],
    sf_s: [[u8; 3]; 13],
}

impl Default for Channel {
    fn default() -> Channel {
        Channel { overlap: [[0.0; 18]; 32], v: vec![0.0; 1024], v_off: 0, sf_l: [0; 22], sf_s: [[0; 3]; 13] }
    }
}

/// Streaming decoder: feed frames in order with [`Decoder::frame`].
#[derive(Default)]
pub struct Decoder {
    reservoir: Vec<u8>,
    ch: [Channel; 2],
    pub stats: Stats,
}

/// Decodes a whole stream of frames (e.g. one FSB sample).
pub fn decode(d: &[u8]) -> Option<(Pcm, Stats)> {
    let (mut pos, first) = next_frame(d, 0, None)?;
    let mut dec = Decoder::default();
    let mut pcm = Pcm { rate: first.rate, channels: first.channels as u16, samples: Vec::new() };
    while let Some((at, h)) = next_frame(d, pos, Some(&first)) {
        dec.frame(&d[at..at + h.len], &mut pcm.samples);
        pos = at + h.len;
    }
    Some((pcm, dec.stats))
}

impl Decoder {
    /// Decodes one whole frame (header included), appending interleaved samples to `out`
    /// (silence when the bit reservoir is not filled yet). Returns false for a bad header.
    pub fn frame(&mut self, f: &[u8], out: &mut Vec<i16>) -> bool {
        let Some(h) = Header::parse(f) else { return false };
        if f.len() < h.len {
            return false;
        }
        let tb = tables();
        self.stats.frames += 1;
        let nch = h.channels;
        let side_at = 4 + if h.crc { 2 } else { 0 };
        let main_at = side_at + h.side_len();
        if main_at > h.len {
            return false;
        }
        let mut b = Bits { d: &f[side_at..main_at], pos: 0 };
        let ngr = if h.mpeg1 { 2 } else { 1 };
        let main_begin = b.get(if h.mpeg1 { 9 } else { 8 }) as usize;
        b.get(match (h.mpeg1, nch) {
            (true, 1) => 5,
            (true, _) => 3,
            (false, 1) => 1,
            (false, _) => 2,
        });
        let mut scfsi = [[false; 4]; 2];
        if h.mpeg1 {
            for s in scfsi.iter_mut().take(nch) {
                for x in s.iter_mut() {
                    *x = b.bit() == 1;
                }
            }
        }
        let mut gr = [[Granule::default(); 2]; 2];
        for g in gr.iter_mut().take(ngr) {
            for c in g.iter_mut().take(nch) {
                c.part23 = b.get(12) as usize;
                c.big_values = (b.get(9) as usize).min(288);
                c.global_gain = b.get(8) as i32;
                c.sfc = b.get(if h.mpeg1 { 4 } else { 9 });
                c.switched = b.bit() == 1;
                if c.switched {
                    c.block_type = b.get(2) as u8;
                    c.mixed = b.bit() == 1;
                    c.table = [b.get(5) as u8, b.get(5) as u8, 0];
                    for s in c.subblock_gain.iter_mut() {
                        *s = b.get(3) as i32;
                    }
                } else {
                    c.table = [b.get(5) as u8, b.get(5) as u8, b.get(5) as u8];
                    c.region0 = b.get(4) as usize;
                    c.region1 = b.get(3) as usize;
                }
                if h.mpeg1 {
                    c.preflag = b.bit() == 1;
                }
                c.sf_scale = b.bit() == 1;
                c.count1_table = b.bit() == 1;
            }
        }
        // Bit reservoir: this frame's main data starts `main_begin` bytes back.
        let have = self.reservoir.len();
        self.reservoir.extend_from_slice(&f[main_at..h.len]);
        let samples = h.samples();
        if main_begin > have {
            self.stats.skipped += 1;
            out.resize(out.len() + samples * nch, 0);
            self.trim();
            return true;
        }
        let start = have - main_begin;
        let res = std::mem::take(&mut self.reservoir);
        let mut b = Bits { d: &res[start..], pos: 0 };
        let intensity = h.mode == 1 && h.mode_ext & 1 != 0;
        if intensity {
            self.stats.intensity += 1;
        }
        let mut pcm = vec![[[0.0f32; 32]; 18]; nch * ngr];
        for (gi, g) in gr.iter().enumerate().take(ngr) {
            let mut xr = [[0.0f32; 576]; 2];
            let mut nonzero = [0usize; 2];
            for ch in 0..nch {
                let c = &g[ch];
                let part2_start = b.pos;
                let (sf_l, sf_s) = self.scalefactors(&mut b, &h, c, ch, gi, &scfsi[ch], intensity && ch == 1);
                let mut is = [0i32; 576];
                let end = part2_start + c.part23;
                let (n, ok, overrun) = huffman(&mut b, tb, h.sr, c, end, &mut is);
                if overrun {
                    self.stats.count1_overrun += 1;
                }
                self.stats.granules += 1;
                if !ok {
                    self.stats.misaligned += 1;
                    let used = c.table.iter().take(if c.switched { 2 } else { 3 }).fold(0u64, |m, &t| m | 1 << t);
                    self.stats.bad_tables |= used | 1 << (32 + c.count1_table as u64);
                }
                b.pos = end;
                nonzero[ch] = n;
                requantize(tb, &h, c, &is, n, &sf_l, &sf_s, &mut xr[ch]);
            }
            // MS stereo (intensity stereo is decoded as plain MS/LR).
            if nch == 2 && h.mode == 1 && h.mode_ext & 2 != 0 {
                let n = nonzero[0].max(nonzero[1]);
                let (l, r) = xr.split_at_mut(1);
                for i in 0..n {
                    let (m, s) = (l[0][i], r[0][i]);
                    l[0][i] = (m + s) * std::f32::consts::FRAC_1_SQRT_2;
                    r[0][i] = (m - s) * std::f32::consts::FRAC_1_SQRT_2;
                }
            }
            for ch in 0..nch {
                let c = &g[ch];
                let x = &mut xr[ch];
                if c.switched && c.block_type == 2 {
                    reorder(&h, c, x);
                }
                antialias(tb, c, x);
                let state = &mut self.ch[ch];
                let mut sub = [[0.0f32; 32]; 18];
                imdct(tb, c, x, &mut state.overlap, &mut sub);
                pcm[gi * nch + ch] = sub;
            }
        }
        self.reservoir = res;
        self.trim();
        // Synthesis and interleave.
        for gi in 0..ngr {
            let base = out.len();
            out.resize(base + 576 * nch, 0);
            for ch in 0..nch {
                let state = &mut self.ch[ch];
                for (slot, s) in pcm[gi * nch + ch].iter().enumerate() {
                    let mut o = [0.0f32; 32];
                    synth(tb, state, s, &mut o);
                    for (j, v) in o.iter().enumerate() {
                        out[base + (slot * 32 + j) * nch + ch] = (v * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
                    }
                }
            }
        }
        true
    }

    fn trim(&mut self) {
        // main_data_begin reaches back at most 511 bytes.
        if self.reservoir.len() > 4096 {
            let cut = self.reservoir.len() - 1024;
            self.reservoir.drain(..cut);
        }
    }

    /// Reads one channel's scale factors: long bands, short bands x windows.
    #[allow(clippy::too_many_arguments)]
    fn scalefactors(&mut self, b: &mut Bits, h: &Header, c: &Granule, ch: usize, gi: usize, scfsi: &[bool; 4], is_right: bool) -> ([u8; 22], [[u8; 3]; 13]) {
        let st = &mut self.ch[ch];
        let short = c.switched && c.block_type == 2;
        let mut l = [0u8; 22];
        let mut s = [[0u8; 3]; 13];
        if h.mpeg1 {
            let (s1, s2) = (SLEN[0][c.sfc as usize] as u32, SLEN[1][c.sfc as usize] as u32);
            if short {
                let from = if c.mixed {
                    for x in l.iter_mut().take(8) {
                        *x = b.get(s1) as u8;
                    }
                    3
                } else {
                    0
                };
                for (sfb, row) in s.iter_mut().enumerate().take(12).skip(from) {
                    for x in row.iter_mut() {
                        *x = b.get(if sfb < 6 { s1 } else { s2 }) as u8;
                    }
                }
            } else {
                for (band, range) in [(0, 0..6), (1, 6..11), (2, 11..16), (3, 16..21)] {
                    for sfb in range {
                        l[sfb] = if gi == 1 && scfsi[band] { st.sf_l[sfb] } else { b.get(if band < 2 { s1 } else { s2 }) as u8 };
                    }
                }
            }
        } else {
            let sfc = c.sfc;
            let (slen, idx) = if !is_right {
                if sfc < 400 {
                    ([(sfc >> 4) / 5, (sfc >> 4) % 5, (sfc & 15) >> 2, sfc & 3], 0)
                } else if sfc < 500 {
                    let x = sfc - 400;
                    ([(x >> 2) / 5, (x >> 2) % 5, x & 3, 0], 1)
                } else {
                    let x = sfc - 500;
                    ([x / 3, x % 3, 0, 0], 2)
                }
            } else {
                let x = sfc >> 1;
                if x < 180 {
                    ([x / 36, (x % 36) / 6, (x % 36) % 6, 0], 3)
                } else if x < 244 {
                    let y = x - 180;
                    ([(y & 63) >> 4, (y & 15) >> 2, y & 3, 0], 4)
                } else {
                    let y = x - 244;
                    ([y / 3, y % 3, 0, 0], 5)
                }
            };
            let kind = if short { if c.mixed { 2 } else { 1 } } else { 0 };
            let mut vals = Vec::with_capacity(39);
            for (g, &n) in NR_OF_SFB[idx][kind].iter().enumerate() {
                for _ in 0..n {
                    vals.push(b.get(slen[g]) as u8);
                }
            }
            match kind {
                0 => {
                    for (x, v) in l.iter_mut().zip(&vals) {
                        *x = *v;
                    }
                }
                1 => {
                    for (k, v) in vals.iter().enumerate().take(39) {
                        s[k / 3][k % 3] = *v;
                    }
                }
                _ => {
                    for (k, v) in vals.iter().enumerate() {
                        if k < 6 {
                            l[k] = *v;
                        } else if 3 + (k - 6) / 3 < 13 {
                            s[3 + (k - 6) / 3][(k - 6) % 3] = *v;
                        }
                    }
                }
            }
        }
        st.sf_l = l;
        st.sf_s = s;
        (l, s)
    }
}

/// Big values and count1 quadruples into `is`. Returns the end of the non-zero part, whether
/// the big values fit in the granule, and whether a last count1 quadruple was dropped.
fn huffman(b: &mut Bits, tb: &Tables, sr: usize, c: &Granule, end: usize, is: &mut [i32; 576]) -> (usize, bool, bool) {
    let (sl, ss) = (&SFB_LONG[sr], &SFB_SHORT[sr]);
    let (r1, r2) = if c.switched {
        if c.block_type == 2 { (ss[3] as usize * 3, 576) } else { (sl[8] as usize, 576) }
    } else {
        (sl[(c.region0 + 1).min(22)] as usize, sl[(c.region0 + c.region1 + 2).min(22)] as usize)
    };
    let big = c.big_values * 2;
    let mut i = 0;
    let mut ok = true;
    let mut overrun = false;
    while i < big {
        let tn = c.table[if i < r1 { 0 } else if i < r2 { 1 } else { 2 }] as usize;
        let lin = LINBITS[tn] as u32;
        let tree = match tn {
            0 => None,
            16..=23 => tb.big[16].as_ref(),
            24..=31 => tb.big[24].as_ref(),
            n => tb.big[n].as_ref(),
        };
        if let Some((tree, size)) = tree {
            let sym = tree.decode(b);
            let (mut x, mut y) = ((sym / size) as i32, (sym % size) as i32);
            if lin > 0 && x == 15 {
                x += b.get(lin) as i32;
            }
            if x != 0 && b.bit() == 1 {
                x = -x;
            }
            if lin > 0 && y == 15 {
                y += b.get(lin) as i32;
            }
            if y != 0 && b.bit() == 1 {
                y = -y;
            }
            is[i] = x;
            is[i + 1] = y;
        } else if tn == 4 || tn == 14 {
            ok = false;
        }
        i += 2;
    }
    if b.pos > end {
        ok = false;
    }
    // count1: quadruples until the granule's bits run out.
    while i + 4 <= 576 && b.pos < end {
        let at = b.pos;
        let v = if c.count1_table { 15 - b.get(4) as usize } else { tb.quad_a.decode(b) };
        let mut q = [((v >> 3) & 1) as i32, ((v >> 2) & 1) as i32, ((v >> 1) & 1) as i32, (v & 1) as i32];
        for x in q.iter_mut() {
            if *x != 0 && b.bit() == 1 {
                *x = -*x;
            }
        }
        if b.pos > end {
            // The last quadruple ran past the granule: drop it.
            b.pos = at;
            overrun = true;
            break;
        }
        is[i..i + 4].copy_from_slice(&q);
        i += 4;
    }
    (i.min(576), ok, overrun)
}

#[allow(clippy::too_many_arguments)]
fn requantize(tb: &Tables, h: &Header, c: &Granule, is: &[i32; 576], n: usize, l: &[u8; 22], s: &[[u8; 3]; 13], xr: &mut [f32; 576]) {
    let (sl, ss) = (&SFB_LONG[h.sr], &SFB_SHORT[h.sr]);
    let mult = if c.sf_scale { 1.0 } else { 0.5 };
    let gain = 0.25 * (c.global_gain - 210) as f32;
    let q = |v: i32| {
        let a = tb.pow43[(v.unsigned_abs() as usize).min(8206)];
        if v < 0 { -a } else { a }
    };
    let short = c.switched && c.block_type == 2;
    // Long bands: all of them, or the first 36 lines of a mixed block.
    let long_end = if !short { 576 } else if c.mixed { sl[if h.mpeg1 { 8 } else { 6 }] as usize } else { 0 };
    let mut sfb = 0;
    while sfb < 22 && (sl[sfb] as usize) < long_end.min(n) {
        let (a, e) = (sl[sfb] as usize, (sl[sfb + 1] as usize).min(n));
        let pre = if c.preflag || (!h.mpeg1 && c.sfc >= 500 && !short) { PRETAB[sfb] } else { 0 };
        let f = (gain - mult * (l[sfb] + pre) as f32).exp2();
        for i in a..e {
            xr[i] = q(is[i]) * f;
        }
        sfb += 1;
    }
    if short {
        let first = if c.mixed { 3 } else { 0 };
        for sfb in first..13 {
            let width = (ss[sfb + 1] - ss[sfb]) as usize;
            for w in 0..3 {
                let f = (gain - 2.0 * c.subblock_gain[w] as f32 - mult * s[sfb][w] as f32).exp2();
                let base = 3 * ss[sfb] as usize + w * width;
                for i in base..base + width {
                    xr[i] = q(is[i]) * f;
                }
            }
        }
    }
}

/// Short blocks come window by window inside each band; the IMDCT wants them interleaved.
fn reorder(h: &Header, c: &Granule, x: &mut [f32; 576]) {
    let ss = &SFB_SHORT[h.sr];
    let first = if c.mixed { 3 } else { 0 };
    let src = *x;
    for sfb in first..13 {
        let (a, width) = (3 * ss[sfb] as usize, (ss[sfb + 1] - ss[sfb]) as usize);
        for w in 0..3 {
            for k in 0..width {
                x[a + 3 * k + w] = src[a + w * width + k];
            }
        }
    }
}

fn antialias(tb: &Tables, c: &Granule, x: &mut [f32; 576]) {
    let sbs = if c.switched && c.block_type == 2 { if c.mixed { 1 } else { 0 } } else { 31 };
    for sb in 1..=sbs {
        for i in 0..8 {
            let (u, d) = (18 * sb - 1 - i, 18 * sb + i);
            let (bu, bd) = (x[u], x[d]);
            x[u] = bu * tb.cs[i] - bd * tb.ca[i];
            x[d] = bd * tb.cs[i] + bu * tb.ca[i];
        }
    }
}

/// IMDCT, windowing and overlap-add per subband, with frequency inversion; `out[slot][sb]`.
fn imdct(tb: &Tables, c: &Granule, x: &[f32; 576], overlap: &mut [[f32; 18]; 32], out: &mut [[f32; 32]; 18]) {
    for sb in 0..32 {
        let bt = if c.switched && !(c.mixed && sb < 2) { c.block_type as usize } else { 0 };
        let input = &x[sb * 18..sb * 18 + 18];
        let mut z = [0.0f32; 36];
        if bt == 2 {
            for w in 0..3 {
                for i in 0..12 {
                    let mut sum = 0.0;
                    for k in 0..6 {
                        sum += input[3 * k + w] * tb.cos_s[i * 6 + k];
                    }
                    z[6 + 6 * w + i] += sum * tb.win[2][i];
                }
            }
        } else if input.iter().any(|&v| v != 0.0) {
            for (i, zi) in z.iter_mut().enumerate() {
                let mut sum = 0.0;
                for k in 0..18 {
                    sum += input[k] * tb.cos_l[i * 18 + k];
                }
                *zi = sum * tb.win[bt][i];
            }
        }
        for i in 0..18 {
            let mut v = z[i] + overlap[sb][i];
            if sb % 2 == 1 && i % 2 == 1 {
                v = -v;
            }
            out[i][sb] = v;
            overlap[sb][i] = z[18 + i];
        }
    }
}

/// Polyphase synthesis of one time slot: 32 subband samples -> 32 PCM samples.
fn synth(tb: &Tables, st: &mut Channel, s: &[f32; 32], out: &mut [f32; 32]) {
    st.v_off = (st.v_off + 1024 - 64) & 1023;
    for i in 0..64 {
        let row = &tb.n[i * 32..i * 32 + 32];
        let mut sum = 0.0;
        for k in 0..32 {
            sum += row[k] * s[k];
        }
        st.v[(st.v_off + i) & 1023] = sum;
    }
    for (j, o) in out.iter_mut().enumerate() {
        let mut sum = 0.0;
        for i in 0..16 {
            let vi = (i >> 1) * 128 + if i & 1 == 1 { 96 } else { 0 } + j;
            sum += st.v[(st.v_off + vi) & 1023] * tb.d[j + 32 * i];
        }
        *o = sum;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each Huffman table is a complete prefix code: Kraft sum exactly 1, no code a prefix of
    /// another.
    #[test]
    fn huffman_tables_are_complete_prefix_codes() {
        let all: [(&str, &[u16], &[u8]); 16] = [
            ("1", &t::CODES_1, &t::BITS_1),
            ("2", &t::CODES_2, &t::BITS_2),
            ("3", &t::CODES_3, &t::BITS_3),
            ("5", &t::CODES_5, &t::BITS_5),
            ("6", &t::CODES_6, &t::BITS_6),
            ("7", &t::CODES_7, &t::BITS_7),
            ("8", &t::CODES_8, &t::BITS_8),
            ("9", &t::CODES_9, &t::BITS_9),
            ("10", &t::CODES_10, &t::BITS_10),
            ("11", &t::CODES_11, &t::BITS_11),
            ("12", &t::CODES_12, &t::BITS_12),
            ("13", &t::CODES_13, &t::BITS_13),
            ("15", &t::CODES_15, &t::BITS_15),
            ("16", &t::CODES_16, &t::BITS_16),
            ("24", &t::CODES_24, &t::BITS_24),
            ("A", &t::CODES_A, &t::BITS_A),
        ];
        for (name, c, b) in all {
            assert_eq!(c.len(), b.len(), "table {name}");
            let kraft: u64 = b.iter().map(|&l| 1u64 << (20 - l)).sum();
            assert_eq!(kraft, 1 << 20, "table {name}: Kraft sum");
            let s: Vec<String> = c.iter().zip(b).map(|(&c, &l)| format!("{:0w$b}", c, w = l as usize)).collect();
            for (i, x) in s.iter().enumerate() {
                for (j, y) in s.iter().enumerate() {
                    assert!(i == j || !y.starts_with(x.as_str()), "table {name}: {i} {x} is a prefix of {j} {y}");
                }
            }
        }
    }

    /// The synthesis window is smooth (the table was transcribed by hand): magnitudes change
    /// gradually, and its centre is D[256] = 1.144989.
    #[test]
    fn synthesis_window_is_smooth() {
        let d = &tables().d;
        assert!((d[256] - 1.144989).abs() < 1e-5);
        for i in 1..256 {
            let (a, b, c) = (ENWINDOW[i - 1].abs(), ENWINDOW[i].abs(), ENWINDOW[i + 1].abs());
            // Second difference of |D| stays small except where D crosses zero.
            let near_zero = a.min(b).min(c) < 400;
            assert!(near_zero || ((a + c - 2 * b) as f32).abs() <= 0.04 * b as f32 + 60.0, "D around {i}: {a} {b} {c}");
        }
    }

    /// The filterbank passes a constant subband-0 signal as the same DC level, and a tone in
    /// another subband without a DC offset (the window's signs and symmetry are right).
    #[test]
    fn synthesis_passes_dc_and_tones() {
        let tb = tables();
        for sb in [0usize, 1, 5] {
            let mut st = Channel::default();
            let mut all = Vec::new();
            for slot in 0..60 {
                let mut s = [0.0f32; 32];
                // Odd subbands are frequency-inverted: alternate the sign per slot.
                s[sb] = if sb % 2 == 1 && slot % 2 == 1 { -1.0 } else { 1.0 };
                let mut o = [0.0f32; 32];
                synth(tb, &mut st, &s, &mut o);
                all.extend_from_slice(&o);
            }
            let tail = &all[32 * 30..];
            let mean = tail.iter().sum::<f32>() / tail.len() as f32;
            let rms = (tail.iter().map(|v| v * v).sum::<f32>() / tail.len() as f32).sqrt();
            assert!((rms - 1.0).abs() < 0.01, "subband {sb}: rms {rms}");
            if sb == 0 {
                assert!(tail.iter().all(|v| (v - 1.0).abs() < 0.01), "DC passes unchanged");
            } else {
                assert!(mean.abs() < 0.01, "subband {sb}: mean {mean}");
            }
        }
    }


    /// Codes longer than 16 bits (tables 13 and 16, up to 19) decode to their symbols. They
    /// once came out wrong because the u16 code was shifted by 16+ bits.
    #[test]
    fn long_codes_decode() {
        for (codes, bits) in [(&t::CODES_13[..], &t::BITS_13[..]), (&t::CODES_16[..], &t::BITS_16[..])] {
            let tree = Tree::new(codes, bits);
            for sym in (0..256).filter(|&s| bits[s] > 16) {
                // The code left-aligned in a 4-byte buffer.
                let word = (codes[sym] as u32) << (32 - bits[sym] as u32);
                let buf = word.to_be_bytes();
                let mut b = Bits { d: &buf, pos: 0 };
                assert_eq!(tree.decode(&mut b), sym, "{} bits", bits[sym]);
                assert_eq!(b.pos, bits[sym] as usize);
            }
        }
    }

    #[test]
    fn headers_parse() {
        let h = Header::parse(&[0xFF, 0xFB, 0xA0, 0xC0]).unwrap();
        assert!(h.mpeg1 && h.rate == 44100 && h.channels == 1 && h.len == 522 && h.samples() == 1152);
        let h = Header::parse(&[0xFF, 0xF3, 0xE8, 0xC0]).unwrap();
        assert!(!h.mpeg1 && h.rate == 16000 && h.samples() == 576);
        assert!(Header::parse(&[0xFF, 0xFB, 0xF0, 0xC0]).is_none(), "bad bitrate");
    }
}
