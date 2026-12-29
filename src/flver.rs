//! FLVER2 model decoding (DS1, version 0x2000C): header, materials, meshes, geometry.
use crate::{fmt_err, Rd, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    pub version: u32,
    pub data_offset: u32,
    pub data_size: u32,
    pub dummy_count: u32,
    pub material_count: u32,
    pub bone_count: u32,
    pub mesh_count: u32,
    pub vertex_buffer_count: u32,
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
    pub face_count: u32,
}

pub fn parse_header(d: &[u8]) -> Result<Header> {
    if d.len() < 0x4c || &d[0..6] != b"FLVER\0" {
        return fmt_err("not a FLVER file");
    }
    let r = Rd::new(d, d[6] == b'B');
    let f3 = |o: usize| -> Result<[f32; 3]> { Ok([r.f32(o)?, r.f32(o + 4)?, r.f32(o + 8)?]) };
    let h = Header {
        version: r.u32(8)?,
        data_offset: r.u32(0x0c)?,
        data_size: r.u32(0x10)?,
        dummy_count: r.u32(0x14)?,
        material_count: r.u32(0x18)?,
        bone_count: r.u32(0x1c)?,
        mesh_count: r.u32(0x20)?,
        vertex_buffer_count: r.u32(0x24)?,
        bbox_min: f3(0x28)?,
        bbox_max: f3(0x34)?,
        face_count: r.u32(0x40)?,
    };
    if h.data_offset as usize > d.len() || h.mesh_count > 0x10000 {
        return fmt_err("implausible FLVER header");
    }
    Ok(h)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Material {
    pub name: String,
    pub mtd: String,
    /// (texture type, path) pairs, e.g. ("g_Diffuse", "...\\m10_xx_d.tga")
    pub textures: Vec<(String, String)>,
}

impl Material {
    /// Lowercase file stem of the diffuse texture, used as a TPF lookup key.
    pub fn diffuse_stem(&self) -> Option<String> {
        let (_, p) = self.textures.iter().find(|(t, _)| t.to_lowercase().contains("diffuse"))?;
        stem_of(p)
    }

    /// Lowercase stem of the texture in an exact slot such as `g_Bumpmap` or `g_Lightmap`.
    pub fn texture_stem(&self, slot: &str) -> Option<String> {
        let (_, p) = self.textures.iter().find(|(t, _)| t.eq_ignore_ascii_case(slot))?;
        stem_of(p)
    }
}

fn stem_of(p: &str) -> Option<String> {
    let f = p.rsplit(['\\', '/']).next()?;
    let stem = f.rsplit_once('.').map_or(f, |x| x.0);
    (!stem.is_empty()).then(|| stem.to_lowercase())
}

#[derive(Debug, Clone, Default)]
pub struct Mesh {
    pub material: usize,
    /// Skinned (weighted) mesh: vertices are in model bind-pose space.
    pub dynamic: bool,
    pub default_bone: i32,
    /// Mesh-local bone slot -> model bone index.
    pub bone_indices: Vec<i32>,
    pub positions: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// Second UV set (lightmap / blend UVs); empty if absent.
    pub uv1: Vec<[f32; 2]>,
    /// Third UV set: the lightmap's on two-texture blends (`[ML]` MTDs, whose second set is
    /// `g_Diffuse_2`'s); empty if absent.
    pub uv2: Vec<[f32; 2]>,
    /// Unit normals from the file; empty if the layout has none.
    pub normals: Vec<[f32; 3]>,
    /// Raw normal W: for rigid meshes the mesh-local bone slot of the vertex.
    pub normal_w: Vec<i32>,
    pub tangents: Vec<[f32; 4]>,
    pub colors: Vec<[u8; 4]>,
    /// Skinning: up to 4 mesh-local bone slots per vertex (index into `bone_indices`).
    pub bone_ids: Vec<[u8; 4]>,
    pub bone_weights: Vec<[f32; 4]>,
    /// Triangle list indices into `positions` (full detail).
    pub indices: Vec<u32>,
    /// Lower detail triangle lists (LOD1, LOD2) when the model provides them.
    pub lods: Vec<Vec<u32>>,
    pub cull_backfaces: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Bone {
    pub name: String,
    pub translation: [f32; 3],
    /// Euler radians.
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
    pub parent: i32,
}

/// Row-major 3x4 affine transform (column-vector convention).
pub type Affine = [[f32; 4]; 3];

pub const IDENTITY: Affine = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];

pub fn affine_mul(a: &Affine, b: &Affine) -> Affine {
    let mut o = [[0.0; 4]; 3];
    for i in 0..3 {
        for j in 0..4 {
            o[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j] + if j == 3 { a[i][3] } else { 0.0 };
        }
    }
    o
}

pub fn affine_point(m: &Affine, p: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2] + m[i][3])
}

pub fn affine_dir(m: &Affine, p: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2])
}

impl Bone {
    /// Local transform T * Ry * Rz * Rx * S.
    pub fn local(&self) -> Affine {
        let [x, y, z] = self.rotation;
        let (sx, cx, sy, cy, sz, cz) = (x.sin(), x.cos(), y.sin(), y.cos(), z.sin(), z.cos());
        let rx: Affine = [[1.0, 0.0, 0.0, 0.0], [0.0, cx, -sx, 0.0], [0.0, sx, cx, 0.0]];
        let ry: Affine = [[cy, 0.0, sy, 0.0], [0.0, 1.0, 0.0, 0.0], [-sy, 0.0, cy, 0.0]];
        let rz: Affine = [[cz, -sz, 0.0, 0.0], [sz, cz, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let s = self.scale;
        let sm: Affine = [[s[0], 0.0, 0.0, 0.0], [0.0, s[1], 0.0, 0.0], [0.0, 0.0, s[2], 0.0]];
        let mut m = affine_mul(&ry, &affine_mul(&rz, &affine_mul(&rx, &sm)));
        for i in 0..3 {
            m[i][3] = self.translation[i];
        }
        m
    }
}

#[derive(Debug, Clone, Default)]
pub struct Model {
    pub materials: Vec<Material>,
    pub meshes: Vec<Mesh>,
    pub bones: Vec<Bone>,
    pub dummies: Vec<Dummy>,
}

/// Dummy poly: a named attachment/effect point (weapon tips, hand grips, sfx spawn points).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dummy {
    pub position: [f32; 3],
    pub forward: [f32; 3],
    pub upward: [f32; 3],
    pub reference_id: i16,
    pub parent_bone: i16,
    /// Bone that moves the dummy when animated.
    pub attach_bone: i16,
}

impl Model {
    /// Model-space transform of every bone (parents applied).
    pub fn bone_world(&self) -> Vec<Affine> {
        let mut out: Vec<Option<Affine>> = vec![None; self.bones.len()];
        fn get(i: usize, bones: &[Bone], out: &mut Vec<Option<Affine>>, depth: usize) -> Affine {
            if let Some(m) = out[i] {
                return m;
            }
            let local = bones[i].local();
            let p = bones[i].parent;
            let m = if p >= 0 && (p as usize) < bones.len() && p as usize != i && depth < 64 {
                affine_mul(&get(p as usize, bones, out, depth + 1), &local)
            } else {
                local
            };
            out[i] = Some(m);
            m
        }
        (0..self.bones.len()).map(|i| get(i, &self.bones, &mut out, 0)).collect()
    }

    /// Transform for one vertex of a rigid mesh: the bone named by its normal W slot, else by
    /// its first bone index (rigid multi-bone objects: each door leaf on its own bone), else
    /// the mesh default bone. Skinned meshes are already in model space.
    pub fn vertex_bone(&self, mesh: &Mesh, v: usize) -> Option<usize> {
        if mesh.dynamic {
            return None;
        }
        let n = mesh.bone_indices.len();
        let slot = mesh.normal_w.get(v).copied().unwrap_or(-1);
        let slot = if slot >= 0 && (slot as usize) < n { Some(slot as usize) } else { mesh.bone_ids.get(v).map(|ids| ids[0] as usize).filter(|&s| s < n) };
        let b = match slot {
            Some(s) if n > 1 => mesh.bone_indices[s],
            _ => mesh.default_bone,
        };
        (b >= 0 && (b as usize) < self.bones.len()).then_some(b as usize)
    }
}

/// Decodes a vertex attribute to 4 floats. `signed_byte` selects (b-127)/127 decoding for
/// byte4 normals/tangents rather than b/255 for colours. Returns (values, raw w).
fn decode4(br: &Rd, o: usize, ty: u32, signed_byte: bool) -> Result<Option<([f32; 4], i32)>> {
    Ok(Some(match ty {
        0x02 => ([br.f32(o)?, br.f32(o + 4)?, br.f32(o + 8)?, 0.0], 0),
        0x03 => {
            let w = br.f32(o + 12)?;
            ([br.f32(o)?, br.f32(o + 4)?, br.f32(o + 8)?, w], w as i32)
        }
        0x10 | 0x11 | 0x13 | 0x2f => {
            let b = [br.u8(o)?, br.u8(o + 1)?, br.u8(o + 2)?, br.u8(o + 3)?];
            let f = |x: u8| if signed_byte { (x as f32 - 127.0) / 127.0 } else { x as f32 / 255.0 };
            ([f(b[0]), f(b[1]), f(b[2]), f(b[3])], b[3] as i32)
        }
        0x1a => {
            let s = [br.u16(o)? as i16, br.u16(o + 2)? as i16, br.u16(o + 4)? as i16, br.u16(o + 6)? as i16];
            ([s[0] as f32 / 32767.0, s[1] as f32 / 32767.0, s[2] as f32 / 32767.0, s[3] as f32 / 32767.0], s[3] as i32)
        }
        0x2e => {
            let s = [br.u16(o)?, br.u16(o + 2)?, br.u16(o + 4)?, br.u16(o + 6)?];
            let f = |x: u16| (x as f32 - 32767.0) / 32767.0;
            ([f(s[0]), f(s[1]), f(s[2]), f(s[3])], s[3] as i32)
        }
        _ => return Ok(None),
    }))
}

fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 1e-6 { [v[0] / l, v[1] / l, v[2] / l] } else { [0.0, 1.0, 0.0] }
}

pub const FACESET_LOD1: u32 = 0x0100_0000;
pub const FACESET_LOD2: u32 = 0x0200_0000;
pub const FACESET_MOTION_BLUR: u32 = 0x8000_0000;

struct Member {
    offset: usize,
    ty: u32,
    semantic: u32,
}

fn type_size(t: u32) -> Option<usize> {
    Some(match t {
        0x00 => 4,
        0x01 => 8,
        0x02 => 12,
        0x03 => 16,
        0x10 | 0x11 | 0x12 | 0x13 | 0x15 => 4,
        0x16 | 0x18 | 0x1a | 0x2e => 8,
        0x2f => 4,
        _ => return None,
    })
}

fn strat(r: &Rd, o: usize, unicode: bool) -> Result<String> {
    r.cstr(o, unicode)
}

/// Splits strips (restart index = all-ones) into a triangle list, dropping degenerates.
fn strip_to_list(idx: &[u32], restart: u32) -> Vec<u32> {
    let mut out = Vec::new();
    let mut run: Vec<u32> = Vec::new();
    let flush = |run: &mut Vec<u32>, out: &mut Vec<u32>| {
        for i in 2..run.len() {
            let (a, b, c) = if i % 2 == 0 { (run[i - 2], run[i - 1], run[i]) } else { (run[i - 1], run[i - 2], run[i]) };
            if a != b && b != c && a != c {
                out.extend_from_slice(&[a, b, c]);
            }
        }
        run.clear();
    };
    for &i in idx {
        if i == restart {
            flush(&mut run, &mut out);
        } else {
            run.push(i);
        }
    }
    flush(&mut run, &mut out);
    out
}

pub fn parse(d: &[u8]) -> Result<Model> {
    let h = parse_header(d)?;
    if h.version < 0x20009 || h.version > 0x2000f {
        return fmt_err(format!("unsupported FLVER version {:#x}", h.version));
    }
    let r = Rd::new(d, d[6] == b'B');
    let index_bits = r.u8(0x48)? as usize;
    let unicode = r.u8(0x49)? != 0;
    let faceset_count = r.u32(0x50)? as usize;
    let layout_count = r.u32(0x54)? as usize;
    let (mat_n, mesh_n, vb_n) = (h.material_count as usize, h.mesh_count as usize, h.vertex_buffer_count as usize);
    if mat_n > 0x10000 || faceset_count > 0x100000 || layout_count > 0x1000 || vb_n > 0x100000 {
        return fmt_err("implausible FLVER counts");
    }
    let data_off = h.data_offset as usize;

    let mat_off = 0x80 + h.dummy_count as usize * 0x40;
    let bone_off = mat_off + mat_n * 0x20;
    let mesh_off = bone_off + h.bone_count as usize * 0x80;
    let fs_off = mesh_off + mesh_n * 0x30;

    // Face set stride differs slightly between revisions; pick the one that validates.
    let index_size = if index_bits == 32 { 4 } else { 2 };
    let fs_ok = |stride: usize| -> bool {
        (0..faceset_count).all(|i| {
            let p = fs_off + i * stride;
            match (r.u32(p + 8), r.u32(p + 12)) {
                (Ok(c), Ok(o)) => (o as usize + c as usize * index_size + data_off) <= d.len(),
                _ => false,
            }
        })
    };
    let fs_stride = [0x20usize, 0x1c, 0x18]
        .into_iter()
        .find(|&s| fs_ok(s) && vb_valid(&r, fs_off + faceset_count * s, vb_n, data_off, d.len()))
        .ok_or_else(|| crate::Error::Format("cannot determine FLVER face set layout".into()))?;
    let vb_off = fs_off + faceset_count * fs_stride;
    let layout_off = vb_off + vb_n * 0x20;
    let tex_off = layout_off + layout_count * 0x10;

    // Layouts
    let mut layouts: Vec<Vec<Member>> = Vec::new();
    for i in 0..layout_count {
        let p = layout_off + i * 0x10;
        let n = r.u32(p)? as usize;
        let mo = r.u32(p + 12)? as usize;
        if n > 64 {
            return fmt_err("implausible layout member count");
        }
        let mut ms = Vec::new();
        for j in 0..n {
            let q = mo + j * 0x14;
            ms.push(Member { offset: r.u32(q + 4)? as usize, ty: r.u32(q + 8)?, semantic: r.u32(q + 12)? });
        }
        layouts.push(ms);
    }

    // Materials
    let mut materials = Vec::new();
    for i in 0..mat_n {
        let p = mat_off + i * 0x20;
        let mut m = Material {
            name: strat(&r, r.u32(p)? as usize, unicode)?,
            mtd: strat(&r, r.u32(p + 4)? as usize, unicode)?,
            textures: Vec::new(),
        };
        let (tn, ti) = (r.u32(p + 8)? as usize, r.u32(p + 12)? as usize);
        if tn > 64 {
            return fmt_err("implausible texture count");
        }
        for t in 0..tn {
            let q = tex_off + (ti + t) * 0x20;
            m.textures.push((strat(&r, r.u32(q + 4)? as usize, unicode)?, strat(&r, r.u32(q)? as usize, unicode)?));
        }
        materials.push(m);
    }

    // Dummy polys
    let mut dummies = Vec::new();
    for i in 0..h.dummy_count as usize {
        let p = 0x80 + i * 0x40;
        let f3 = |o: usize| -> Result<[f32; 3]> { Ok([r.f32(p + o)?, r.f32(p + o + 4)?, r.f32(p + o + 8)?]) };
        dummies.push(Dummy {
            position: f3(0)?,
            forward: f3(0x10)?,
            reference_id: r.u16(p + 0x1C)? as i16,
            parent_bone: r.u16(p + 0x1E)? as i16,
            upward: f3(0x20)?,
            attach_bone: r.u16(p + 0x2C)? as i16,
        });
    }

    // Bones
    let mut bones = Vec::new();
    for i in 0..h.bone_count as usize {
        let p = bone_off + i * 0x80;
        let f3 = |o: usize| -> Result<[f32; 3]> { Ok([r.f32(p + o)?, r.f32(p + o + 4)?, r.f32(p + o + 8)?]) };
        let name_off = r.u32(p + 0xC)? as usize;
        bones.push(Bone {
            name: if name_off > 0 { strat(&r, name_off, unicode).unwrap_or_default() } else { String::new() },
            translation: f3(0)?,
            rotation: f3(0x10)?,
            parent: r.u16(p + 0x1C)? as i16 as i32,
            scale: f3(0x20)?,
        });
    }

    // Meshes
    let mut meshes = Vec::new();
    for i in 0..mesh_n {
        let p = mesh_off + i * 0x30;
        let material = r.u32(p + 4)? as usize;
        let fs_cnt = r.u32(p + 0x20)? as usize;
        let fs_idx_off = r.u32(p + 0x24)? as usize;
        let vb_cnt = r.u32(p + 0x28)? as usize;
        let vb_idx_off = r.u32(p + 0x2c)? as usize;
        if fs_cnt > 64 || vb_cnt > 16 || material >= materials.len().max(1) && !materials.is_empty() {
            return fmt_err("implausible mesh");
        }
        let mut mesh = Mesh { material, ..Default::default() };
        mesh.dynamic = r.u8(p)? != 0;
        mesh.default_bone = r.i32(p + 0x10)?;
        let (bn, bo) = (r.u32(p + 0x14)? as usize, r.u32(p + 0x1C)? as usize);
        if bn <= 256 {
            for k in 0..bn {
                mesh.bone_indices.push(r.i32(bo + k * 4)?);
            }
        }
        for k in 0..vb_cnt {
            let vbi = r.u32(vb_idx_off + k * 4)? as usize;
            if vbi >= vb_n {
                return fmt_err("vertex buffer index out of range");
            }
            let q = vb_off + vbi * 0x20;
            let layout = r.u32(q + 4)? as usize;
            let (vsize, vcount) = (r.u32(q + 8)? as usize, r.u32(q + 12)? as usize);
            let boff = data_off + r.u32(q + 0x1c)? as usize;
            let lay = layouts.get(layout).ok_or_else(|| crate::Error::Format("bad layout index".into()))?;
            if k > 0 && !mesh.positions.is_empty() {
                continue;
            }
            let buf = r.slice(boff, vsize * vcount)?;
            let br = Rd::new(buf, r.be);
            let uvf = |o: usize| -> Result<[f32; 2]> { Ok([br.u16(o)? as i16 as f32 / 1024.0, br.u16(o + 2)? as i16 as f32 / 1024.0]) };
            for v in 0..vcount {
                let base = v * vsize;
                let mut uv_seen = 0;
                for m in lay {
                    if type_size(m.ty).map_or(true, |s| m.offset + s > vsize) {
                        continue;
                    }
                    let o = base + m.offset;
                    match (m.semantic, m.ty) {
                        (0, 0x02 | 0x03) => mesh.positions.push([br.f32(o)?, br.f32(o + 4)?, br.f32(o + 8)?]),
                        (5, _) => {
                            let pair: Option<([f32; 2], Option<[f32; 2]>)> = match m.ty {
                                0x01 => Some(([br.f32(o)?, br.f32(o + 4)?], None)),
                                0x03 => Some(([br.f32(o)?, br.f32(o + 4)?], Some([br.f32(o + 8)?, br.f32(o + 12)?]))),
                                0x12 | 0x15 => Some((uvf(o)?, None)),
                                0x16 | 0x1a => Some((uvf(o)?, Some(uvf(o + 4)?))),
                                _ => None,
                            };
                            if let Some((a, b)) = pair {
                                for uv in std::iter::once(a).chain(b) {
                                    if uv_seen == 0 && mesh.uvs.len() == v {
                                        mesh.uvs.push(uv);
                                    } else if uv_seen == 1 && mesh.uv1.len() == v {
                                        mesh.uv1.push(uv);
                                    } else if uv_seen == 2 && mesh.uv2.len() == v {
                                        mesh.uv2.push(uv);
                                    }
                                    uv_seen += 1;
                                }
                            }
                        }
                        (3, ty) if mesh.normals.len() == v => {
                            if let Some((n, w)) = decode4(&br, o, ty, true)? {
                                mesh.normals.push(normalize3([n[0], n[1], n[2]]));
                                mesh.normal_w.push(w);
                            }
                        }
                        (6, ty) if mesh.tangents.len() == v => {
                            if let Some((t, _)) = decode4(&br, o, ty, true)? {
                                mesh.tangents.push(t);
                            }
                        }
                        (10, ty) if mesh.colors.len() == v => {
                            if let Some((c, _)) = decode4(&br, o, ty, false)? {
                                mesh.colors.push(c.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8));
                            }
                        }
                        (1, ty) if mesh.bone_weights.len() == v => {
                            if let Some((w, _)) = decode4(&br, o, ty, false)? {
                                mesh.bone_weights.push(w);
                            }
                        }
                        (2, 0x10 | 0x11 | 0x13 | 0x2f) if mesh.bone_ids.len() == v => {
                            mesh.bone_ids.push([br.u8(o)?, br.u8(o + 1)?, br.u8(o + 2)?, br.u8(o + 3)?]);
                        }
                        (2, 0x18) if mesh.bone_ids.len() == v => {
                            mesh.bone_ids.push([0, 2, 4, 6].map(|k| br.u16(o + k).map_or(0, |x| x.min(255) as u8)));
                        }
                        _ => {}
                    }
                }
            }
        }
        // Optional attributes must cover every vertex or be dropped.
        let nv = mesh.positions.len();
        if mesh.uvs.len() != nv {
            mesh.uvs.resize(nv, [0.0; 2]);
        }
        if mesh.uv1.len() != nv {
            mesh.uv1.clear();
        }
        if mesh.uv2.len() != nv {
            mesh.uv2.clear();
        }
        if mesh.normals.len() != nv {
            mesh.normals.clear();
            mesh.normal_w.clear();
        }
        if mesh.tangents.len() != nv {
            mesh.tangents.clear();
        }
        if mesh.colors.len() != nv {
            mesh.colors.clear();
        }
        // Rigid multi-bone meshes (double doors, gates) carry bone indices without weights.
        if mesh.bone_ids.len() != nv {
            mesh.bone_ids.clear();
        }
        if mesh.bone_weights.len() != nv {
            mesh.bone_weights.clear();
        }
        // Main face set plus LOD variants; motion-blur sets are skipped.
        let mut lods: [Option<Vec<u32>>; 3] = [None, None, None];
        for k in 0..fs_cnt {
            let fsi = r.u32(fs_idx_off + k * 4)? as usize;
            if fsi >= faceset_count {
                return fmt_err("face set index out of range");
            }
            let q = fs_off + fsi * fs_stride;
            let (flags, strip, cull) = (r.u32(q)?, r.u8(q + 4)? != 0, r.u8(q + 5)? != 0);
            if flags & FACESET_MOTION_BLUR != 0 {
                continue;
            }
            let level = if flags & FACESET_LOD2 != 0 {
                2
            } else if flags & FACESET_LOD1 != 0 {
                1
            } else {
                0
            };
            if lods[level].is_some() {
                continue;
            }
            let (cnt, off) = (r.u32(q + 8)? as usize, r.u32(q + 12)? as usize);
            let raw = r.slice(data_off + off, cnt * index_size)?;
            let ir = Rd::new(raw, r.be);
            let mut idx = Vec::with_capacity(cnt);
            for n in 0..cnt {
                idx.push(if index_size == 4 { ir.u32(n * 4)? } else { ir.u16(n * 2)? as u32 });
            }
            let restart = if index_size == 4 { u32::MAX } else { 0xffff };
            let tris = if strip { strip_to_list(&idx, restart) } else { idx.into_iter().take(cnt / 3 * 3).collect() };
            if tris.iter().any(|&i| i as usize >= nv) {
                if level == 0 {
                    return fmt_err("mesh index out of range");
                }
                crate::logln!("FLVER LOD{level} face set has out-of-range indices; ignored");
                continue;
            }
            if level == 0 {
                mesh.cull_backfaces = cull;
            }
            lods[level] = Some(tris);
        }
        let [l0, l1, l2] = lods;
        // Models with only LOD sets (rare) use the most detailed one as the base.
        let (base, l1, l2) = match (l0, l1, l2) {
            (Some(a), b, c) => (a, b, c),
            (None, Some(b), c) => (b, None, c),
            (None, None, c) => (c.unwrap_or_default(), None, None),
        };
        mesh.indices = base;
        if let Some(l1) = l1 {
            mesh.lods.push(l1);
        }
        if let Some(l2) = l2 {
            if mesh.lods.is_empty() {
                mesh.lods.push(mesh.indices.clone());
            }
            mesh.lods.push(l2);
        }
        meshes.push(mesh);
    }
    Ok(Model { materials, meshes, bones, dummies })
}

fn vb_valid(r: &Rd, vb_off: usize, n: usize, data_off: usize, len: usize) -> bool {
    (0..n).all(|i| {
        let q = vb_off + i * 0x20;
        match (r.u32(q + 8), r.u32(q + 12), r.u32(q + 0x18), r.u32(q + 0x1c)) {
            (Ok(s), Ok(c), Ok(bl), Ok(bo)) => s as u64 * c as u64 == bl as u64 && data_off + bo as usize + bl as usize <= len,
            _ => false,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_header() {
        let mut v = vec![0u8; 0x80];
        v[0..6].copy_from_slice(b"FLVER\0");
        v[6] = b'L';
        v[8..12].copy_from_slice(&0x2000Cu32.to_le_bytes());
        v[0x0c..0x10].copy_from_slice(&0x70u32.to_le_bytes());
        v[0x20..0x24].copy_from_slice(&3u32.to_le_bytes());
        v[0x28..0x2c].copy_from_slice(&(-1.5f32).to_le_bytes());
        let h = parse_header(&v).unwrap();
        assert_eq!((h.version, h.mesh_count, h.bbox_min[0]), (0x2000C, 3, -1.5));
    }

    #[test]
    fn rejects() {
        assert!(parse_header(b"FLVER").is_err());
        assert!(parse_header(&[0u8; 0x80]).is_err());
    }

    #[test]
    fn strips_become_triangles() {
        assert_eq!(strip_to_list(&[0, 1, 2, 3], 0xffff), vec![0, 1, 2, 2, 1, 3]);
        assert_eq!(strip_to_list(&[0, 1, 2, 0xffff, 5, 6, 7], 0xffff), vec![0, 1, 2, 5, 6, 7]);
        assert_eq!(strip_to_list(&[0, 0, 1, 2], 0xffff), vec![1, 0, 2]);
    }

    #[test]
    fn attribute_decoders() {
        let d = [254u8, 127, 0, 5, 0xff, 0x7f, 0x01, 0x80];
        let br = Rd::new(&d, false);
        let (n, w) = decode4(&br, 0, 0x13, true).unwrap().unwrap();
        assert!((n[0] - 1.0).abs() < 1e-6 && n[1] == 0.0 && (n[2] + 1.0).abs() < 1e-6);
        assert_eq!(w, 5);
        let (c, _) = decode4(&br, 0, 0x10, false).unwrap().unwrap();
        assert!((c[1] - 127.0 / 255.0).abs() < 1e-6);
        let (s, _) = decode4(&br, 0, 0x1a, true).unwrap().unwrap();
        assert!((s[2] - 1.0).abs() < 1e-3, "{s:?}");
        assert!(decode4(&br, 0, 0x99, true).unwrap().is_none());
    }

    #[test]
    fn bone_hierarchy() {
        let root = Bone { translation: [1.0, 0.0, 0.0], scale: [1.0; 3], parent: -1, ..Default::default() };
        let child = Bone {
            translation: [0.0, 2.0, 0.0],
            rotation: [0.0, std::f32::consts::FRAC_PI_2, 0.0],
            scale: [1.0; 3],
            parent: 0,
            ..Default::default()
        };
        let m = Model { bones: vec![root, child], ..Default::default() };
        let w = m.bone_world();
        let p = affine_point(&w[1], [1.0, 0.0, 0.0]);
        assert!((p[0] - 1.0).abs() < 1e-5 && (p[1] - 2.0).abs() < 1e-5 && (p[2] + 1.0).abs() < 1e-5, "{p:?}");
    }

    #[test]
    fn rigid_vertex_bone_selection() {
        let m = Model { bones: vec![Bone::default(); 3], ..Default::default() };
        let mesh = Mesh { default_bone: 1, bone_indices: vec![0, 2], normal_w: vec![1, 0, 9], ..Default::default() };
        assert_eq!(m.vertex_bone(&mesh, 0), Some(2));
        assert_eq!(m.vertex_bone(&mesh, 1), Some(0));
        assert_eq!(m.vertex_bone(&mesh, 2), Some(1));
        // Double door (o8541): normal W 127 everywhere, the leaf comes from the bone index.
        let door = Mesh { default_bone: 1, bone_indices: vec![1, 2], normal_w: vec![127, 127], bone_ids: vec![[0, 0, 0, 0], [1, 0, 0, 0]], ..Default::default() };
        assert_eq!((m.vertex_bone(&door, 0), m.vertex_bone(&door, 1)), (Some(1), Some(2)));
        let skinned = Mesh { dynamic: true, ..mesh };
        assert_eq!(m.vertex_bone(&skinned, 0), None);
    }

    #[test]
    fn diffuse_stem_extraction() {
        let m = Material {
            textures: vec![("g_Bumpmap".into(), "x\\a_n.tga".into()), ("g_Diffuse".into(), "N:\\FRPG\\Tex\\M10_Wall_D.tga".into())],
            ..Default::default()
        };
        assert_eq!(m.diffuse_stem().as_deref(), Some("m10_wall_d"));
    }
}
