//! Havok packfile (`.hkx`, `hk_2010.2.0-r1`): header, section table and class-name list.
//!
//! Object decoding (skeletons, animations, collision) is built on `section_data`.
use crate::{fmt_err, Rd, Result};

pub const MAGIC: [u8; 8] = [0x57, 0xE0, 0xE0, 0x57, 0x10, 0xC0, 0xC0, 0x10];

#[derive(Debug, Clone)]
pub struct Section {
    pub name: String,
    /// Absolute file offset of the section data.
    pub data_start: usize,
    pub local_fixups: usize,
    pub global_fixups: usize,
    pub virtual_fixups: usize,
    pub exports: usize,
    pub imports: usize,
    pub end: usize,
}

impl Section {
    /// Section data without its trailing fixup tables.
    pub fn data_len(&self) -> usize {
        self.local_fixups
    }
}

#[derive(Debug, Clone)]
pub struct Hkx {
    pub version: String,
    pub file_version: u32,
    pub pointer_size: u8,
    pub contents_section: u32,
    pub sections: Vec<Section>,
}

fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0 || c == 0xFF).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

pub fn parse(d: &[u8]) -> Result<Hkx> {
    if d.len() < 0x40 || d[..8] != MAGIC {
        return fmt_err("not a Havok packfile");
    }
    let r = Rd::new(d, false);
    let file_version = r.u32(0xC)?;
    let pointer_size = d[0x10];
    if d[0x11] != 1 {
        return fmt_err("big-endian Havok packfiles are unsupported");
    }
    let count = r.u32(0x14)? as usize;
    if count == 0 || count > 16 {
        return fmt_err("implausible Havok section count");
    }
    let version = cstr(r.slice(0x28, 0x10)?);
    let mut sections = Vec::with_capacity(count);
    for i in 0..count {
        let b = 0x40 + i * 0x30;
        let name = cstr(r.slice(b, 19)?);
        let base = r.u32(b + 0x14)? as usize;
        let rel = |o: usize| -> Result<usize> { Ok(r.u32(b + o)? as usize) };
        let s = Section {
            name,
            data_start: base,
            local_fixups: rel(0x18)?,
            global_fixups: rel(0x1C)?,
            virtual_fixups: rel(0x20)?,
            exports: rel(0x24)?,
            imports: rel(0x28)?,
            end: rel(0x2C)?,
        };
        if base + s.end > d.len() {
            return fmt_err("Havok section exceeds file");
        }
        sections.push(s);
    }
    Ok(Hkx { version, file_version, pointer_size, contents_section: r.u32(0x18)?, sections })
}

impl Hkx {
    pub fn section(&self, name: &str) -> Option<&Section> {
        self.sections.iter().find(|s| s.name == name)
    }

    pub fn section_data<'a>(&self, d: &'a [u8], name: &str) -> Option<&'a [u8]> {
        let s = self.section(name)?;
        d.get(s.data_start..s.data_start + s.end)
    }

    /// Class names declared in `__classnames__` (signature, name).
    pub fn class_names(&self, d: &[u8]) -> Vec<(u32, String)> {
        let Some(data) = self.section_data(d, "__classnames__") else { return Vec::new() };
        let data = &data[..self.section("__classnames__").map_or(0, |s| s.data_len()).min(data.len())];
        let mut out = Vec::new();
        let mut i = 0;
        while i + 5 <= data.len() {
            let sig = u32::from_le_bytes(data[i..i + 4].try_into().unwrap());
            if sig == 0 || sig == 0xFFFF_FFFF || data[i + 4] != 9 {
                break;
            }
            let rest = &data[i + 5..];
            let Some(n) = rest.iter().position(|&c| c == 0) else { break };
            out.push((sig, String::from_utf8_lossy(&rest[..n]).into_owned()));
            i += 5 + n + 1;
        }
        out
    }
}

/// Object view of the `__data__` section with pointer fixups resolved (32-bit packfiles).
pub struct Objects<'a> {
    /// Section data (without fixup tables).
    pub data: &'a [u8],
    local: std::collections::HashMap<u32, u32>,
    global: std::collections::HashMap<u32, u32>,
    /// (offset in data, class name) for every object.
    pub objects: Vec<(usize, String)>,
}

impl Hkx {
    pub fn objects<'a>(&self, d: &'a [u8]) -> Result<Objects<'a>> {
        if self.pointer_size != 4 {
            return fmt_err("only 32-bit Havok packfiles are supported");
        }
        let di = self.sections.iter().position(|s| s.name == "__data__").ok_or_else(|| crate::Error::Format("no __data__".into()))?;
        let ci = self.sections.iter().position(|s| s.name == "__classnames__");
        let s = &self.sections[di];
        let all = &d[s.data_start..s.data_start + s.end];
        let r = Rd::new(all, false);
        let mut local = std::collections::HashMap::new();
        let mut o = s.local_fixups;
        while o + 8 <= s.global_fixups {
            let src = r.u32(o)?;
            if src != u32::MAX {
                local.insert(src, r.u32(o + 4)?);
            }
            o += 8;
        }
        let mut global = std::collections::HashMap::new();
        let mut o = s.global_fixups;
        while o + 12 <= s.virtual_fixups {
            let src = r.u32(o)?;
            if src != u32::MAX && r.u32(o + 4)? as usize == di {
                global.insert(src, r.u32(o + 8)?);
            }
            o += 12;
        }
        let names = ci.and_then(|c| self.section_data(d, &self.sections[c].name));
        let mut objects = Vec::new();
        let mut o = s.virtual_fixups;
        while o + 12 <= s.exports {
            let src = r.u32(o)?;
            if src != u32::MAX {
                let no = r.u32(o + 8)? as usize;
                let name = names.map(|n| Rd::new(n, false).cstr(no, false).unwrap_or_default()).unwrap_or_default();
                objects.push((src as usize, name));
            }
            o += 12;
        }
        Ok(Objects { data: &all[..s.local_fixups], local, global, objects })
    }
}

impl<'a> Objects<'a> {
    fn r(&self) -> Rd<'a> {
        Rd::new(self.data, false)
    }
    pub fn u32(&self, o: usize) -> Result<u32> {
        self.r().u32(o)
    }
    pub fn i32(&self, o: usize) -> Result<i32> {
        self.r().i32(o)
    }
    pub fn f32(&self, o: usize) -> Result<f32> {
        self.r().f32(o)
    }
    pub fn u8(&self, o: usize) -> Result<u8> {
        self.r().u8(o)
    }
    pub fn i16(&self, o: usize) -> Result<i16> {
        Ok(self.r().u16(o)? as i16)
    }
    /// Resolved pointer stored at `o`, if any.
    pub fn ptr(&self, o: usize) -> Option<usize> {
        let k = o as u32;
        self.local.get(&k).or_else(|| self.global.get(&k)).map(|&v| v as usize)
    }
    /// hkArray at `o`: (data offset, element count). Empty arrays have no data.
    pub fn array(&self, o: usize) -> Result<(usize, usize)> {
        let n = self.u32(o + 4)? as usize;
        if n == 0 {
            return Ok((0, 0));
        }
        match self.ptr(o) {
            Some(p) if p + n <= self.data.len() => Ok((p, n)),
            _ => fmt_err(format!("unresolved hkArray at {o:#x}")),
        }
    }
    pub fn string(&self, o: usize) -> String {
        self.ptr(o).and_then(|p| self.r().cstr(p, false).ok()).unwrap_or_default()
    }
    pub fn find(&self, class: &str) -> Vec<usize> {
        self.objects.iter().filter(|(_, c)| c == class).map(|(o, _)| *o).collect()
    }
    pub fn class_at(&self, o: usize) -> Option<&str> {
        self.objects.iter().find(|(x, _)| *x == o).map(|(_, c)| c.as_str())
    }
    pub fn vec4(&self, o: usize) -> Result<[f32; 4]> {
        Ok([self.f32(o)?, self.f32(o + 4)?, self.f32(o + 8)?, self.f32(o + 12)?])
    }
}

/// hkQsTransform: translation, rotation quaternion (x, y, z, w), scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Qs {
    pub t: [f32; 3],
    pub q: [f32; 4],
    pub s: [f32; 3],
}

impl Default for Qs {
    fn default() -> Self {
        Qs { t: [0.0; 3], q: [0.0, 0.0, 0.0, 1.0], s: [1.0; 3] }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Skeleton {
    pub name: String,
    pub bones: Vec<String>,
    pub parents: Vec<i16>,
    pub ref_pose: Vec<Qs>,
}

impl Skeleton {
    pub fn bone(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|b| b == name)
    }
}

fn read_qs(o: &Objects, p: usize) -> Result<Qs> {
    let t = o.vec4(p)?;
    let q = o.vec4(p + 16)?;
    let s = o.vec4(p + 32)?;
    Ok(Qs { t: [t[0], t[1], t[2]], q, s: [s[0], s[1], s[2]] })
}

/// hkaSkeleton (hk2010, 32-bit).
pub fn read_skeleton(o: &Objects, at: usize) -> Result<Skeleton> {
    let (pp, pn) = o.array(at + 0x0C)?;
    let (bp, bn) = o.array(at + 0x18)?;
    let (rp, rn) = o.array(at + 0x24)?;
    if pn != bn || (rn != 0 && rn != bn) {
        return fmt_err(format!("skeleton arrays disagree: {pn} parents, {bn} bones, {rn} poses"));
    }
    let mut s = Skeleton { name: o.string(at + 8), ..Default::default() };
    for i in 0..bn {
        s.parents.push(o.i16(pp + i * 2)?);
        s.bones.push(o.string(bp + i * 8));
        s.ref_pose.push(if rn > 0 { read_qs(o, rp + i * 48)? } else { Qs::default() });
    }
    if s.parents.iter().any(|&p| p >= 0 && p as usize >= bn) {
        return fmt_err("skeleton parent index out of range");
    }
    Ok(s)
}

/// Raw hkaSplineCompressedAnimation / hkaInterleavedUncompressedAnimation data.
#[derive(Debug, Clone, Default)]
pub struct AnimData {
    pub class: String,
    pub duration: f32,
    pub tracks: usize,
    pub float_tracks: usize,
    pub frames: usize,
    pub blocks: usize,
    pub max_frames_per_block: usize,
    pub frame_duration: f32,
    pub block_offsets: Vec<u32>,
    pub transform_offsets: Vec<u32>,
    pub data: Vec<u8>,
    /// Interleaved animations: frames * tracks transforms.
    pub raw: Vec<Qs>,
    /// Root motion samples (x, y, z, yaw) from hkaDefaultAnimatedReferenceFrame.
    pub root_motion: Vec<[f32; 4]>,
    pub track_to_bone: Vec<i16>,
}

fn u32_array(o: &Objects, at: usize) -> Result<Vec<u32>> {
    let (p, n) = o.array(at)?;
    (0..n).map(|i| o.u32(p + i * 4)).collect()
}

/// Reads the animation, its root motion and its binding from an animation HKX.
pub fn read_animation(o: &Objects) -> Result<AnimData> {
    let (at, class) = o
        .objects
        .iter()
        .find(|(_, c)| c == "hkaSplineCompressedAnimation" || c == "hkaInterleavedUncompressedAnimation")
        .map(|(a, c)| (*a, c.clone()))
        .ok_or_else(|| crate::Error::Format("no animation object".into()))?;
    let mut a = AnimData {
        class: class.clone(),
        duration: o.f32(at + 0x0C)?,
        tracks: o.i32(at + 0x10)?.max(0) as usize,
        float_tracks: o.i32(at + 0x14)?.max(0) as usize,
        ..Default::default()
    };
    if !(0.0..1.0e4).contains(&a.duration) || a.tracks > 4096 {
        return fmt_err("implausible hkaAnimation header");
    }
    if class == "hkaSplineCompressedAnimation" {
        a.frames = o.i32(at + 0x28)?.max(0) as usize;
        a.blocks = o.i32(at + 0x2C)?.max(0) as usize;
        a.max_frames_per_block = o.i32(at + 0x30)?.max(0) as usize;
        a.frame_duration = o.f32(at + 0x40)?;
        a.block_offsets = u32_array(o, at + 0x44)?;
        a.transform_offsets = u32_array(o, at + 0x5C)?;
        let (dp, dn) = o.array(at + 0x74)?;
        a.data = o.data[dp..dp + dn].to_vec();
        if a.blocks == 0 || a.block_offsets.len() != a.blocks || a.max_frames_per_block < 2 || a.frames == 0 {
            return fmt_err("implausible spline animation header");
        }
    } else {
        let (tp, tn) = o.array(at + 0x28)?;
        for i in 0..tn {
            a.raw.push(read_qs(o, tp + i * 48)?);
        }
        if a.tracks > 0 {
            a.frames = tn / a.tracks;
        }
        a.frame_duration = if a.frames > 1 { a.duration / (a.frames - 1) as f32 } else { a.duration };
    }
    if let Some(rf) = o.ptr(at + 0x18) {
        if o.class_at(rf) == Some("hkaDefaultAnimatedReferenceFrame") {
            let (sp, sn) = o.array(rf + 0x34)?;
            for i in 0..sn {
                a.root_motion.push(o.vec4(sp + i * 16)?);
            }
        }
    }
    if let Some(&b) = o.find("hkaAnimationBinding").first() {
        let (mp, mn) = o.array(b + 0x10)?;
        for i in 0..mn {
            a.track_to_bone.push(o.i16(mp + i * 2)?);
        }
    }
    Ok(a)
}

/// Builds triangles from a mesh subpart. DS1 stores each triangle as 4 indices
/// (a, b, c, padding); out-of-range and degenerate triangles are dropped.
pub fn subpart_tris(verts: &[[f32; 3]], idx: &[u32]) -> Vec<[[f32; 3]; 3]> {
    idx.chunks_exact(4)
        .filter(|t| t[..3].iter().all(|&i| (i as usize) < verts.len()) && t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
        .map(|t| [verts[t[0] as usize], verts[t[1] as usize], verts[t[2] as usize]])
        .collect()
}

/// Collision triangles with a FromSoft hit-material id per triangle (`u32::MAX` = unknown).
#[derive(Debug, Default, Clone)]
pub struct CollisionMesh {
    pub tris: Vec<[[f32; 3]; 3]>,
    pub materials: Vec<u32>,
    /// MSB collision parts with an entity id (event-switchable hits): (entity, range of `tris`).
    pub parts: Vec<(i64, std::ops::Range<usize>)>,
    /// Every MSB collision part: (range of `tris`, its display groups; see [`crate::msb::Part`]).
    pub groups: Vec<(std::ops::Range<usize>, [u32; 4])>,
    /// Every MSB collision part's place name id (`crate::msb::Part::place_name`), as `groups`.
    pub places: Vec<i16>,
    /// Every MSB collision part's camera (`crate::msb::Part::lock_cam`'s first), as `groups`.
    pub cams: Vec<i16>,
    /// Every MSB collision part's (LightBank, FogBank, ToneCorrectBank, ToneMapBank) rows, as
    /// `groups`: the light DS1 gives the characters standing on it, its colour grading and
    /// eye adaptation.
    pub draws: Vec<[u8; 4]>,
    /// ... and ShadowBank rows ([`crate::msb::Part::shadow_id`]), as `groups`.
    pub shadows: Vec<u8>,
    /// The fall-death planes ([`crate::map::HIT_FILTER_FALL_PLANES`]): not solid, kept apart.
    pub falls: Vec<[[f32; 3]; 3]>,
    /// The fall-death planes with an entity id (switched by the scripts): (entity, range of
    /// `falls`).
    pub fall_parts: Vec<(i64, std::ops::Range<usize>)>,
}

/// Map-space collision of a map collision HKX (`hkpStorageExtendedMeshShape` mesh subparts).
/// Each subpart's hit material comes from the matching `CustomMeshParameter` (u32 at +0x20).
pub fn read_collision(o: &Objects) -> Result<CollisionMesh> {
    let mut out = CollisionMesh::default();
    let params = o.find("CustomMeshParameter");
    let subparts = o.find("hkpStorageExtendedMeshShapeMeshSubpartStorage");
    for (k, &s) in subparts.iter().enumerate() {
        let (vp, vn) = o.array(s + 8)?;
        let verts = (0..vn).map(|i| o.vec4(vp + i * 16).map(|v| [v[0], v[1], v[2]])).collect::<Result<Vec<_>>>()?;
        let (p16, n16) = o.array(s + 32)?;
        let (p32, n32) = o.array(s + 44)?;
        let mut idx = (0..n16).map(|i| o.i16(p16 + i * 2).map(|v| v as u16 as u32)).collect::<Result<Vec<_>>>()?;
        for i in 0..n32 {
            idx.push(o.u32(p32 + i * 4)?);
        }
        let t = subpart_tris(&verts, &idx);
        let mat = if params.len() == subparts.len() { o.u32(params[k] + 0x20).unwrap_or(u32::MAX) } else { u32::MAX };
        out.materials.extend(std::iter::repeat(mat).take(t.len()));
        out.tris.extend(t);
    }
    Ok(out)
}

/// Box collision shapes of an object HKX (fog gates, doors, gates): (centre, half extents) in
/// object space.
/// - `hkpBoxShape` half extents at +0x20; an `hkpConvexTranslateShape` holds the child at +0x18
///   and its translation at +0x20.
/// - The rigid body that carries a shape places it: `hkpRigidBody`'s collidable shape at +0x10,
///   its transform at +0xF0 (rotation columns) and +0x120 (translation). A body keyed to a
///   moving bone sits at that bone: the Undead Burg's portcullis (o1201) has its box on a body
///   5 m up, where its bone hangs it open. A rotated box is kept as the box around it (exact for
///   quarter turns).
/// - Boxes under rotated transform shapes are not supported.
pub fn read_boxes(o: &Objects) -> Vec<([f32; 3], [f32; 3])> {
    let half = |b: usize| o.vec4(b + 0x20).ok().map(|v| [v[0], v[1], v[2]]).filter(|h| h.iter().all(|x| x.is_finite() && *x > 0.0 && *x < 1.0e3));
    let bodies: std::collections::HashMap<usize, ([[f32; 4]; 3], [f32; 4])> = o
        .find("hkpRigidBody")
        .into_iter()
        .filter_map(|b| {
            let shape = o.ptr(b + 0x10)?;
            let r = [o.vec4(b + 0xF0).ok()?, o.vec4(b + 0x100).ok()?, o.vec4(b + 0x110).ok()?];
            let t = o.vec4(b + 0x120).ok()?;
            let unit = r.iter().all(|c| ((c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt() - 1.0).abs() < 1.0e-2);
            (unit && t[..3].iter().all(|x| x.is_finite() && x.abs() < 1.0e4)).then_some((shape, (r, t)))
        })
        .collect();
    let place = |shape: usize, c: [f32; 3], h: [f32; 3]| match bodies.get(&shape) {
        Some((r, t)) => (
            std::array::from_fn(|k| r[0][k] * c[0] + r[1][k] * c[1] + r[2][k] * c[2] + t[k]),
            std::array::from_fn(|k| r[0][k].abs() * h[0] + r[1][k].abs() * h[1] + r[2][k].abs() * h[2]),
        ),
        None => (c, h),
    };
    let mut out = Vec::new();
    let mut used = Vec::new();
    for t in o.find("hkpConvexTranslateShape") {
        let Some(b) = o.ptr(t + 0x18).filter(|&b| o.class_at(b) == Some("hkpBoxShape")) else { continue };
        if let (Some(h), Ok(c)) = (half(b), o.vec4(t + 0x20)) {
            out.push(place(t, [c[0], c[1], c[2]], h));
            used.push(b);
        }
    }
    let wrapped = o.objects.iter().any(|(_, c)| c.starts_with("hkpConvexTransform") || c == "hkpTransformShape" || c == "hkpListShape");
    if !wrapped {
        for b in o.find("hkpBoxShape").into_iter().filter(|b| !used.contains(b)) {
            if let Some(h) = half(b) {
                out.push(place(b, [0.0; 3], h));
            }
        }
    }
    out
}

/// The 12 triangles of an axis-aligned box (centre, half extents).
pub fn box_tris(c: [f32; 3], h: [f32; 3]) -> Vec<[[f32; 3]; 3]> {
    let p = |i: usize| [c[0] + if i & 1 != 0 { h[0] } else { -h[0] }, c[1] + if i & 2 != 0 { h[1] } else { -h[1] }, c[2] + if i & 4 != 0 { h[2] } else { -h[2] }];
    [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]]
        .iter()
        .flat_map(|q| [[p(q[0]), p(q[1]), p(q[2])], [p(q[0]), p(q[2]), p(q[3])]])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_has_twelve_tris_within_bounds() {
        let t = box_tris([0.0, 2.0, 0.0], [1.0, 2.0, 0.5]);
        assert_eq!(t.len(), 12);
        assert!(t.iter().flatten().all(|v| v[0].abs() == 1.0 && (v[1] == 0.0 || v[1] == 4.0) && v[2].abs() == 0.5));
    }

    #[test]
    fn subpart_uses_stride_four_and_skips_bad() {
        let v = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 1.0]];
        let t = subpart_tris(&v, &[0, 1, 2, 0, 1, 3, 2, 0, 0, 0, 1, 0, 0, 1, 9, 0]);
        assert_eq!(t, vec![[v[0], v[1], v[2]], [v[1], v[3], v[2]]]);
    }

    fn tiny() -> Vec<u8> {
        let mut d = vec![0u8; 0x100];
        d[..8].copy_from_slice(&MAGIC);
        d[0xC] = 8;
        d[0x10] = 4;
        d[0x11] = 1;
        d[0x14] = 1;
        d[0x28..0x28 + 14].copy_from_slice(b"hk_2010.2.0-r1");
        d[0x40..0x40 + 14].copy_from_slice(b"__classnames__");
        d[0x53] = 0xFF;
        let put = |d: &mut Vec<u8>, o: usize, v: u32| d[o..o + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut d, 0x54, 0x80);
        put(&mut d, 0x58, 0x20);
        put(&mut d, 0x5C, 0x20);
        put(&mut d, 0x60, 0x20);
        put(&mut d, 0x64, 0x20);
        put(&mut d, 0x68, 0x20);
        put(&mut d, 0x6C, 0x20);
        put(&mut d, 0x80, 0xAABBCCDD);
        d[0x84] = 9;
        d[0x85..0x85 + 11].copy_from_slice(b"hkaSkeleton");
        d
    }

    #[test]
    fn parses_header_and_classes() {
        let d = tiny();
        let h = parse(&d).unwrap();
        assert_eq!((h.version.as_str(), h.pointer_size), ("hk_2010.2.0-r1", 4));
        assert_eq!(h.class_names(&d), vec![(0xAABBCCDD, "hkaSkeleton".to_string())]);
    }

    #[test]
    fn rejects_bad() {
        assert!(parse(b"short").is_err());
        let mut d = tiny();
        d[0x14] = 99;
        assert!(parse(&d).is_err());
    }
}
