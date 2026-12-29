//! Characters: skinned FLVER parts bound to a Havok skeleton, a lazily-decoded animation
//! library with TAE event tracks, and player equipment assembled from GameParam.
//!
//! GPU skinning works on palettes of at most [`MAX_PALETTE`] bones (3 vec4 rows each, which
//! fits the GLES2 minimum of 128 vertex uniform vectors), so meshes are split per palette.
use std::collections::HashMap;

use crate::anim::{self, Binding, Clip};
use crate::flver::{self, Affine};
use crate::hkx::{self, Qs, Skeleton};
use crate::material::{Library, MatInfo};
use crate::{bnd3, dcx, dds, tae, tpf, vfs::Vfs, Result};

/// 36 bones * 3 rows = 108 vec4 plus the shader's other uniforms stays under 128.
pub const MAX_PALETTE: usize = 36;
const MAX_VERTS: usize = 65000;

/// Skinned GPU vertex: 28 bytes.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SkinVertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub nrm: [i8; 4],
    /// Palette-local bone indices.
    pub bi: [u8; 4],
    /// Weights in 0..255 (sum 255).
    pub bw: [u8; 4],
}

pub const SKIN_VERT_BYTES: usize = std::mem::size_of::<SkinVertex>();

#[derive(Debug, Clone, Default)]
pub struct SkinBatch {
    pub material: usize,
    /// Character-wide skin slots referenced by the palette-local vertex indices.
    pub palette: Vec<u16>,
    pub verts: Vec<SkinVertex>,
    pub indices: Vec<u16>,
}

#[derive(Debug, Clone)]
pub struct CharMaterial {
    pub name: String,
    pub info: MatInfo,
    pub diffuse: Option<usize>,
    pub two_sided: bool,
    /// Diffuse is generated at runtime by FaceGen in the original game (skin, face, hair);
    /// rendered with a flat skin tone.
    pub skin: bool,
    /// Colour multiplied with the diffuse texture (FaceGen hair/eye/skin colours).
    pub tint: [f32; 3],
    /// What FaceGen colours (set by [`Character::apply_facegen`]); hollowing recolours these.
    pub face: FaceTint,
    /// The human-form tint ([`Character::set_hollow`] goes back to it).
    pub human_tint: [f32; 3],
    /// The texture this FaceGen material wears in hollow form ([`HollowSkin`]).
    pub hollow: Option<usize>,
    /// Display-mask bit (FLVER material named `#NN#...`): drawn only while the character's mask
    /// has it (NpcParam modelDispMask, EMEVD ChangeCharacterDispMask; for the hero and human
    /// NPCs what their armour leaves shown, [`armour_hidden`]). The gargoyle's and the drake's
    /// tails are `#00#`; c0000 parts use 00..46.
    pub mask: Option<u8>,
}

/// A FLVER material's display-mask bit: its name starts `#NN#`.
pub fn disp_mask_bit(material: &str) -> Option<u8> {
    let rest = material.strip_prefix('#')?;
    let (n, _) = rest.split_once('#')?;
    n.parse::<u8>().ok().filter(|&b| b < 64 && !n.is_empty() && n.len() <= 2)
}

/// The FaceGen-coloured materials of a player model.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum FaceTint {
    #[default]
    None,
    Skin,
    Eye,
    Hair,
}

/// Hollow form without the game's hollow textures ([`HollowSkin`]): dried grey-brown skin,
/// milky eyes. The hair is greyed either way.
pub const HOLLOW_SKIN: [f32; 3] = [0.40, 0.36, 0.30];
pub const HOLLOW_EYE: [f32; 3] = [0.78, 0.76, 0.70];

/// DS1's hollow form: the hero's own shape with a hollow's look, not just grey skin. The game draws the FaceGen skin with its hollow ("M", mummy)
/// textures, laid out like the human ones:
/// - the body and the back of the head: `BD_M_body_M`, in `/parts/common_body_M.tpf` (the
///   human skin is `common_body.tpf`);
/// - the face: `face_m.bmp` in FaceGen's GameData, beside the human `face.bmp`, on the face
///   mesh's first UVs;
/// - the eyes: `FG_eye_M` in `facegen.tpf`, near black.
#[derive(Debug, Clone)]
pub struct HollowSkin {
    pub body: dds::Image,
    pub face: dds::Image,
    pub eye: dds::Image,
}

impl HollowSkin {
    pub fn load(vfs: &Vfs) -> Result<HollowSkin> {
        let tex = |d: &[u8], name: &str| -> Result<dds::Image> {
            let t = tpf::parse(d)?;
            let t = t.iter().find(|t| t.name.eq_ignore_ascii_case(name)).ok_or_else(|| crate::Error::Format(format!("no {name}")))?;
            dds::decode(&t.dds)
        };
        let body = tex(&dcx::maybe_decompress(vfs.read("/parts/common_body_M.tpf")?)?, "BD_M_body_M")?;
        let fg = read_bnd(vfs, "/facegen/FaceGen.fgbnd")?;
        let file = |stem: &str| fg.iter().find(|f| f.name.to_lowercase().ends_with(stem)).map(|f| f.data.as_slice()).ok_or_else(|| crate::Error::Format(format!("FaceGen.fgbnd: no {stem}")));
        let face = bmp24(file("\\face_m.bmp")?).ok_or_else(|| crate::Error::Format("face_m.bmp: not a 24-bit BMP".into()))?;
        let eye = tex(file("facegen.tpf")?, "FG_eye_M")?;
        Ok(HollowSkin { body, face, eye })
    }

    /// Loaded once ([`HollowSkin::load`]); None without the game's files.
    pub fn shared(vfs: &Vfs) -> Option<&'static HollowSkin> {
        static SKIN: std::sync::OnceLock<Option<HollowSkin>> = std::sync::OnceLock::new();
        SKIN.get_or_init(|| HollowSkin::load(vfs).map_err(|e| crate::logln!("hollow skin: {e}")).ok()).as_ref()
    }
}

/// An uncompressed 24-bit BMP (FaceGen's face textures), as RGBA.
pub fn bmp24(d: &[u8]) -> Option<dds::Image> {
    let u32_at = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if d.get(0..2)? != b"BM" || d.get(28..30)? != [24, 0] || u32_at(30)? != 0 {
        return None;
    }
    let (off, w, h) = (u32_at(10)? as usize, u32_at(18)? as i32, u32_at(22)? as i32);
    let (w, rows) = (w.max(0) as usize, h.unsigned_abs() as usize);
    let stride = (w * 3).div_ceil(4) * 4;
    let mut rgba = Vec::with_capacity(w * rows * 4);
    for y in 0..rows {
        // Rows go bottom-up unless the height is negative.
        let row = if h > 0 { rows - 1 - y } else { y };
        let line = d.get(off + row * stride..off + row * stride + w * 3)?;
        for p in line.chunks(3) {
            rgba.extend_from_slice(&[p[2], p[1], p[0], 255]);
        }
    }
    Some(dds::Image { w, h: rows, rgba })
}

#[derive(Debug, Clone)]
pub struct Part {
    pub name: String,
    pub binding: Binding,
    /// Rigid attachment to a skeleton bone (weapons/shields) instead of per-bone skinning.
    pub attach: Option<usize>,
    pub first_slot: usize,
    pub dummies: Vec<flver::Dummy>,
}

/// Source data for one part before assembly.
pub struct PartSource {
    pub name: String,
    pub model: flver::Model,
    pub textures: Vec<tpf::Texture>,
    /// Skeleton bone name for rigid attachment.
    pub attach: Option<String>,
}

/// Vertex before palette splitting; `bones` are character-wide skin slots.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SrcVert {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub nrm: [f32; 3],
    pub bones: [u16; 4],
    pub w: [f32; 4],
}

fn quantize_weights(w: [f32; 4]) -> [u8; 4] {
    let sum: f32 = w.iter().map(|x| x.max(0.0)).sum();
    if sum <= 1e-6 {
        return [255, 0, 0, 0];
    }
    let mut q = w.map(|x| (x.max(0.0) / sum * 255.0).round() as i32);
    let total: i32 = q.iter().sum();
    let big = (0..4).max_by_key(|&i| q[i]).unwrap_or(0);
    q[big] += 255 - total;
    q.map(|x| x.clamp(0, 255) as u8)
}

/// Splits an indexed triangle list into batches whose bone palettes have at most
/// `max_palette` entries and at most 65000 vertices.
pub fn split_batches(material: usize, verts: &[SrcVert], tris: &[u32], max_palette: usize, out: &mut Vec<SkinBatch>) {
    struct Open {
        b: SkinBatch,
        vmap: HashMap<u32, u16>,
        pmap: HashMap<u16, u8>,
    }
    let new = || Open { b: SkinBatch { material, ..Default::default() }, vmap: HashMap::new(), pmap: HashMap::new() };
    let mut cur = new();
    fn used(v: &SrcVert) -> impl Iterator<Item = u16> + '_ {
        (0..4).filter(move |&k| v.w[k] > 0.0).map(move |k| v.bones[k])
    }
    for t in tris.chunks_exact(3) {
        if t.iter().any(|&i| i as usize >= verts.len()) {
            continue;
        }
        let mut need: Vec<u16> = t.iter().flat_map(|&i| used(&verts[i as usize])).filter(|b| !cur.pmap.contains_key(b)).collect();
        need.sort_unstable();
        need.dedup();
        if cur.pmap.len() + need.len() > max_palette || cur.b.verts.len() + 3 > MAX_VERTS {
            let done = std::mem::replace(&mut cur, new());
            if !done.b.indices.is_empty() {
                out.push(done.b);
            }
        }
        for &i in t {
            let idx = match cur.vmap.get(&i) {
                Some(&x) => x,
                None => {
                    let v = &verts[i as usize];
                    let mut bi = [0u8; 4];
                    for k in 0..4 {
                        if v.w[k] > 0.0 {
                            let n = cur.pmap.len();
                            bi[k] = *cur.pmap.entry(v.bones[k]).or_insert_with(|| {
                                cur.b.palette.push(v.bones[k]);
                                n as u8
                            });
                        }
                    }
                    cur.b.verts.push(SkinVertex { pos: v.pos, uv: v.uv, nrm: crate::map::pack_unit(v.nrm, 0.0), bi, bw: quantize_weights(v.w) });
                    let x = (cur.b.verts.len() - 1) as u16;
                    cur.vmap.insert(i, x);
                    x
                }
            };
            cur.b.indices.push(idx);
        }
    }
    if !cur.b.indices.is_empty() {
        out.push(cur.b);
    }
}

/// Decodes HKX clips on first use; keeps the raw packfiles of the loaded archives.
#[derive(Debug, Default)]
pub struct AnimLib {
    raw: HashMap<String, Vec<u8>>,
    pub clips: Vec<Clip>,
    pub clip_names: Vec<String>,
    index: HashMap<String, Option<usize>>,
    /// TAE files by lowercase stem (e.g. "a00", "c2250").
    pub taes: HashMap<String, tae::Tae>,
    /// Player archives already added (`a00_lo`, `a4x`, ...).
    archives: std::collections::HashSet<String>,
}

fn stem(name: &str) -> String {
    let base = name.rsplit(['\\', '/']).next().unwrap_or(name);
    base.split('.').next().unwrap_or(base).to_lowercase()
}

impl AnimLib {
    /// Adds the animation and TAE files of an anibnd. Returns the skeleton file if present.
    pub fn add_bnd(&mut self, files: Vec<bnd3::File>) -> Option<Vec<u8>> {
        // Names looked up before this archive came in may be in it now.
        self.index.retain(|_, r| r.is_some());
        let mut skeleton = None;
        for f in files {
            let lower = f.name.to_lowercase();
            let s = stem(&f.name);
            if lower.ends_with(".hkx") {
                // "skelton": the Undead Burg's levers and portcullis (o1200, o1201) and o9000.
                if s == "skeleton" || s == "skelton" {
                    skeleton = Some(f.data);
                } else {
                    self.raw.insert(s, f.data);
                }
            } else if lower.ends_with(".tae") {
                match tae::parse(&f.data) {
                    Ok(t) => {
                        self.taes.insert(s, t);
                    }
                    Err(e) => crate::logln!("{}: {e}", f.name),
                }
            }
        }
        skeleton
    }

    pub fn len(&self) -> usize {
        self.raw.len()
    }

    pub fn is_empty(&self) -> bool {
        self.raw.is_empty()
    }

    pub fn has(&self, name: &str) -> bool {
        self.raw.contains_key(name)
    }

    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.raw.keys()
    }

    /// Clip index for a name like "a00_0000", decoding it on first use. A name the TAE marks
    /// as borrowing another animation resolves to that clip (its `clip_names` entry is the
    /// borrowed name, so its events come along).
    pub fn get(&mut self, name: &str) -> Option<usize> {
        self.get_hops(name, 4)
    }

    fn get_hops(&mut self, name: &str, hops: u32) -> Option<usize> {
        if let Some(&r) = self.index.get(name) {
            return r;
        }
        let r = match self.raw.get(name) {
            Some(d) => match Clip::parse_hkx(d) {
                Ok(c) => {
                    self.clips.push(c);
                    self.clip_names.push(name.to_string());
                    Some(self.clips.len() - 1)
                }
                Err(e) => {
                    crate::logln!("animation {name}: {e}");
                    None
                }
            },
            None => self.reference(name).filter(|_| hops > 0).and_then(|to| self.get_hops(&to, hops - 1)),
        };
        self.index.insert(name.to_string(), r);
        r
    }

    /// The animation a TAE entry borrows ("a28_3400" -> "a23_3400"), if it is a reference.
    pub fn reference(&self, name: &str) -> Option<String> {
        let (group, id) = name.split_once('_')?;
        let id: u32 = id.parse().ok()?;
        let g: u32 = group.trim_start_matches('a').parse().ok()?;
        let t = self.taes.get(group)?;
        let to = t.references.get(&id).or_else(|| t.references.get(&(g * 10000 + id)))?;
        Some(format!("a{:02}_{:04}", to / 10000, to % 10000))
    }

    /// Adds an already decoded clip under `name` (synthetic clips, tests).
    pub fn insert(&mut self, name: &str, clip: Clip) -> usize {
        self.clips.push(clip);
        self.clip_names.push(name.to_string());
        self.index.insert(name.to_string(), Some(self.clips.len() - 1));
        self.clips.len() - 1
    }

    /// First existing clip `aGG_IIII` among `groups`.
    pub fn find(&mut self, groups: &[u32], id: u32) -> Option<usize> {
        groups.iter().find_map(|g| self.get(&format!("a{g:02}_{id:04}")))
    }

    /// TAE events for a clip name "aGG_IIII": looks in "aGG", then any TAE with that id.
    pub fn events(&self, name: &str) -> Option<&tae::Animation> {
        let mut name = name.to_string();
        for _ in 0..4 {
            match self.reference(&name) {
                Some(to) => name = to,
                None => break,
            }
        }
        let (group, id) = name.split_once('_')?;
        let id: u32 = id.parse().ok()?;
        let g: u32 = group.trim_start_matches('a').parse().ok()?;
        let full = g * 10000 + id;
        if let Some(t) = self.taes.get(group) {
            if let Some(a) = t.animation(id).or_else(|| t.animation(full)) {
                return Some(a);
            }
        }
        self.taes.values().find_map(|t| t.animation(full).or_else(|| t.animation(id)))
    }
}

/// An assembled, renderable, animatable character.
#[derive(Debug, Default)]
pub struct Character {
    pub name: String,
    pub skeleton: Skeleton,
    pub parts: Vec<Part>,
    /// Total skin slots (sum of part bone counts).
    pub slots: usize,
    pub batches: Vec<SkinBatch>,
    pub materials: Vec<CharMaterial>,
    pub textures: Vec<dds::Image>,
    pub texture_names: Vec<String>,
    pub missing_textures: Vec<String>,
    pub anims: AnimLib,
    /// Bind-pose bounds.
    pub bounds: ([f32; 3], [f32; 3]),
    /// Two-handing: the left-hand weapon (shield) hangs on the back ([`BACK_CASE`]) instead
    /// of the L_Weapon bone, as DS1 slings it.
    pub left_on_back: std::cell::Cell<bool>,
    /// Hollow form ([`Character::set_hollow`]): FaceGen materials draw their `hollow` texture.
    pub hollow: bool,
    /// Its tail can be cut: `#00#` meshes skinned to its Tail bones (the Bell Gargoyle, the
    /// drakes, the Gaping Dragon, the Sanctuary Guardian; not a hydra's necks or a stagger point).
    pub cuttable_tail: bool,
}

/// Is `mesh` skinned mostly to bones named `Tail..`?
fn tail_skinned(m: &flver::Model, mesh: &flver::Mesh) -> bool {
    let (mut tail, mut all) = (0, 0);
    for (ids, w) in mesh.bone_ids.iter().zip(&mesh.bone_weights) {
        for k in 0..4 {
            if w[k] > 0.3 {
                all += 1;
                let b = if mesh.bone_indices.is_empty() { ids[k] as i32 } else { mesh.bone_indices.get(ids[k] as usize).copied().unwrap_or(-1) };
                tail += usize::from(m.bones.get(b as usize).is_some_and(|b| b.name.starts_with("Tail")));
            }
        }
    }
    all > 0 && tail * 2 > all
}

/// The player's back weapon case bone (the shield's place while two-handing).
pub const BACK_CASE: &str = "B_Wepon_Case";

pub fn read_bnd(vfs: &Vfs, path: &str) -> Result<Vec<bnd3::File>> {
    let raw = vfs.read(path).or_else(|_| vfs.read(path.trim_end_matches(".dcx")))?;
    bnd3::parse(&dcx::maybe_decompress(raw)?)
}

pub fn parse_skeleton(d: &[u8]) -> Result<Skeleton> {
    let h = hkx::parse(d)?;
    let o = h.objects(d)?;
    let at = *o.find("hkaSkeleton").first().ok_or_else(|| crate::Error::Format("no hkaSkeleton".into()))?;
    hkx::read_skeleton(&o, at)
}

/// Textures from a chrbnd: embedded TPFs, or a chrtpfbhd header with /chr/<id>.chrtpfbdt.
fn chr_textures(vfs: &Vfs, id: &str, files: &[bnd3::File]) -> Vec<tpf::Texture> {
    let mut out = Vec::new();
    let add_tpf = |d: &[u8], out: &mut Vec<tpf::Texture>| match tpf::parse(d) {
        Ok(t) => out.extend(t),
        Err(e) => crate::logln!("{id} tpf: {e}"),
    };
    for f in files {
        let lower = f.name.to_lowercase();
        if lower.ends_with(".tpf") {
            add_tpf(&f.data, &mut out);
        } else if lower.ends_with(".chrtpfbhd") {
            let Ok(bdt) = vfs.read(&format!("/chr/{id}.chrtpfbdt")) else {
                crate::logln!("{id}: chrtpfbdt missing");
                continue;
            };
            match bnd3::parse_split(&f.data, &bdt) {
                Ok(inner) => {
                    for t in inner {
                        let l = t.name.to_lowercase();
                        if l.ends_with(".tpf") || l.ends_with(".tpf.dcx") {
                            match dcx::maybe_decompress(t.data) {
                                Ok(d) => add_tpf(&d, &mut out),
                                Err(e) => crate::logln!("{id} {}: {e}", t.name),
                            }
                        } else if l.ends_with(".dds") {
                            out.push(tpf::Texture { name: stem(&t.name), format: 0, mipmaps: 0, dds: t.data });
                        }
                    }
                }
                Err(e) => crate::logln!("{id} chrtpfbdt: {e}"),
            }
        }
    }
    out
}

/// Loads a partsbnd: the FLVER named like the part (else the first) plus its textures.
pub fn load_part(vfs: &Vfs, part: &str, attach: Option<&str>) -> Result<PartSource> {
    let files = read_bnd(vfs, &format!("/parts/{part}.partsbnd.dcx"))?;
    let mut model = None;
    let mut textures = Vec::new();
    let want = part.to_lowercase();
    for f in &files {
        let lower = f.name.to_lowercase();
        if lower.ends_with(".flver") && (model.is_none() || stem(&f.name) == want) {
            if let Ok(m) = flver::parse(&f.data) {
                let exact = stem(&f.name) == want;
                if model.is_none() || exact {
                    model = Some(m);
                }
            }
        } else if lower.ends_with(".tpf") {
            if let Ok(t) = tpf::parse(&f.data) {
                textures.extend(t);
            }
        }
    }
    let model = model.ok_or_else(|| crate::Error::Format(format!("{part}: no FLVER")))?;
    Ok(PartSource { name: part.to_string(), model, textures, attach: attach.map(str::to_string) })
}

impl Character {
    /// Builds GPU batches, bindings and materials from part sources.
    pub fn assemble(name: &str, skeleton: Skeleton, sources: Vec<PartSource>, lib: &Library, max_tex: usize) -> Character {
        let mut c = Character { name: name.to_string(), skeleton, ..Default::default() };
        let mut decoded: HashMap<String, dds::Image> = HashMap::new();
        let wanted: std::collections::HashSet<String> = sources.iter().flat_map(|s| s.model.materials.iter().filter_map(|m| m.diffuse_stem())).collect();
        for s in &sources {
            for t in &s.textures {
                let key = t.name.to_lowercase();
                if decoded.contains_key(&key) || !wanted.contains(&key) {
                    continue;
                }
                match dds::decode(&t.dds) {
                    Ok(img) => {
                        decoded.insert(key, dds::downscale(img, max_tex));
                    }
                    Err(e) => crate::logln!("{name}: texture {} undecodable: {e}", t.name),
                }
            }
        }
        let mut tex_index: HashMap<String, usize> = HashMap::new();
        let mut mat_index: HashMap<(String, Option<usize>, bool, bool, Option<u8>), usize> = HashMap::new();
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for s in sources {
            let m = &s.model;
            let binding = Binding::new(m, &c.skeleton);
            let attach = s.attach.as_deref().and_then(|b| {
                let r = c.skeleton.bone(b);
                if r.is_none() {
                    crate::logln!("{name}: attach bone {b} not in skeleton");
                }
                r
            });
            if attach.is_none() && binding.mapped() == 0 && !m.meshes.is_empty() {
                crate::logln!("{name}: part {} shares no bones with the skeleton (static)", s.name);
            }
            let first = c.slots;
            c.slots += m.bones.len().max(1);
            for mesh in &m.meshes {
                if mesh.indices.is_empty() || mesh.positions.is_empty() {
                    continue;
                }
                let Some(fm) = m.materials.get(mesh.material) else { continue };
                let stem_d = fm.diffuse_stem();
                let diffuse = stem_d.clone().and_then(|st| {
                    if let Some(&i) = tex_index.get(&st) {
                        return Some(i);
                    }
                    let img = decoded.get(&st)?;
                    c.textures.push(img.clone());
                    c.texture_names.push(st.clone());
                    tex_index.insert(st, c.textures.len() - 1);
                    Some(c.textures.len() - 1)
                });
                let skin = diffuse.is_none() && stem_d.as_deref().is_some_and(|x| ["body", "face", "hair", "skin", "eye"].iter().any(|k| x.contains(k)));
                if diffuse.is_none() && !skin {
                    if let Some(st) = stem_d {
                        if !c.missing_textures.contains(&st) {
                            c.missing_textures.push(st);
                        }
                    }
                }
                let mask = disp_mask_bit(&fm.name);
                if mask == Some(0) && !c.cuttable_tail {
                    c.cuttable_tail = tail_skinned(m, mesh);
                }
                let key = (fm.mtd.to_lowercase(), diffuse, !mesh.cull_backfaces, skin, mask);
                let mi = *mat_index.entry(key).or_insert_with(|| {
                    c.materials.push(CharMaterial {
                        name: fm.mtd.rsplit(['\\', '/']).next().unwrap_or(&fm.mtd).to_string(),
                        info: lib.info(&fm.mtd),
                        diffuse,
                        two_sided: !mesh.cull_backfaces,
                        skin,
                        tint: if skin { SKIN_TONE.map(|c| c as f32 / 255.0) } else { [1.0; 3] },
                        face: FaceTint::None,
                        human_tint: [1.0; 3],
                        hollow: None,
                        mask,
                    });
                    c.materials.len() - 1
                });
                let nb = m.bones.len();
                let slot = |b: usize| (first + b.min(nb.saturating_sub(1))) as u16;
                let mut verts = Vec::with_capacity(mesh.positions.len());
                for (i, p) in mesh.positions.iter().enumerate() {
                    let n = mesh.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]);
                    let uv = mesh.uvs.get(i).copied().unwrap_or([0.0, 0.0]);
                    let skinned = mesh.dynamic && !mesh.bone_weights.is_empty() && !mesh.bone_ids.is_empty() && attach.is_none();
                    let v = if skinned {
                        let ids = mesh.bone_ids[i];
                        let bone = |k: usize| {
                            let s = ids[k] as usize;
                            let g = if mesh.bone_indices.is_empty() { s as i32 } else { mesh.bone_indices.get(s).copied().unwrap_or(0) };
                            slot(g.max(0) as usize)
                        };
                        SrcVert { pos: *p, uv, nrm: n, bones: [bone(0), bone(1), bone(2), bone(3)], w: mesh.bone_weights[i] }
                    } else if mesh.dynamic {
                        // Model-space vertices without weights (or rigidly attached parts).
                        let b = if mesh.default_bone >= 0 { mesh.default_bone as usize } else { 0 };
                        SrcVert { pos: *p, uv, nrm: n, bones: [slot(b), 0, 0, 0], w: [1.0, 0.0, 0.0, 0.0] }
                    } else {
                        // Rigid vertices are bone-local: bake into bind space.
                        let b = m.vertex_bone(mesh, i).unwrap_or(0);
                        let bw = binding.bind_world.get(b).copied().unwrap_or(flver::IDENTITY);
                        SrcVert { pos: flver::affine_point(&bw, *p), uv, nrm: flver::affine_dir(&bw, n), bones: [slot(b), 0, 0, 0], w: [1.0, 0.0, 0.0, 0.0] }
                    };
                    for k in 0..3 {
                        lo[k] = lo[k].min(v.pos[k]);
                        hi[k] = hi[k].max(v.pos[k]);
                    }
                    verts.push(v);
                }
                split_batches(mi, &verts, &mesh.indices, MAX_PALETTE, &mut c.batches);
            }
            c.parts.push(Part { name: s.name, binding, attach, first_slot: first, dummies: m.dummies.clone() });
        }
        c.bounds = if lo[0] <= hi[0] { (lo, hi) } else { ([0.0; 3], [0.0; 3]) };
        if !c.missing_textures.is_empty() {
            crate::logln!("{name}: {} textures missing, e.g. {:?}", c.missing_textures.len(), &c.missing_textures[..c.missing_textures.len().min(6)]);
        }
        c
    }

    /// Loads an NPC/enemy "cXXXX": chrbnd model + textures, anibnd skeleton, clips and TAE.
    pub fn load_chr(vfs: &Vfs, id: &str, lib: &Library, max_tex: usize) -> Result<Character> {
        let files = read_bnd(vfs, &format!("/chr/{id}.chrbnd.dcx"))?;
        let flv = files.iter().find(|f| f.name.to_lowercase().ends_with(".flver")).ok_or_else(|| crate::Error::Format(format!("{id}: no FLVER")))?;
        let model = flver::parse(&flv.data)?;
        let mut textures = chr_textures(vfs, id, &files);
        // Shared textures named after another character ("c2799_...") live in that chrbnd.
        let mut others: Vec<String> = model.materials.iter().filter_map(|m| m.diffuse_stem()).filter_map(|s| s.get(..5).map(str::to_string)).filter(|p| p.starts_with('c') && p[1..].bytes().all(|b| b.is_ascii_digit()) && p != id).collect();
        others.sort();
        others.dedup();
        for o in others {
            match read_bnd(vfs, &format!("/chr/{o}.chrbnd.dcx")) {
                Ok(f) => textures.extend(chr_textures(vfs, &o, &f)),
                Err(e) => crate::logln!("{id}: texture source {o}: {e}"),
            }
        }
        let mut anims = AnimLib::default();
        let skeleton = match read_bnd(vfs, &format!("/chr/{id}.anibnd.dcx")) {
            Ok(f) => anims.add_bnd(f).and_then(|d| parse_skeleton(&d).map_err(|e| crate::logln!("{id}: skeleton: {e}")).ok()),
            Err(e) => {
                crate::logln!("{id}: anibnd unreadable: {e}");
                None
            }
        };
        let skeleton = skeleton.unwrap_or_else(|| skeleton_from_flver(&model));
        let mut c = Character::assemble(id, skeleton, vec![PartSource { name: id.to_string(), model, textures, attach: None }], lib, max_tex);
        c.anims = anims;
        crate::logln!(
            "chr {id}: {} bones, {} batches, {} textures, {} clips, {} taes",
            c.skeleton.bones.len(),
            c.batches.len(),
            c.textures.len(),
            c.anims.len(),
            c.anims.taes.len()
        );
        Ok(c)
    }

    /// Loads the player (c0000) wearing `loadout`.
    pub fn load_player(vfs: &Vfs, loadout: &Loadout, lib: &Library, max_tex: usize) -> Result<Character> {
        let mut anims = AnimLib::default();
        let sk = anims.add_bnd(read_bnd(vfs, "/chr/c0000.anibnd.dcx")?).ok_or_else(|| crate::Error::Format("c0000.anibnd: no Skeleton.hkx".into()))?;
        let skeleton = parse_skeleton(&sk)?;
        add_player_archives(vfs, &mut anims, loadout);
        let mut c = Character::assemble("c0000", skeleton, player_sources(vfs, loadout), lib, max_tex);
        c.anims = anims;
        c.apply_facegen(loadout);
        if let Some(h) = HollowSkin::shared(vfs) {
            c.add_hollow_skin(h, max_tex);
        }
        crate::logln!(
            "player: {} parts {:?}, {} batches, {} textures, {} clips available",
            c.parts.len(),
            c.parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            c.batches.len(),
            c.textures.len(),
            c.anims.len()
        );
        Ok(c)
    }

    /// Rebuilds a player character's meshes for a new loadout (an equipment change): armour
    /// and weapons are reassembled on the same skeleton, the animations are kept (clip
    /// indices stay valid) and the new weapons' motion group archives are added.
    pub fn reequip(&mut self, vfs: &Vfs, loadout: &Loadout, lib: &Library, max_tex: usize) {
        add_player_archives(vfs, &mut self.anims, loadout);
        let mut c = Character::assemble(&self.name, self.skeleton.clone(), player_sources(vfs, loadout), lib, max_tex);
        c.anims = std::mem::take(&mut self.anims);
        c.apply_facegen(loadout);
        if let Some(h) = HollowSkin::shared(vfs) {
            c.add_hollow_skin(h, max_tex);
        }
        *self = c;
    }

    /// FaceGen colours: eyes, generated skin (rendered untextured) and hair textures.
    pub fn apply_facegen(&mut self, lo: &Loadout) {
        let f = |c: [u8; 3]| c.map(|x| x as f32 / 255.0);
        for m in &mut self.materials {
            let tex = m.diffuse.and_then(|i| self.texture_names.get(i)).map(|s| s.to_lowercase()).unwrap_or_default();
            if m.name.to_lowercase().contains("eye") {
                m.skin = true;
                m.tint = f(lo.eye_color);
                m.face = FaceTint::Eye;
            } else if m.skin {
                m.tint = f(lo.skin_color);
                m.face = FaceTint::Skin;
            } else if tex.starts_with("hr_") {
                // Hair textures are near-greyscale; FaceGen tints them with the hair colour (x2 to keep brightness).
                m.tint = f(lo.hair_color).map(|x| (x * 2.0).min(2.0));
                m.face = FaceTint::Hair;
            }
            m.human_tint = m.tint;
        }
    }

    /// Gives the FaceGen materials (after [`Character::apply_facegen`]) the game's hollow
    /// textures: the face mesh `face_m`, the eyes `FG_eye_M`, the body and the back of the head
    /// `BD_M_body_M`.
    pub fn add_hollow_skin(&mut self, h: &HollowSkin, max_tex: usize) {
        let mut index = [None; 3];
        for m in &mut self.materials {
            let mtd = m.name.to_lowercase();
            let which = match m.face {
                FaceTint::Eye => 2,
                // FaceGen's face mesh, and its eyes' cut-out layer (`M[D]_Alp`, an FG_eye texture).
                FaceTint::Skin if mtd.contains("facegen") => 1,
                FaceTint::Skin if mtd.starts_with("m[d]") => 2,
                FaceTint::Skin => 0,
                _ => continue,
            };
            m.hollow = Some(*index[which].get_or_insert_with(|| {
                let img = [&h.body, &h.face, &h.eye][which].clone();
                self.textures.push(dds::downscale(img, max_tex));
                self.texture_names.push(["BD_M_body_M", "face_m", "FG_eye_M"][which].to_string());
                self.textures.len() - 1
            }));
        }
    }

    /// Hollow or human form. Hollow: the FaceGen materials wear their hollow textures
    /// ([`HollowSkin`]; else [`HOLLOW_SKIN`] and [`HOLLOW_EYE`] tints) and the hair is greyed
    /// and darkened; human restores [`Character::apply_facegen`]'s colours.
    pub fn set_hollow(&mut self, hollow: bool) {
        self.hollow = hollow;
        for m in &mut self.materials {
            m.tint = match (hollow, m.face) {
                (false, _) | (true, FaceTint::None) => m.human_tint,
                (true, _) if m.hollow.is_some() => [1.0; 3],
                (true, FaceTint::Skin) => HOLLOW_SKIN,
                (true, FaceTint::Eye) => HOLLOW_EYE,
                (true, FaceTint::Hair) => {
                    let h = m.human_tint;
                    let l = (h[0] * 0.3 + h[1] * 0.59 + h[2] * 0.11) * 0.75;
                    [l, l * 0.97, l * 0.93]
                }
            };
        }
    }

    /// Skin matrices for every slot from a local pose.
    pub fn skin(&self, local: &[Qs]) -> Vec<Affine> {
        let world = anim::world_pose(&self.skeleton, local);
        let mut out = vec![flver::IDENTITY; self.slots];
        let bone = |n: &str| self.skeleton.bones.iter().position(|b| b == n);
        let back = if self.left_on_back.get() { bone("L_Weapon").zip(bone(BACK_CASE)) } else { None };
        for p in &self.parts {
            let on_back = back.filter(|&(hand, _)| p.attach == Some(hand));
            match on_back.map(|(_, case)| case).or(p.attach) {
                Some(b) => {
                    let mount = if on_back.is_some() { BACK_MOUNT } else { WEAPON_MOUNT };
                    let m = flver::affine_mul(&world.get(b).copied().unwrap_or(flver::IDENTITY), &mount);
                    let n = p.binding.map.len().max(1);
                    out[p.first_slot..p.first_slot + n].fill(m);
                }
                None => {
                    for (i, m) in p.binding.skin(&world).into_iter().enumerate() {
                        out[p.first_slot + i] = m;
                    }
                }
            }
        }
        out
    }

    /// Skeleton bones of its cuttable tail (`Tail1`, `Tail2`, ..., root first): where a tail
    /// part is hit. None without one ([`Character::cuttable_tail`]).
    pub fn tail_bones(&self) -> Vec<usize> {
        if !self.cuttable_tail {
            return Vec::new();
        }
        let mut t: Vec<(u32, usize)> = self.skeleton.bones.iter().enumerate().filter_map(|(i, b)| Some((b.strip_prefix("Tail")?.parse::<u32>().ok()?, i))).collect();
        t.sort();
        t.into_iter().map(|(_, i)| i).collect()
    }

    /// Model-space position of the first dummy with `reference_id` in any part, using `skin`.
    pub fn dummy(&self, reference_id: i16, skin: &[Affine]) -> Option<[f32; 3]> {
        self.parts.iter().find_map(|p| {
            let d = p.dummies.iter().find(|d| d.reference_id == reference_id)?;
            let b = d.attach_bone.max(0) as usize;
            let m = skin.get(p.first_slot + b.min(p.binding.map.len().saturating_sub(1)))?;
            Some(flver::affine_point(m, d.position))
        })
    }
}

/// The player's animation archives not yet in `anims`: the shared a00 sets, a1x (the held
/// block pose a12_0000 for guarding) and each weapon motion group's `aNx`.
fn add_player_archives(vfs: &Vfs, anims: &mut AnimLib, loadout: &Loadout) {
    let mut archives = vec!["a00_lo".to_string(), "a00_md".to_string(), "a00_hi".to_string(), "a1x".to_string()];
    for g in loadout.motion_groups.iter().chain(&loadout.left_motion_group).chain(&loadout.both_hand_group).chain(&loadout.both_hand_guard) {
        // Groups under 10 (a02, the two-handed guard pose) are in the a00 sets already.
        if *g >= 10 {
            archives.push(format!("a{}x", g / 10));
        }
        // Clips the group borrows from other groups (a28's backstab is a23's) live in theirs.
        for to in anims.taes.get(&format!("a{g:02}")).into_iter().flat_map(|t| t.references.values()) {
            archives.push(format!("a{}x", to / 10000 / 10));
        }
    }
    for a in archives {
        if !anims.archives.insert(a.clone()) {
            continue;
        }
        match read_bnd(vfs, &format!("/chr/c0000_{a}.anibnd.dcx")) {
            Ok(f) => {
                anims.add_bnd(f);
            }
            Err(e) => crate::logln!("c0000_{a}: {e}"),
        }
    }
}

/// The Estus Flask held while drinking. In DS1 an effect (FFX) spawns it; here it is a rigid
/// part on the right weapon bone that [`crate::actor::Hero::hide_parts`] shows mid-drink.
pub const FLASK_PART: &str = "s00993";
const SFX_COMMON: &str = "/sfx/FRPG_SfxBnd_CommonEffects.ffxbnd.dcx";

/// A model from the common effects archive as a rigid part on bone `attach`. The archive is
/// large (1600 files in one compressed block), so a model's files are kept for the session
/// after the first load.
pub fn load_sfx_part(vfs: &Vfs, model: &str, attach: &str) -> Result<PartSource> {
    type Files = Option<(Vec<u8>, Vec<Vec<u8>>)>;
    static CACHE: std::sync::Mutex<Option<HashMap<String, Files>>> = std::sync::Mutex::new(None);
    let cached = CACHE.lock().ok().and_then(|c| c.as_ref()?.get(model).cloned());
    let files = match cached {
        Some(f) => f,
        None => {
            let all = read_bnd(vfs, SFX_COMMON)?;
            let flver = all.iter().find(|f| stem(&f.name) == model && f.name.to_lowercase().ends_with(".flver")).map(|f| f.data.clone());
            let tpfs = all.iter().filter(|f| stem(&f.name).starts_with(model) && f.name.to_lowercase().ends_with(".tpf")).map(|f| f.data.clone()).collect();
            let f = flver.map(|m| (m, tpfs));
            if let Ok(mut c) = CACHE.lock() {
                c.get_or_insert_with(HashMap::new).insert(model.to_string(), f.clone());
            }
            f
        }
    };
    let (flver_data, tpfs) = files.ok_or_else(|| crate::Error::Format(format!("{model}: not in {SFX_COMMON}")))?;
    let textures = tpfs.iter().filter_map(|d| tpf::parse(d).ok()).flatten().collect();
    Ok(PartSource { name: model.to_string(), model: flver::parse(&flver_data)?, textures, attach: Some(attach.to_string()) })
}

/// The player's body parts and weapons (on their hand bones).
fn player_sources(vfs: &Vfs, loadout: &Loadout) -> Vec<PartSource> {
    let mut sources = Vec::new();
    if loadout.flask {
        match load_sfx_part(vfs, FLASK_PART, "R_Weapon") {
            Ok(s) => sources.push(s),
            Err(e) => crate::logln!("estus flask model: {e}"),
        }
    }
    let alt = loadout.weapon_right_alt.as_deref().filter(|&a| loadout.weapon_right.as_deref() != Some(a));
    let wanted = loadout.parts.iter().map(|p| (p.as_str(), None)).chain(loadout.weapon_right.as_deref().map(|w| (w, Some("R_Weapon")))).chain(loadout.weapon_left.as_deref().map(|w| (w, Some("L_Weapon")))).chain(alt.map(|w| (w, Some("R_Weapon"))));
    for (p, attach) in wanted {
        match load_part(vfs, p, attach) {
            Ok(s) => sources.push(s),
            Err(e) => crate::logln!("player part {p}: {e}"),
        }
    }
    sources
}

/// Palette rows (3 vec4 per bone) for a batch palette.
pub fn palette_rows(palette: &[u16], skin: &[Affine], out: &mut Vec<[f32; 4]>) {
    out.clear();
    for &s in palette {
        let m = skin.get(s as usize).copied().unwrap_or(flver::IDENTITY);
        out.extend_from_slice(&m);
    }
}

/// Fallback skeleton from FLVER bones (characters without a readable anibnd).
pub fn skeleton_from_flver(m: &flver::Model) -> Skeleton {
    Skeleton {
        name: "flver".into(),
        bones: m.bones.iter().map(|b| b.name.clone()).collect(),
        parents: m.bones.iter().map(|b| b.parent as i16).collect(),
        ref_pose: m.bones.iter().map(|b| affine_to_qs(&b.local())).collect(),
    }
}

/// Decomposes a rotation+translation(+scale) affine into an hkQsTransform.
pub fn affine_to_qs(m: &Affine) -> Qs {
    let col = |j: usize| [m[0][j], m[1][j], m[2][j]];
    let len = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-9);
    let s = [len(col(0)), len(col(1)), len(col(2))];
    let r = |i: usize, j: usize| m[i][j] / s[j];
    let tr = r(0, 0) + r(1, 1) + r(2, 2);
    let q = if tr > 0.0 {
        let k = (tr + 1.0).sqrt() * 2.0;
        [(r(2, 1) - r(1, 2)) / k, (r(0, 2) - r(2, 0)) / k, (r(1, 0) - r(0, 1)) / k, 0.25 * k]
    } else if r(0, 0) > r(1, 1) && r(0, 0) > r(2, 2) {
        let k = (1.0 + r(0, 0) - r(1, 1) - r(2, 2)).sqrt() * 2.0;
        [0.25 * k, (r(0, 1) + r(1, 0)) / k, (r(0, 2) + r(2, 0)) / k, (r(2, 1) - r(1, 2)) / k]
    } else if r(1, 1) > r(2, 2) {
        let k = (1.0 + r(1, 1) - r(0, 0) - r(2, 2)).sqrt() * 2.0;
        [(r(0, 1) + r(1, 0)) / k, 0.25 * k, (r(1, 2) + r(2, 1)) / k, (r(0, 2) - r(2, 0)) / k]
    } else {
        let k = (1.0 + r(2, 2) - r(0, 0) - r(1, 1)).sqrt() * 2.0;
        [(r(0, 2) + r(2, 0)) / k, (r(1, 2) + r(2, 1)) / k, 0.25 * k, (r(1, 0) - r(0, 1)) / k]
    };
    Qs { t: [m[0][3], m[1][3], m[2][3]], q: anim::normalize_q(q), s }
}

/// Equipment resolved to part files.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Loadout {
    pub class: i32,
    /// partsbnd stems (head, body, arms, legs, face).
    pub parts: Vec<String>,
    pub weapon_right: Option<String>,
    pub weapon_left: Option<String>,
    /// A human NPC's second right weapon ([`npc_loadout`]), also on the right hand: the one not
    /// in hand is hidden ([`crate::actor::Npc::hide_parts`]).
    pub weapon_right_alt: Option<String>,
    /// Weapon motion groups for clip lookup, most specific first (always ends with 0).
    pub motion_groups: Vec<u32>,
    /// EquipParamWeapon row of the right-hand weapon (attack lookup).
    pub weapon_id: Option<i64>,
    /// EquipParamWeapon row and motion group of the left-hand weapon (shield: guard/parry).
    pub left_weapon_id: Option<i64>,
    pub left_motion_group: Option<u32>,
    /// Two-handing the right weapon (EquipParamWeapon bothHandEquipable): its stance group
    /// (wepmotionBothHandId: a10 for straight swords, with idle and locomotion) and its guard
    /// pose group (guardmotionCategory: a02). The two-handed swings are the one-handed ids
    /// + 1000 in the weapon's own group (a23_4000..).
    pub both_hand_group: Option<u32>,
    pub both_hand_guard: Option<u32>,
    /// A bow or crossbow in the right / left hand (EquipParamWeapon `arrowSlotEquipable` /
    /// `boltSlotEquipable`): in the left one L1 shoots.
    pub ranged: [bool; 2],
    pub female: bool,
    /// The hero: also carries the Estus Flask model ([`FLASK_PART`]), shown mid-drink.
    pub flask: bool,
    pub vit: i64,
    /// Sum of the armour's physical defence.
    pub armor_def: f32,
    /// Sum of the armour's poise (EquipParamProtector saDurability).
    pub poise: f32,
    /// Sum of the armour's poison/toxic/bleed/curse resistance (EquipParamProtector resist*).
    pub resist: [f32; 4],
    /// Sum of the armour's magic/fire/lightning defence (EquipParamProtector defense*).
    pub armor_elem: [f32; 3],
    /// FaceGen colours (FaceGenParam); the skin tone is approximated.
    pub skin_color: [u8; 3],
    pub hair_color: [u8; 3],
    pub eye_color: [u8; 3],
}

/// Default skin tone used where FaceGen would synthesise skin textures.
pub const SKIN_TONE: [u8; 3] = [196, 152, 124];

/// Weapon/shield models sit on R_Weapon/L_Weapon rotated 180 degrees about the bone's X axis:
/// this points blades forward during attack hit windows and turns shield faces outward
/// (verified against TAE windows of every starting class in real-data tests).
pub const WEAPON_MOUNT: Affine = [[1.0, 0.0, 0.0, 0.0], [0.0, -1.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0]];
/// The shield on [`BACK_CASE`]: [`WEAPON_MOUNT`] turned 180 degrees about the shield's
/// vertical axis, so its face looks away from the back.
pub const BACK_MOUNT: Affine = [[-1.0, 0.0, 0.0, 0.0], [0.0, -1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];

/// Part file stem for an armor/weapon model: `{prefix}_m_NNNN` (male) then `{prefix}_a_NNNN`.
pub fn part_stem(prefix: &str, model_id: i64, exists: impl Fn(&str) -> bool) -> Option<String> {
    part_stem_sex(prefix, model_id, false, exists)
}

/// Like [`part_stem`] but preferring female (`_f_`) parts when `female`.
pub fn part_stem_sex(prefix: &str, model_id: i64, female: bool, exists: impl Fn(&str) -> bool) -> Option<String> {
    if model_id < 0 {
        return None;
    }
    let order = if female { ["f", "a", "m"] } else { ["m", "a", "f"] };
    order.iter().map(|s| format!("{prefix}_{s}_{model_id:04}")).find(|n| exists(&format!("/parts/{n}.partsbnd.dcx")))
}

/// The `#NN#` materials the worn armour hides on a c0000 body (bit NN): any piece's
/// EquipParamProtector `invisibleFlagNN` (00..47). A closed helm hides the face (`#12#`,
/// `#13#`, `#15#`) and the hair; the bare head hides the hair pieces made for hats (`#00#`,
/// `#03#`); 41 chest pieces hide the leggings' tops (`#42#`, on 162 leg models), and the
/// pieces hide each other's flaps and cuffs with 16..46. Empty slots wear the bare pieces
/// ([`crate::equip::BARE`]). The hero and human NPCs draw with `!armour_hidden`.
pub fn armour_hidden(gp: &crate::gameparam::GameParams, equip: &[i64]) -> u64 {
    const P: &str = "EquipParamProtector";
    let mut hidden = 0u64;
    for slot in 2..=5 {
        let id = Some(equip[slot]).filter(|&i| i > 0).unwrap_or(crate::equip::BARE[slot]);
        let Some(row) = gp.resolve(P, id) else { continue };
        for k in 0..48 {
            if gp.int(P, row, &format!("invisibleFlag{k:02}")).is_some_and(|f| f != 0) {
                hidden |= 1 << k;
            }
        }
    }
    hidden
}

/// Starting-class names for CharaInitParam rows 3000..3009.
pub const CLASSES: [&str; 10] = ["Warrior", "Knight", "Wanderer", "Thief", "Bandit", "Hunter", "Sorcerer", "Pyromancer", "Cleric", "Deprived"];

/// Reads CharaInitParam row `class` and resolves the equipped armor and weapons to parts.
pub fn resolve_loadout(vfs: &Vfs, class: i32) -> Result<Loadout> {
    resolve_loadout_gp(vfs, &crate::gameparam::GameParams::load(vfs)?, class)
}

/// [`resolve_loadout`] with already loaded params; works for any CharaInitParam row
/// (starting classes and human NPCs). Upgraded items (+N) fall back to their base row.
pub fn resolve_loadout_gp(vfs: &Vfs, gp: &crate::gameparam::GameParams, class: i32) -> Result<Loadout> {
    loadout_with(vfs, gp, class, &crate::equip::init_ids(gp, class as i64))
}

/// A human NPC's loadout ([`resolve_loadout_gp`] of its CharaInitParam row `init`) that also
/// carries its second right weapon (`equip_Subwep_Right`: Solaire's Sunlight Talisman), for the
/// battle scripts' weapon changes.
pub fn npc_loadout(vfs: &Vfs, gp: &crate::gameparam::GameParams, init: i32) -> Result<Loadout> {
    let mut lo = resolve_loadout_gp(vfs, gp, init)?;
    let w = crate::equip::init_ids(gp, init as i64)[crate::equip::RIGHT2];
    let model = Some(w).filter(|&w| w > 0).and_then(|w| gp.resolve("EquipParamWeapon", w)).and_then(|r| gp.int("EquipParamWeapon", r, "equipModelId"));
    lo.weapon_right_alt = model.and_then(|m| part_stem("wp", m, |p| vfs.exists(p)));
    Ok(lo)
}

/// A CharaInitParam row's body (sex, FaceGen, vitality) wearing `equip`, slots as in
/// [`crate::equip`]. -1 is nothing; the bare pieces show the bare body part, and Fists
/// ([`crate::equip::BARE`]) have no mesh but bring their motion group.
pub fn loadout_with(vfs: &Vfs, gp: &crate::gameparam::GameParams, class: i32, equip: &[i64]) -> Result<Loadout> {
    const INIT: &str = "CharaInitParam";
    if !gp.has(INIT, class as i64) {
        return Err(crate::Error::Format(format!("CharaInitParam {class} missing")));
    }
    let init = |f: &str| gp.int(INIT, class as i64, f);
    let exists = |p: &str| vfs.exists(p);
    let female = init("npcPlayerSex") == Some(0);
    let mut lo = Loadout { class, female, vit: init("baseVit").unwrap_or(10), ..Default::default() };
    for (slot, prefix) in [(2, "hd"), (3, "bd"), (4, "am"), (5, "lg")] {
        let item = Some(equip[slot]).filter(|&i| i >= 0).and_then(|i| gp.resolve("EquipParamProtector", i));
        let model = item.and_then(|i| gp.int("EquipParamProtector", i, "equipModelId")).unwrap_or(0);
        if let Some(i) = item {
            lo.armor_def += gp.float("EquipParamProtector", i, "defensePhysics").unwrap_or(0.0);
            lo.poise += gp.float("EquipParamProtector", i, "saDurability").unwrap_or(0.0);
            for (d, k) in lo.armor_elem.iter_mut().zip(["defenseMagic", "defenseFire", "defenseThunder"]) {
                *d += gp.float("EquipParamProtector", i, k).unwrap_or(0.0).max(0.0);
            }
            for (r, k) in lo.resist.iter_mut().zip(["resistPoison", "resistDisease", "resistBlood", "resistCurse"]) {
                *r += gp.float("EquipParamProtector", i, k).unwrap_or(0.0).max(0.0);
            }
        }
        match part_stem_sex(prefix, model, female, exists).or_else(|| part_stem_sex(prefix, 0, female, exists)) {
            Some(s) => lo.parts.push(s),
            None => crate::logln!("loadout {class}: no {prefix} part for item {item:?} model {model}"),
        }
    }
    if let Some(f) = part_stem_sex("fc", 0, female, exists) {
        lo.parts.insert(0, f);
    }
    // FaceGen: the front face mesh and the hair. Both are always loaded, as in DS1: the worn
    // armour's flags hide their `#NN#` pieces ([`armour_hidden`]), so an open hat still
    // shows the hair it leaves (helm 10000 leaves hair style 1's `#03#` and `#09#` pieces).
    let fg = init("npcPlayerFaceGenId").filter(|&f| f >= 0).unwrap_or(0);
    let fgv = |f: &str| gp.int("FaceGenParam", fg, f);
    if let Some(f) = part_stem_sex("fg", 0, female, exists) {
        lo.parts.insert(1, f);
    }
    let style = fgv("hairStyle").unwrap_or(0);
    if let Some(h) = part_stem_sex("hr", style, female, exists).or_else(|| part_stem_sex("hr", 0, female, exists)) {
        lo.parts.push(h);
    }
    let rgb = |p: &str, d: [u8; 3]| match (fgv(&format!("{p}_R")), fgv(&format!("{p}_G")), fgv(&format!("{p}_B"))) {
        (Some(r), Some(g), Some(b)) if r + g + b > 0 => [r as u8, g as u8, b as u8],
        _ => d,
    };
    lo.hair_color = rgb("hairColor", [90, 70, 50]);
    lo.eye_color = rgb("eyeColor", [90, 70, 50]);
    // Approximation: FaceGen texture coefficient 0 shifts the base tone lighter/darker.
    let shade = 0.85 + 0.3 * fgv("faceTexData00").unwrap_or(128) as f32 / 255.0;
    lo.skin_color = SKIN_TONE.map(|c| (c as f32 * shade).min(255.0) as u8);
    let weapon = |slot: usize| -> (Option<String>, Option<i64>, Option<i64>) {
        let id = equip[slot];
        let Some(item) = Some(id).filter(|&i| i >= 0).and_then(|i| gp.resolve("EquipParamWeapon", i)) else { return (None, None, None) };
        let model = gp.int("EquipParamWeapon", item, "equipModelId").unwrap_or(-1);
        let mesh = if crate::equip::is_bare(slot, id) { None } else { part_stem("wp", model, exists) };
        (mesh, gp.int("EquipParamWeapon", item, "wepmotionCategory"), Some(item))
    };
    let (r, rm, rid) = weapon(crate::equip::RIGHT);
    let (l, lm, lid) = weapon(crate::equip::LEFT);
    lo.weapon_right = r;
    lo.weapon_left = l;
    lo.weapon_id = rid;
    lo.left_weapon_id = lid;
    lo.left_motion_group = lm.filter(|&m| m > 0).map(|m| m as u32);
    let ranged = |w: Option<i64>| w.is_some_and(|w| ["arrowSlotEquipable", "boltSlotEquipable"].iter().any(|k| gp.int("EquipParamWeapon", w, k) == Some(1)));
    lo.ranged = [ranged(rid), ranged(lid)];
    if let Some(w) = rid.filter(|&w| gp.int("EquipParamWeapon", w, "bothHandEquipable") == Some(1)) {
        let g = |k: &str| gp.int("EquipParamWeapon", w, k).filter(|&m| m > 0).map(|m| m as u32);
        lo.both_hand_group = g("wepmotionBothHandId");
        lo.both_hand_guard = g("guardmotionCategory");
    }
    if let Some(m) = rm.filter(|&m| m > 0) {
        lo.motion_groups.push(m as u32);
    }
    lo.motion_groups.push(0);
    crate::logln!("loadout {class}: {:?}", lo);
    Ok(lo)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_mask_bits_come_from_material_names() {
        assert_eq!(disp_mask_bit("#00#"), Some(0));
        assert_eq!(disp_mask_bit("#02#_tail"), Some(2));
        assert_eq!(disp_mask_bit("#15# 後頭部"), Some(15));
        // c0000's armour pieces go up to 46 (a leggings' waistband #42#, cuffs #45# #46#).
        assert_eq!(disp_mask_bit("#42#"), Some(42));
        assert_eq!(disp_mask_bit("Material #25"), None);
        assert_eq!(disp_mask_bit("##"), None);
        assert_eq!(disp_mask_bit("initialShadingGroup"), None);
    }

    #[test]
    fn bmp24_reads_bottom_up_padded_rows() {
        // 1x2: the file's first row is the bottom one; each 3-byte row is padded to 4.
        let mut d = vec![0u8; 54];
        d[0..2].copy_from_slice(b"BM");
        d[10] = 54;
        d[18] = 1;
        d[22] = 2;
        d[28] = 24;
        d.extend_from_slice(&[1, 2, 3, 0, 4, 5, 6, 0]);
        let i = bmp24(&d).unwrap();
        assert_eq!((i.w, i.h), (1, 2));
        assert_eq!(i.rgba, [6, 5, 4, 255, 3, 2, 1, 255]);
        d[28] = 32;
        assert!(bmp24(&d).is_none(), "only 24-bit");
    }

    fn v(bones: [u16; 4], w: [f32; 4]) -> SrcVert {
        SrcVert { pos: [0.0; 3], uv: [0.0; 2], nrm: [0.0, 1.0, 0.0], bones, w }
    }

    #[test]
    fn weights_quantize_to_255() {
        assert_eq!(quantize_weights([0.5, 0.5, 0.0, 0.0]).iter().map(|&x| x as u32).sum::<u32>(), 255);
        assert_eq!(quantize_weights([0.0; 4]), [255, 0, 0, 0]);
        let q = quantize_weights([0.333, 0.333, 0.334, 0.0]);
        assert_eq!(q.iter().map(|&x| x as u32).sum::<u32>(), 255);
    }

    #[test]
    fn palette_split_respects_limit() {
        // 10 triangles, each using 3 distinct bones: 30 bones total, palette limit 7.
        let mut verts = Vec::new();
        let mut tris = Vec::new();
        for t in 0..10u16 {
            for k in 0..3u16 {
                verts.push(v([t * 3 + k, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]));
                tris.push((t * 3 + k) as u32);
            }
        }
        let mut out = Vec::new();
        split_batches(0, &verts, &tris, 7, &mut out);
        assert_eq!(out.len(), 5);
        assert!(out.iter().all(|b| b.palette.len() <= 7));
        assert_eq!(out.iter().map(|b| b.indices.len()).sum::<usize>(), 30);
        // Every vertex's local index points at its original bone.
        for b in &out {
            for (i, &idx) in b.indices.iter().enumerate() {
                let sv = &b.verts[idx as usize];
                let _ = i;
                assert!((sv.bi[0] as usize) < b.palette.len());
            }
        }
        let all: std::collections::HashSet<u16> = out.iter().flat_map(|b| b.palette.iter().copied()).collect();
        assert_eq!(all.len(), 30);
    }

    #[test]
    fn shared_vertices_reused_within_batch() {
        let verts = vec![v([1, 2, 0, 0], [0.5, 0.5, 0.0, 0.0]), v([1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]), v([2, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]), v([3, 0, 0, 0], [1.0, 0.0, 0.0, 0.0])];
        let mut out = Vec::new();
        split_batches(0, &verts, &[0, 1, 2, 0, 2, 3], 48, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].verts.len(), 4);
        assert_eq!(out[0].palette, vec![1, 2, 3]);
        assert_eq!(out[0].verts[0].bi[..2], [0, 1]);
    }

    #[test]
    fn affine_qs_roundtrip() {
        let q = anim::normalize_q([0.2, -0.4, 0.1, 0.9]);
        let a = anim::qs_affine(&Qs { t: [1.0, 2.0, 3.0], q, s: [1.0; 3] });
        let back = affine_to_qs(&a);
        let dot: f32 = (0..4).map(|i| back.q[i] * q[i]).sum();
        assert!(dot.abs() > 0.9999, "{back:?} vs {q:?}");
        assert_eq!(back.t, [1.0, 2.0, 3.0]);
    }

    #[test]
    fn part_stem_prefers_male_then_all() {
        let have = ["/parts/hd_a_1000.partsbnd.dcx", "/parts/lg_m_1000.partsbnd.dcx", "/parts/lg_a_1000.partsbnd.dcx"];
        let ex = |p: &str| have.contains(&p);
        assert_eq!(part_stem("hd", 1000, ex).as_deref(), Some("hd_a_1000"));
        assert_eq!(part_stem("lg", 1000, ex).as_deref(), Some("lg_m_1000"));
        assert_eq!(part_stem("bd", 1000, ex), None);
        assert_eq!(part_stem("bd", -1, ex), None);
    }

    #[test]
    fn anim_lib_lookup_and_events() {
        let mut lib = AnimLib::default();
        lib.raw.insert("a23_3000".into(), vec![1, 2, 3]);
        assert!(lib.has("a23_3000"));
        // Undecodable data is cached as missing rather than retried.
        assert_eq!(lib.find(&[23, 0], 3000), None);
        assert_eq!(lib.index.get("a23_3000"), Some(&None));
        lib.taes.insert("a00".into(), tae::Tae { id: 0, references: Default::default(), files: Default::default(), loops: Default::default(), animations: vec![tae::Animation { id: 700, events: vec![] }] });
        assert!(lib.events("a00_0700").is_some());
        assert!(lib.events("a00_0701").is_none());
    }

    #[test]
    fn borrowed_animations_play_the_referenced_clip_and_events() {
        let mut lib = AnimLib::default();
        // A cached miss from before the TAE arrived must not stick.
        assert_eq!(lib.find(&[28], 3400), None);
        lib.add_bnd(Vec::new());
        let bs = lib.insert("a23_3400", crate::anim::Clip { duration: 2.0, ..Default::default() });
        let throw = tae::Event { start: 0.5, end: 0.6, kind: 1, args: vec![0; 16] };
        lib.taes.insert("a23".into(), tae::Tae { id: 23, references: Default::default(), files: Default::default(), loops: Default::default(), animations: vec![tae::Animation { id: 3400, events: vec![throw] }] });
        let mut refs = std::collections::HashMap::new();
        refs.insert(3400, 233400);
        refs.insert(3401, 283401); // itself: no endless loop
        lib.taes.insert("a28".into(), tae::Tae { id: 28, references: refs, files: Default::default(), loops: Default::default(), animations: vec![tae::Animation { id: 3400, events: vec![] }] });
        assert_eq!(lib.reference("a28_3400").as_deref(), Some("a23_3400"));
        assert_eq!(lib.find(&[28, 0], 3400), Some(bs), "the scimitar backstab is the straight sword's");
        assert_eq!(lib.clip_names[bs], "a23_3400");
        assert_eq!(lib.events("a28_3400").map(|a| a.events.len()), Some(1), "with its events");
        assert_eq!(lib.get("a28_3401"), None);
        assert_eq!(lib.reference("a23_3400"), None);
    }
}
