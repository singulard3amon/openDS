//! DDS decoding to RGBA8 (DXT1/3/5 and uncompressed 32/24-bit), plus box downscaling.
use crate::{fmt_err, Rd, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

fn rgb565(c: u16) -> [u8; 3] {
    let (r, g, b) = ((c >> 11) & 31, (c >> 5) & 63, c & 31);
    [((r << 3) | (r >> 2)) as u8, ((g << 2) | (g >> 4)) as u8, ((b << 3) | (b >> 2)) as u8]
}

fn dxt_color_block(b: &[u8], opaque_only_4: bool) -> [[u8; 4]; 16] {
    let c0 = u16::from_le_bytes([b[0], b[1]]);
    let c1 = u16::from_le_bytes([b[2], b[3]]);
    let (p0, p1) = (rgb565(c0), rgb565(c1));
    let mut pal = [[0u8; 4]; 4];
    pal[0] = [p0[0], p0[1], p0[2], 255];
    pal[1] = [p1[0], p1[1], p1[2], 255];
    let mix = |a: u8, b: u8, wa: u32, wb: u32, d: u32| ((a as u32 * wa + b as u32 * wb) / d) as u8;
    if c0 > c1 || opaque_only_4 {
        for i in 0..3 {
            pal[2][i] = mix(p0[i], p1[i], 2, 1, 3);
            pal[3][i] = mix(p0[i], p1[i], 1, 2, 3);
        }
        pal[2][3] = 255;
        pal[3][3] = 255;
    } else {
        for i in 0..3 {
            pal[2][i] = mix(p0[i], p1[i], 1, 1, 2);
        }
        pal[2][3] = 255;
        pal[3] = [0, 0, 0, 0];
    }
    let bits = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    let mut out = [[0u8; 4]; 16];
    for (i, o) in out.iter_mut().enumerate() {
        *o = pal[((bits >> (2 * i)) & 3) as usize];
    }
    out
}

fn dxt5_alpha(b: &[u8]) -> [u8; 16] {
    let (a0, a1) = (b[0] as u32, b[1] as u32);
    let mut pal = [0u8; 8];
    pal[0] = a0 as u8;
    pal[1] = a1 as u8;
    if a0 > a1 {
        for i in 1..7u32 {
            pal[i as usize + 1] = (((7 - i) * a0 + i * a1) / 7) as u8;
        }
    } else {
        for i in 1..5u32 {
            pal[i as usize + 1] = (((5 - i) * a0 + i * a1) / 5) as u8;
        }
        pal[6] = 0;
        pal[7] = 255;
    }
    let mut bits = 0u64;
    for (i, &x) in b[2..8].iter().enumerate() {
        bits |= (x as u64) << (8 * i);
    }
    let mut out = [0u8; 16];
    for (i, o) in out.iter_mut().enumerate() {
        *o = pal[((bits >> (3 * i)) & 7) as usize];
    }
    out
}

pub fn decode(d: &[u8]) -> Result<Image> {
    if d.len() < 128 || &d[0..4] != b"DDS " {
        return fmt_err("not a DDS file");
    }
    let r = Rd::new(d, false);
    let (h, w) = (r.u32(12)? as usize, r.u32(16)? as usize);
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return fmt_err("bad DDS size");
    }
    let pf_flags = r.u32(80)?;
    let four = r.slice(84, 4)?;
    let data = &d[128..];
    let mut rgba = vec![0u8; w * h * 4];
    let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
    if pf_flags & 4 != 0 {
        let bsize = if four == b"DXT1" { 8 } else if four == b"DXT3" || four == b"DXT5" { 16 } else { return fmt_err(format!("unsupported DDS fourcc {:?}", four)) };
        if data.len() < bw * bh * bsize {
            return fmt_err("DDS data truncated");
        }
        for by in 0..bh {
            for bx in 0..bw {
                let blk = &data[(by * bw + bx) * bsize..][..bsize];
                let (col, alpha): ([[u8; 4]; 16], Option<[u8; 16]>) = match four {
                    b"DXT1" => (dxt_color_block(blk, false), None),
                    b"DXT3" => {
                        let mut a = [0u8; 16];
                        for i in 0..16 {
                            let n = (blk[i / 2] >> (4 * (i % 2))) & 15;
                            a[i] = n * 17;
                        }
                        (dxt_color_block(&blk[8..], true), Some(a))
                    }
                    _ => (dxt_color_block(&blk[8..], true), Some(dxt5_alpha(blk))),
                };
                for i in 0..16 {
                    let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
                    if x < w && y < h {
                        let mut px = col[i];
                        if let Some(a) = alpha {
                            px[3] = a[i];
                        }
                        rgba[(y * w + x) * 4..][..4].copy_from_slice(&px);
                    }
                }
            }
        }
    } else if pf_flags & 0x40 != 0 && (r.u32(88)? == 32 || r.u32(88)? == 24) {
        let bpp = r.u32(88)? as usize / 8;
        if data.len() < w * h * bpp {
            return fmt_err("DDS data truncated");
        }
        let (rm, gm, bm) = (r.u32(92)?, r.u32(96)?, r.u32(100)?);
        let shift = |m: u32| if m == 0 { 0 } else { m.trailing_zeros() };
        for i in 0..w * h {
            let mut v = 0u32;
            for k in 0..bpp {
                v |= (data[i * bpp + k] as u32) << (8 * k);
            }
            rgba[i * 4] = ((v & rm) >> shift(rm)) as u8;
            rgba[i * 4 + 1] = ((v & gm) >> shift(gm)) as u8;
            rgba[i * 4 + 2] = ((v & bm) >> shift(bm)) as u8;
            rgba[i * 4 + 3] = if bpp == 4 && pf_flags & 1 != 0 { (v >> 24) as u8 } else { 255 };
        }
    } else {
        return fmt_err("unsupported DDS pixel format");
    }
    Ok(Image { w, h, rgba })
}

/// A cube map's six faces (D3D order +X -X +Y -Y +Z -Z): each top mip's mean colour, RGB over
/// alpha per texel as DS1's HemEnv pixel shaders read their env cube (`rgb / a`; DXT1's
/// transparent texels are skipped). An irradiance cube is smooth, so six colours stand for it.
pub fn cube_face_means(d: &[u8]) -> Result<[[f32; 3]; 6]> {
    if d.len() < 128 || &d[0..4] != b"DDS " {
        return fmt_err("not a DDS file");
    }
    let r = Rd::new(d, false);
    let (h, w, mips, caps2) = (r.u32(12)? as usize, r.u32(16)? as usize, (r.u32(28)? as usize).max(1), r.u32(112)?);
    if caps2 & 0x200 == 0 {
        return fmt_err("not a cube map");
    }
    let bsize = match r.slice(84, 4)? {
        b"DXT1" => 8,
        b"DXT3" | b"DXT5" => 16,
        f => return fmt_err(format!("unsupported cube fourcc {f:?}")),
    };
    let level = |m: usize| (w >> m).max(1).div_ceil(4) * (h >> m).max(1).div_ceil(4) * bsize;
    let face: usize = (0..mips).map(level).sum();
    let mut out = [[0.0; 3]; 6];
    for (f, o) in out.iter_mut().enumerate() {
        let Some(top) = d.get(128 + f * face..128 + f * face + level(0)) else { return fmt_err("cube map truncated") };
        let mut one = d[..128].to_vec();
        one.extend_from_slice(top);
        let img = decode(&one)?;
        let (mut s, mut n) = ([0.0f64; 3], 0usize);
        for p in img.rgba.chunks(4).filter(|p| p[3] > 0) {
            let a = p[3] as f64 / 255.0;
            for k in 0..3 {
                s[k] += p[k] as f64 / 255.0 / a;
            }
            n += 1;
        }
        *o = s.map(|v| (v / n.max(1) as f64) as f32);
    }
    Ok(out)
}

/// Halves the image (2x2 box filter) until neither side exceeds `max`.
pub fn downscale(mut img: Image, max: usize) -> Image {
    while img.w > max.max(1) || img.h > max.max(1) {
        let (nw, nh) = ((img.w / 2).max(1), (img.h / 2).max(1));
        let mut out = vec![0u8; nw * nh * 4];
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let mut s = 0u32;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let (sx, sy) = ((x * 2 + dx).min(img.w - 1), (y * 2 + dy).min(img.h - 1));
                        s += img.rgba[(sy * img.w + sx) * 4 + c] as u32;
                    }
                    out[(y * nw + x) * 4 + c] = (s / 4) as u8;
                }
            }
        }
        img = Image { w: nw, h: nh, rgba: out };
    }
    img
}

/// True if any pixel is not fully opaque.
pub fn has_alpha(img: &Image) -> bool {
    img.rgba.chunks_exact(4).any(|p| p[3] < 250)
}

/// Packs to RGB565 (GL_UNSIGNED_SHORT_5_6_5), halving GPU memory for opaque textures.
pub fn to_rgb565(img: &Image) -> Vec<u16> {
    img.rgba
        .chunks_exact(4)
        .map(|p| ((p[0] as u16 >> 3) << 11) | ((p[1] as u16 >> 2) << 5) | (p[2] as u16 >> 3))
        .collect()
}

/// Packs to RGBA4444 (GL_UNSIGNED_SHORT_4_4_4_4) for textures with alpha.
pub fn to_rgba4444(img: &Image) -> Vec<u16> {
    img.rgba
        .chunks_exact(4)
        .map(|p| ((p[0] as u16 >> 4) << 12) | ((p[1] as u16 >> 4) << 8) | ((p[2] as u16 >> 4) << 4) | (p[3] as u16 >> 4))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sixteen_bit_packing() {
        let img = Image { w: 2, h: 1, rgba: vec![255, 0, 255, 255, 0, 255, 0, 128] };
        assert_eq!(to_rgb565(&img), vec![0xF81F, 0x07E0]);
        assert_eq!(to_rgba4444(&img), vec![0xF0FF, 0x0F08]);
        assert!(has_alpha(&img));
    }

    fn header(w: u32, h: u32, flags: u32, four: &[u8; 4]) -> Vec<u8> {
        let mut v = vec![0u8; 128];
        v[0..4].copy_from_slice(b"DDS ");
        v[12..16].copy_from_slice(&h.to_le_bytes());
        v[16..20].copy_from_slice(&w.to_le_bytes());
        v[80..84].copy_from_slice(&flags.to_le_bytes());
        v[84..88].copy_from_slice(four);
        v
    }

    #[test]
    fn dxt1_solid_red() {
        let mut d = header(4, 4, 4, b"DXT1");
        d.extend_from_slice(&[0x00, 0xf8, 0x00, 0xf8, 0, 0, 0, 0]);
        let img = decode(&d).unwrap();
        assert_eq!((img.w, img.h), (4, 4));
        assert_eq!(&img.rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&img.rgba[60..64], &[255, 0, 0, 255]);
    }

    #[test]
    fn dxt5_alpha_and_color() {
        let mut d = header(4, 4, 4, b"DXT5");
        d.extend_from_slice(&[255, 0, 0, 0, 0, 0, 0, 0]); // alpha all index0 = 255
        d.extend_from_slice(&[0xe0, 0x07, 0xe0, 0x07, 0, 0, 0, 0]); // green
        let img = decode(&d).unwrap();
        assert_eq!(&img.rgba[0..4], &[0, 255, 0, 255]);
    }

    #[test]
    fn rgba_uncompressed_and_downscale() {
        let mut d = header(2, 2, 0x41, b"\0\0\0\0");
        d[88..92].copy_from_slice(&32u32.to_le_bytes());
        for (o, m) in [(92, 0xffu32 << 16), (96, 0xff << 8), (100, 0xff)] {
            d[o..o + 4].copy_from_slice(&m.to_le_bytes());
        }
        for _ in 0..4 {
            d.extend_from_slice(&[0, 0, 200, 255]); // B G R A -> red 200
        }
        let img = decode(&d).unwrap();
        assert_eq!(&img.rgba[0..4], &[200, 0, 0, 255]);
        let s = downscale(img, 1);
        assert_eq!((s.w, s.h), (1, 1));
        assert_eq!(&s.rgba[0..4], &[200, 0, 0, 255]);
    }

    #[test]
    fn cube_faces_average_their_top_mip_in_order() {
        // 8x8 DXT1, 2 mips (4 + 1 blocks a face); each face one solid 565 colour, its small
        // mip black so a wrong stride would show.
        let mut d = header(8, 8, 4, b"DXT1");
        d[28..32].copy_from_slice(&2u32.to_le_bytes());
        d[112..116].copy_from_slice(&0xfe00u32.to_le_bytes());
        let cols: [u16; 6] = [0xf800, 0x07e0, 0x001f, 0xffff, 0x8410, 0x0000];
        for c in cols {
            for _ in 0..4 {
                d.extend_from_slice(&c.to_le_bytes());
                d.extend_from_slice(&c.to_le_bytes());
                d.extend_from_slice(&[0; 4]);
            }
            d.extend_from_slice(&[0; 8]);
        }
        let f = cube_face_means(&d).unwrap();
        let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.02);
        assert!(close(f[0], [1.0, 0.0, 0.0]) && close(f[1], [0.0, 1.0, 0.0]) && close(f[2], [0.0, 0.0, 1.0]), "{f:?}");
        assert!(close(f[3], [1.0; 3]) && close(f[4], [0.52, 0.51, 0.52]) && close(f[5], [0.0; 3]), "{f:?}");
        assert!(cube_face_means(&d[..d.len() - 9]).is_err(), "the last face's top mip cut");
        d[112..116].copy_from_slice(&0u32.to_le_bytes());
        assert!(cube_face_means(&d).is_err(), "a plain texture is no cube");
    }

    #[test]
    fn rejects_bad() {
        assert!(decode(b"nope").is_err());
        let mut d = header(8, 8, 4, b"DXT1");
        d.extend_from_slice(&[0; 8]);
        assert!(decode(&d).is_err());
    }
}
