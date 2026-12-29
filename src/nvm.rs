//! NVM navigation meshes (DS1 `.nvm`, found in `.nvmbnd` archives): vertices, triangles, adjacency.
use crate::{fmt_err, Rd, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct Triangle {
    pub verts: [u32; 3],
    /// Neighbouring triangle index across each edge, or -1.
    pub edges: [i32; 3],
    /// Raw per-triangle flag word (high bits seen: 0x40000000, 0x10000000, ...; mostly undecoded).
    /// 0x10000000 marks drop links: the steep faces where enemies jump down a level, and the
    /// flat faces at their tops (the Burg's tower stairs, m10_01: 40 steep, 52 flat). Plain floor
    /// is 0 or 0x40000000.
    pub flags: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Nvm {
    pub vertices: Vec<[f32; 3]>,
    pub triangles: Vec<Triangle>,
    /// Bytes from the header's tail offset on (spatial boxes / entity tables); kept for later use.
    pub tail: Vec<u8>,
}

pub fn parse(d: &[u8]) -> Result<Nvm> {
    let r = Rd::new(d, false);
    if r.u32(0)? != 1 {
        return fmt_err("unsupported NVM version");
    }
    let vcount = r.u32(4)? as usize;
    let voff = r.u32(8)? as usize;
    let tcount = r.u32(12)? as usize;
    let toff = r.u32(16)? as usize;
    if vcount > d.len() / 12 || tcount > d.len() / 28 {
        return fmt_err("NVM counts exceed file size");
    }
    let mut vertices = Vec::with_capacity(vcount);
    for i in 0..vcount {
        let o = voff + i * 12;
        vertices.push([r.f32(o)?, r.f32(o + 4)?, r.f32(o + 8)?]);
    }
    let mut triangles = Vec::with_capacity(tcount);
    let mut o = toff;
    for _ in 0..tcount {
        let verts = [r.u32(o)?, r.u32(o + 4)?, r.u32(o + 8)?];
        if verts.iter().any(|&v| v as usize >= vcount) {
            return fmt_err("NVM triangle vertex index out of range");
        }
        let edges = [r.i32(o + 12)?, r.i32(o + 16)?, r.i32(o + 20)?];
        triangles.push(Triangle { verts, edges, flags: r.u32(o + 24)? });
        o += 28;
    }
    let tail_off = (r.u32(20)? as usize).min(d.len());
    Ok(Nvm { vertices, triangles, tail: d[tail_off..].to_vec() })
}

impl Nvm {
    /// Triangle containing the XZ point, if any (Y is ignored; picks the highest below `y`+1).
    pub fn find_triangle(&self, x: f32, y: f32, z: f32) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for (i, t) in self.triangles.iter().enumerate() {
            let [a, b, c] = t.verts.map(|v| self.vertices[v as usize]);
            let s = |p: [f32; 3], q: [f32; 3]| (q[0] - p[0]) * (z - p[2]) - (q[2] - p[2]) * (x - p[0]);
            let (d1, d2, d3) = (s(a, b), s(b, c), s(c, a));
            if (d1 >= 0.0 && d2 >= 0.0 && d3 >= 0.0) || (d1 <= 0.0 && d2 <= 0.0 && d3 <= 0.0) {
                let h = (a[1] + b[1] + c[1]) / 3.0;
                if h <= y + 1.0 && best.map_or(true, |(_, bh)| h > bh) {
                    best = Some((i, h));
                }
            }
        }
        best.map(|b| b.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad() -> Vec<u8> {
        let verts: [[f32; 3]; 4] = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 0.0, 10.0], [10.0, 0.0, 10.0]];
        let mut d = Vec::new();
        for v in [1u32, 4, 0x80, 2, 0x80 + 48] {
            d.extend(v.to_le_bytes());
        }
        d.resize(0x80, 0);
        for v in verts.iter().flatten() {
            d.extend(v.to_le_bytes());
        }
        for (v, e) in [([0u32, 2, 1], [-1i32, 1, -1]), ([3, 1, 2], [-1, 0, -1])] {
            for x in v {
                d.extend(x.to_le_bytes());
            }
            for x in e {
                d.extend(x.to_le_bytes());
            }
            d.extend(0u32.to_le_bytes());
        }
        d
    }

    #[test]
    fn parses_and_locates() {
        let n = parse(&quad()).unwrap();
        assert_eq!((n.vertices.len(), n.triangles.len()), (4, 2));
        assert_eq!(n.triangles[0].edges, [-1, 1, -1]);
        assert!(n.find_triangle(2.0, 0.0, 2.0).is_some());
        assert!(n.find_triangle(20.0, 0.0, 2.0).is_none());
    }

    #[test]
    fn bad_index_is_an_error() {
        let mut d = quad();
        let o = 0x80 + 48;
        d[o..o + 4].copy_from_slice(&99u32.to_le_bytes());
        assert!(parse(&d).is_err());
    }
}
