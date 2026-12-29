//! Builds a renderable/collidable scene from an MSB map layout: map pieces and objects,
//! MTD-classified materials, DrawParam fog/light environments, LOD index ranges.
use crate::drawparam::{self, Env};
use crate::material::{Blend, Library, MatInfo};
use crate::{bnd3, dcx, dds, flver, msb, tpf, vfs::Vfs, Result};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

#[macro_export]
macro_rules! logln {
    ($($a:tt)*) => { if std::env::var_os("OPENDS_LOG").is_some() { eprintln!("[openDS] {}", format!($($a)*)); } };
}

pub type Mat3 = [[f32; 3]; 3];

/// Rotation from Euler degrees (applied X, then Z, then Y).
pub fn rotation(rot: [f32; 3]) -> Mat3 {
    let [x, y, z] = rot.map(f32::to_radians);
    let (sx, cx, sy, cy, sz, cz) = (x.sin(), x.cos(), y.sin(), y.cos(), z.sin(), z.cos());
    let rx: Mat3 = [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]];
    let rz: Mat3 = [[cz, -sz, 0.0], [sz, cz, 0.0], [0.0, 0.0, 1.0]];
    let ry: Mat3 = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
    mul(&ry, &mul(&rz, &rx))
}

fn mul(a: &Mat3, b: &Mat3) -> Mat3 {
    let mut o = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            o[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    o
}

pub fn apply(m: &Mat3, v: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

/// GPU vertex: 44 bytes.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub uv0: [f32; 2],
    /// Lightmap UVs (uv0 when the mesh has no second set).
    pub uv1: [f32; 2],
    /// Normal xyz in -127..127; w: the vertex colour's alpha (0..127), which blends a
    /// two-texture (`[M]`/`[ML]`) material from `g_Diffuse` towards `g_Diffuse_2`.
    pub nrm: [i8; 4],
    /// Tangent xyz, w = bitangent sign.
    pub tan: [i8; 4],
    /// `g_Diffuse_2`'s UVs on two-texture blends: the mesh's second set, which tiles
    /// differently from the first on some (21 of the Asylum's 123); uv0 elsewhere.
    pub uv2: [f32; 2],
    /// The vertex colour, RGBA (white when the mesh has none): `FRPG_Phn_ColDif*` materials
    /// multiply their diffuse by it (`MatInfo::vertex_color`).
    pub col: [u8; 4],
}

pub const VERT_BYTES: usize = std::mem::size_of::<Vertex>();
pub const MAX_BATCH_VERTS: usize = 65000;
/// Spatial chunk size in meters for batching (enables frustum/distance culling).
pub const CHUNK: f32 = 48.0;

pub fn pack_unit(v: [f32; 3], w: f32) -> [i8; 4] {
    let q = |x: f32| (x.clamp(-1.0, 1.0) * 127.0).round() as i8;
    [q(v[0]), q(v[1]), q(v[2]), q(w)]
}

/// Load-time quality settings.
#[derive(Debug, Clone)]
pub struct Options {
    /// Maximum texture side; larger textures are box-downscaled.
    pub max_tex: usize,
    pub normal_maps: bool,
    pub specular: bool,
    pub lightmaps: bool,
    /// Place MSB objects (doors, chests, bonfires, ...).
    pub objects: bool,
    /// Directory for the decoded-texture cache (None disables it).
    pub cache_dir: Option<PathBuf>,
}

impl Options {
    pub fn high(max_tex: usize) -> Options {
        Options { max_tex, normal_maps: true, specular: true, lightmaps: true, objects: true, cache_dir: None }
    }
    /// Handheld profile: diffuse + lightmap only.
    pub fn low(max_tex: usize) -> Options {
        Options { normal_maps: false, specular: false, ..Options::high(max_tex) }
    }
}

impl Default for Options {
    fn default() -> Self {
        Options::high(256)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneMaterial {
    /// MTD file name.
    pub name: String,
    pub info: MatInfo,
    pub diffuse: Option<usize>,
    pub lightmap: Option<usize>,
    pub normal: Option<usize>,
    pub specular: Option<usize>,
    /// `g_Diffuse_2` of a two-texture blend, mixed in by the vertex alpha.
    pub diffuse2: Option<usize>,
    pub two_sided: bool,
}

#[derive(Debug, Clone)]
pub struct Batch {
    pub material: usize,
    pub env: usize,
    pub sky: bool,
    /// The draw groups of its map pieces (all set for objects and the sky: always drawn).
    pub draw: [u32; 4],
    /// The entity id of its map piece when it has one (EMEVD `ActivateMapPart` switches it), else 0.
    pub part: i64,
    /// Drawn from MSB object parts (bonfires, doors, corpses, props), not map pieces: without a
    /// lightmap DS1 lights these by HemEnv (`drawparam::Env::env_cube`).
    pub object: bool,
    /// Its parts cast and receive shadows ([`crate::msb::Part::casts_shadow`]).
    pub casts: bool,
    pub receives: bool,
    /// Its parts' LightScatteringBank row ([`crate::msb::Part::scatter_id`]), into `Scene::scatters`.
    pub scatter: u8,
    pub lo: [f32; 3],
    pub hi: [f32; 3],
    pub verts: Vec<Vertex>,
    pub indices: Vec<u16>,
    /// (first index, index count) for LOD0, LOD1, LOD2.
    pub lods: [(u32, u32); 3],
    lod_idx: [Vec<u16>; 3],
    has_lods: bool,
}

/// Draw groups that are always drawn.
pub const ALL_GROUPS: [u32; 4] = [u32::MAX; 4];

impl Batch {
    /// Drawn while the player stands on a collision with display groups `active` (`None`: no
    /// such collision yet, so everything).
    pub fn drawn(&self, active: Option<[u32; 4]>) -> bool {
        active.is_none_or(|a| (0..4).any(|k| a[k] & self.draw[k] != 0))
    }

    fn new(material: usize, env: usize, sky: bool, draw: [u32; 4]) -> Batch {
        Batch {
            material,
            env,
            sky,
            draw,
            part: 0,
            object: false,
            casts: false,
            receives: false,
            scatter: 0,
            lo: [f32::MAX; 3],
            hi: [f32::MIN; 3],
            verts: Vec::new(),
            indices: Vec::new(),
            lods: [(0, 0); 3],
            lod_idx: [Vec::new(), Vec::new(), Vec::new()],
            has_lods: false,
        }
    }

    /// Concatenates the per-LOD lists into `indices`; batches without LOD meshes share one range.
    fn finish(&mut self) {
        let [a, b, c] = std::mem::take(&mut self.lod_idx);
        let n0 = a.len() as u32;
        if !self.has_lods {
            self.indices = a;
            self.lods = [(0, n0); 3];
            return;
        }
        let (n1, n2) = (b.len() as u32, c.len() as u32);
        self.indices = a;
        self.indices.extend(b);
        self.indices.extend(c);
        self.lods = [(0, n0), (n0, n1), (n0 + n1, n2)];
    }

    pub fn center(&self) -> [f32; 3] {
        [0, 1, 2].map(|k| (self.lo[k] + self.hi[k]) * 0.5)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnemySpawn {
    /// Character model, e.g. "c2250".
    pub model: String,
    pub name: String,
    pub pos: [f32; 3],
    /// Facing in radians (MSB Y rotation).
    pub yaw: f32,
    /// MSB param references (NpcParam, CharaInitParam for human NPCs, talk id).
    pub data: crate::msb::EnemyData,
    /// EMEVD entity id (-1 none).
    pub entity_id: i32,
}

/// The hit material of a seen-only object's triangles ([`ObjectPart::havok`] false): the
/// floor's own material just under it counts (`game::ground_material`).
pub const VISUAL_ONLY: u32 = u32::MAX - 1;

/// Marks the triangles of objects DS1 gives no collision ([`VISUAL_ONLY`]).
fn mark_visual_only(scene: &mut Scene) {
    for o in scene.object_parts.iter().filter(|o| !o.havok) {
        for i in o.tris.clone() {
            if let Some(m) = scene.hit_materials.get_mut(i) {
                *m = VISUAL_ONLY;
            }
        }
    }
}

/// A placed object's geometry: vertex ranges `(batch, first vertex, count)` inside
/// `Scene::batches` and its collision triangles inside `Scene::tris`.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectPart {
    /// Object model, e.g. "o1130" (ObjectParam row 1130).
    pub model: String,
    pub name: String,
    pub lo: [f32; 3],
    pub hi: [f32; 3],
    pub verts: Vec<(usize, u32, u32)>,
    pub tris: std::ops::Range<usize>,
    /// Whether DS1 gives it collision: its objbnd has its own Havok file (doors, chests,
    /// breakables). Without one (the Depths' water surfaces o1050-o1052, the Demon Ruins' lava
    /// surface o4500, plants o0500) it is only seen; openDS still stands the hero on its mesh,
    /// so its triangles' hit material is [`VISUAL_ONLY`].
    pub havok: bool,
    /// EMEVD entity id (-1 none), MSB placement.
    pub entity_id: i32,
    pub pos: [f32; 3],
    pub yaw: f32,
    /// Event-driven animation (doors, gates, the boulder): index into `Scene::object_anims`.
    pub anim: Option<usize>,
    /// The MSB's default animation (-1 none); played looping from the start when the TAE
    /// loops it by default ([`ObjectAnim::loops`]).
    pub default_anim: i16,
    /// Model-to-world placement.
    pub place: flver::Affine,
    /// FLVER bone of every vertex, per `verts` range, and of every triangle in `tris`
    /// (empty unless `anim` is set; 255 = not bone-bound).
    pub vert_bones: Vec<Vec<u8>>,
    pub tri_bones: Vec<u8>,
    /// Skinned (dynamic-mesh) vertices of an animated object, per `verts` range (empty for a
    /// rigid mesh's range): corpses, the Painted World's crows, the Depths' rats.
    pub vert_skin: Vec<Vec<SkinVert>>,
    /// FLVER dummy polys of an event object (entity id > 0), in world space: where an ObjAct
    /// stands the player (chests' 100), where a trap shoots from (Sen's arrow slits' 101).
    pub dummies: Vec<ObjDummy>,
}

/// An object's dummy poly placed in the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ObjDummy {
    pub id: i16,
    /// Placed by its parent bone (FLVER dummies sit relative to it): o5000's blade-tip 101 is
    /// 3.44 m below its bone, itself 8.4 m below the pivot.
    pub pos: [f32; 3],
    /// FLVER bone it moves with when the object animates (its attach bone, else its parent;
    /// -1 none).
    pub bone: i16,
    /// Unit forward; +Z when the dummy has none.
    pub dir: [f32; 3],
    /// Unit forward in model space (`ShootBullet` turns it by its own angles).
    pub local: [f32; 3],
}

/// A skinned vertex of an animated object: its bind-pose world position and up to four FLVER
/// bones with their weights (summing to 255; bone 255 unused). Baked vertices are in the MSB's
/// pose, so an animation skins them again from the bind pose.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkinVert {
    pub pos: [f32; 3],
    pub bones: [u8; 4],
    pub w: [u8; 4],
}

impl SkinVert {
    fn new(model: &flver::Model, mesh: &flver::Mesh, i: usize, pos: [f32; 3]) -> Option<SkinVert> {
        let (ids, w) = (mesh.bone_ids.get(i)?, mesh.bone_weights.get(i)?);
        let total: f32 = w.iter().filter(|&&x| x > 0.0).sum();
        if total <= 1e-6 {
            return None;
        }
        let (mut bones, mut ws) = ([255u8; 4], [0u8; 4]);
        for k in 0..4 {
            if w[k] <= 0.0 {
                continue;
            }
            let s = ids[k] as usize;
            let b = if mesh.bone_indices.is_empty() { s as i32 } else { *mesh.bone_indices.get(s)? };
            if b < 0 || b as usize >= model.bones.len().min(255) {
                return None;
            }
            bones[k] = b as u8;
            ws[k] = (w[k] / total * 255.0).round() as u8;
        }
        Some(SkinVert { pos, bones, w: ws })
    }

    /// Where bone motions `m` (from [`ObjectAnim::bone_motion`]) carry the vertex.
    pub fn moved(&self, m: &[flver::Affine]) -> Option<[f32; 3]> {
        let (mut out, mut total) = ([0.0f32; 3], 0.0f32);
        for k in 0..4 {
            if self.w[k] == 0 || self.bones[k] == 255 {
                continue;
            }
            let q = flver::affine_point(m.get(self.bones[k] as usize)?, self.pos);
            let w = self.w[k] as f32;
            for j in 0..3 {
                out[j] += q[j] * w;
            }
            total += w;
        }
        (total > 0.0).then(|| out.map(|x| x / total))
    }
}

/// Where bone motions `m` carry an animated object's vertex at baked position `p`: a skinned
/// vertex blends its bones from the bind pose; a rigid one follows its bone (255: stays).
pub fn follow_bones(m: &[flver::Affine], bone: Option<u8>, skin: Option<&SkinVert>, p: [f32; 3]) -> [f32; 3] {
    if let Some(q) = skin.and_then(|s| s.moved(m)) {
        return q;
    }
    match bone {
        Some(b) if (b as usize) < m.len() => flver::affine_point(&m[b as usize], p),
        _ => p,
    }
}

/// An object model's animations for event-driven playback (EMEVD ForceAnimationPlayback,
/// ObjAct `objAnimId`): door leaves swinging, portcullises rising, the Asylum boulder rolling.
/// Vertices are baked into the map batches in the FLVER bind pose; a pose moves each one by
/// its bone's change from the bind pose.
#[derive(Debug, Clone)]
pub struct ObjectAnim {
    pub skeleton: crate::hkx::Skeleton,
    /// Clips by animation id (`a00_{id:04}`).
    pub clips: HashMap<i32, crate::anim::Clip>,
    pub binding: crate::anim::Binding,
    /// Animation ids that loop by default (TAE): a part whose MSB default animation is one
    /// plays it from the start, over and over (Sen's swinging blades).
    pub loops: HashSet<i32>,
}

impl ObjectAnim {
    pub fn duration(&self, clip: i32) -> Option<f32> {
        self.clips.get(&clip).map(|c| c.duration)
    }

    /// World-space motion of every FLVER bone at time `t` of `clip` for an object placed at
    /// `place`: the transform taking a baked (bind-pose) world vertex to its animated position.
    pub fn bone_motion(&self, clip: i32, t: f32, place: &flver::Affine) -> Option<Vec<flver::Affine>> {
        let c = self.clips.get(&clip)?;
        let mut pose = self.skeleton.ref_pose.clone();
        c.sample(t, &mut pose);
        let cur = self.binding.bone_world(&crate::anim::world_pose(&self.skeleton, &pose));
        let inv_place = crate::anim::affine_inverse(place);
        Some(cur.iter().zip(&self.binding.inv_bind).map(|(c, ib)| flver::affine_mul(place, &flver::affine_mul(&flver::affine_mul(c, ib), &inv_place))).collect())
    }

    /// Clips by the animation ids the scripts and ObjActParam use: the TAE's, each naming its
    /// hkx (o1201's 4 is a00_0003); without TAE file names, the file numbers (a00_0003 = 3).
    fn load(model: &flver::Model, a: &mut ObjAnim) -> Option<ObjectAnim> {
        let mut by_id: Vec<(i32, String)> = a.lib.taes.values().flat_map(|t| t.files.iter().map(|(&id, f)| (id as i32, f.clone()))).collect();
        if by_id.is_empty() {
            by_id = a.lib.names().filter(|n| n.starts_with("a00_")).filter_map(|n| Some((n.get(4..8)?.parse().ok()?, n.clone()))).collect();
        }
        let mut clips = HashMap::new();
        for (id, n) in by_id {
            if let Some(i) = a.lib.get(&n) {
                clips.insert(id, a.lib.clips[i].clone());
            }
        }
        let loops = a.lib.taes.values().flat_map(|t| t.loops.iter().map(|&id| id as i32)).collect();
        (!clips.is_empty()).then(|| ObjectAnim { skeleton: a.skeleton.clone(), clips, binding: crate::anim::Binding::new(model, &a.skeleton), loops })
    }
}

#[derive(Debug, Default)]
pub struct Scene {
    pub batches: Vec<Batch>,
    pub materials: Vec<SceneMaterial>,
    pub textures: Vec<dds::Image>,
    pub texture_names: Vec<String>,
    pub envs: Vec<Env>,
    /// (FogBank, LightBank, ToneCorrectBank, ToneMapBank) rows of each of `envs`, to rebuild
    /// them from another bank slot (tone -1: the light's own row).
    pub env_keys: Vec<(u8, u8, i16, i16)>,
    /// Collision triangles (opaque/alpha-tested geometry only).
    pub tris: Vec<[[f32; 3]; 3]>,
    /// True when map-piece collision came from the Havok `h*.hkxbhd` archive.
    pub hkx_collision: bool,
    /// FromSoft hit-material id per entry of `tris` (`u32::MAX` for visual/object geometry).
    pub hit_materials: Vec<u32>,
    /// Climbable ladder sides from ladder objects.
    pub ladders: Vec<crate::player::Ladder>,
    /// Every placed object (kind 1) with its geometry ranges, for breakables.
    pub object_parts: Vec<ObjectPart>,
    pub object_anims: Vec<ObjectAnim>,
    pub bounds: ([f32; 3], [f32; 3]),
    pub spawn: [f32; 3],
    /// Player start facing (radians).
    pub spawn_yaw: f32,
    /// Environment of the player start (fallback for the camera's surroundings).
    pub spawn_env: usize,
    /// Point lights (MSB Light events at their regions, PointLightBank rows): torches, candles.
    pub point_lights: Vec<([f32; 3], drawparam::PointLight)>,
    pub pieces: usize,
    pub objects: usize,
    pub missing_textures: usize,
    /// MSB enemy/NPC placements (kind 2) with a "cNNNN" model.
    pub enemies: Vec<EnemySpawn>,
    /// MSB event regions and ObjAct events (ObjAct `part` resolved to the part name).
    pub regions: Vec<msb::Region>,
    pub objacts: Vec<(msb::ObjAct, String)>,
    /// MSB sound events with their region (music, ambience).
    pub sounds: Vec<(msb::Sound, Option<msb::Region>)>,
    /// Havok boxes of mesh objects added as collision / skipped as away from their mesh.
    pub boxes_added: usize,
    pub boxes_skipped: usize,
    /// MSB treasures (item lots) with the position of their part (corpse, chest, ...).
    pub treasures: Vec<(msb::Treasure, String, [f32; 3])>,
    /// MSB floor messages with their region's position and yaw (radians).
    pub messages: Vec<(msb::Message, [f32; 3], f32)>,
    /// ConnectCollision areas leading to neighbouring maps.
    pub connects: Vec<Connect>,
    /// Collision parts with an entity id (`ActivateHit`, `IfPlayerStandingOnHit`): entity ->
    /// range of `tris`.
    pub hit_parts: HashMap<i64, std::ops::Range<usize>>,
    /// The fall-death planes ([`HIT_FILTER_FALL_PLANES`]; not in `tris`), and those with an
    /// entity id (`ActivateHit` switches them too): entity -> range of `fall_planes`.
    pub fall_planes: Vec<[[f32; 3]; 3]>,
    pub fall_parts: HashMap<i64, std::ops::Range<usize>>,
    /// Every map collision part's range of `tris` and display groups, in order (DS1 draws the
    /// map pieces whose draw groups meet those of the collision the player stands on).
    pub hit_groups: Vec<(std::ops::Range<usize>, [u32; 4])>,
    /// Each of `hit_groups`' collision parts' place name id (MSB; see
    /// [`crate::mapevent::place_of`]).
    pub hit_places: Vec<i16>,
    /// ... and its camera, a LockCamParam row (-1 the default; [`crate::msb::Part::lock_cam`]).
    pub hit_cams: Vec<i16>,
    /// ... and its environment (an index into `envs`): DS1 lights the characters standing on
    /// a collision with its LightBank row (Anor Londo's collisions use 30-35, a warm sun of
    /// 2.4 with fill, where its map pieces' 20-29 are lightmapped white at 0.7-1.0 and ambient
    /// 0.1) and grades the screen by its ToneCorrectBank row.
    pub hit_envs: Vec<usize>,
    /// ... and its ShadowBank row ([`crate::msb::Part::shadow_id`]), into `shadows`.
    pub hit_shadows: Vec<u8>,
    /// The area's ShadowBank rows by id.
    pub shadows: Vec<drawparam::Shadow>,
    /// The area's LightScatteringBank rows by id ([`Batch::scatter`]).
    pub scatters: Vec<drawparam::Scatter>,
    /// Events of the neighbours' lifts serving this map ([`crate::guest`]); run them with the
    /// map's own script.
    pub guest_events: Vec<crate::emevd::Emevd>,
}

impl Scene {
    /// `envs` from DrawParam bank slot `slot` (EMEVD `SetAreaDrawParamBankSlotIndex`).
    pub fn envs_for_slot(&self, vfs: &Vfs, map: &str, slot: u8) -> Vec<Env> {
        match drawparam::Banks::load_slot(vfs, map, slot) {
            Some(b) => self.envs.iter().enumerate().map(|(i, e)| self.env_keys.get(i).map_or_else(|| e.clone(), |&(f, l, t, m)| b.env_toned(f as i32, l as i32, t as i32, m as i32))).collect(),
            None => self.envs.clone(),
        }
    }

    /// The display groups of the map collision under `pos` (the player's feet): the nearest
    /// surface whose collision has some (stair ramps laid over a floor often have none). `None`
    /// off the map's collision (objects, a neighbour's floor, in the air): DS1 then keeps the
    /// last ones.
    /// The display groups of neighbouring `map` at `pos`: those of the ConnectCollisions to
    /// it that share the collision under the hero (DS1 shows a neighbour through them), zero
    /// when this collision has none (DS1 would not have it loaded there); `None` off this map's
    /// collision (airborne, or on a neighbour's border triangles).
    pub fn neighbour_groups_at(&self, col: &crate::collide::Collider, pos: [f32; 3], map: &str) -> Option<[u32; 4]> {
        let tri = self.own_tri_under(col, pos)?;
        let mut g = [0u32; 4];
        for c in self.connects.iter().filter(|c| c.map == map && c.own.iter().any(|r| r.contains(&tri))) {
            for k in 0..4 {
                g[k] |= c.groups[k];
            }
        }
        Some(g)
    }

    /// The maps the ConnectCollisions sharing the collision under `pos` lead to: DS1 keeps them
    /// loaded while the player stands there, however far their border is.
    pub fn connected_maps_at(&self, col: &crate::collide::Collider, pos: [f32; 3]) -> Vec<String> {
        let Some(tri) = self.own_tri_under(col, pos) else { return Vec::new() };
        let mut v: Vec<String> = self.connects.iter().filter(|c| c.own.iter().any(|r| r.contains(&tri))).map(|c| c.map.clone()).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// This map's own collision triangle under `pos` (nearest in height), if any.
    fn own_tri_under(&self, col: &crate::collide::Collider, pos: [f32; 3]) -> Option<usize> {
        let own = |tri: usize| self.hit_groups.get(self.hit_groups.partition_point(|(r, _)| r.end <= tri)).is_some_and(|(r, _)| r.contains(&tri));
        let mut under = col.surfaces(pos[0], pos[2], pos[1] + 0.3, 0.8);
        under.sort_by(|a, b| (a.0 - pos[1]).abs().total_cmp(&(b.0 - pos[1]).abs()));
        under.into_iter().map(|(_, t)| t).find(|&t| own(t))
    }

    pub fn display_groups_at(&self, col: &crate::collide::Collider, pos: [f32; 3]) -> Option<[u32; 4]> {
        let groups = |tri: usize| {
            let (r, g) = self.hit_groups.get(self.hit_groups.partition_point(|(r, _)| r.end <= tri))?;
            (r.contains(&tri) && g.iter().any(|&x| x != 0)).then_some(*g)
        };
        let mut under = col.surfaces(pos[0], pos[2], pos[1] + 0.3, 0.8);
        under.sort_by(|a, b| (a.0 - pos[1]).abs().total_cmp(&(b.0 - pos[1]).abs()));
        under.into_iter().find_map(|(_, tri)| groups(tri))
    }
}

/// Ladder objects (o12xx, o24xx, ...) carry dummy polys 191/192 (side A bottom mount / top
/// landing) and 193/194 (side B). The bottom dummy's forward points at the ladder.
pub fn ladders_from_dummies(d: &[flver::Dummy], xf: &dyn Fn([f32; 3]) -> [f32; 3], rot: &Mat3) -> Vec<crate::player::Ladder> {
    let get = |id: i16| d.iter().find(|x| x.reference_id == id);
    [(191, 192), (193, 194)]
        .into_iter()
        .filter_map(|(b, t)| {
            let (b, t) = (get(b)?, get(t)?);
            (t.position[1] - b.position[1] > 1.0).then(|| {
                let f = apply(rot, b.forward);
                crate::player::Ladder { base: xf(b.position), top: xf(t.position), yaw: f[0].atan2(f[2]) }
            })
        })
        .collect()
}

/// How far (m) past a ladder's top dummy the landing floor is looked for: top dummies often sit
/// on the ledge lip, with the floor just beyond.
pub const LADDER_LANDING_REACH: f32 = 1.2;

/// Keeps the ladder sides with floor at the mount and at the landing, moving each top onto its
/// landing floor (searched up to [`LADDER_LANDING_REACH`] beyond the top dummy, over the ledge).
/// Sides without either are dropped: some ladders only have a valid landing on one side, and
/// the mirrored dummies would exit into thin air.
pub fn validate_ladders(ladders: &mut Vec<crate::player::Ladder>, c: &crate::collide::Collider) {
    let floor = |p: [f32; 3], dir: [f32; 2]| {
        (0..=4).map(|k| k as f32 * LADDER_LANDING_REACH / 4.0).find_map(|d| {
            let (x, z) = (p[0] + dir[0] * d, p[2] + dir[1] * d);
            c.ground(x, z, p[1] + 0.6, 1.8).map(|g| [x, g, z])
        })
    };
    let before = ladders.len();
    ladders.retain_mut(|l| {
        let f = [l.yaw.sin(), l.yaw.cos()];
        match (floor(l.base, [0.0, 0.0]), floor(l.top, f)) {
            (Some(_), Some(t)) => {
                l.top = t;
                true
            }
            _ => false,
        }
    });
    crate::logln!("ladders: {} of {before} sides have floor at both ends", ladders.len());
}

/// Hit filter of the enemy-only walls (`h7500`-series parts and kin): thin vertical planes that keep
/// enemies in their zones, e.g. across the small arched doorway into Firelink's aqueduct (the rat
/// stays out, the player walks in). Every other filter is solid, including 9 (level geometry in the
/// Undead Parish) and the paired special planes (13/15, 9/22, 20/23) whose roles aren't known yet.
pub const HIT_FILTER_ENEMY_WALL: u8 = 11;
/// Hit filter of the lift-shaft pads: small horizontal planes (mostly 2 triangles) across
/// lift shafts with no floor around them, e.g. New Londo's shaft under Firelink at y -90 and
/// -125, the Parish lift's shaft, Sen's Fortress, Anor Londo and the Archives. A riding hero
/// passes through them (they stopped the New Londo lift's rider halfway down).
pub const HIT_FILTER_LIFT_PAD: u8 = 17;

/// Hit filters of the fall-death planes: flat sheets in sets of two or three, hanging over
/// chasms, near pit bottoms (the Tomb of the Giants' 0.5 m above its pit floor) and just under
/// New Londo's flood. The game's navmesh never lies on them (0 of about 13,000 samples over all
/// 17 maps): nothing walks on them. A body that falls through one dies, as in DS1; they are
/// not floor.
pub const HIT_FILTER_FALL_PLANES: [u8; 3] = [13, 14, 15];

/// True when collision parts with this hit filter stop the player. (Enemies share the player's
/// collider for now, so enemy-only walls stop nobody; NPCs keep to their homes by leash.)
pub fn player_blocking(filter: u8) -> bool {
    filter != HIT_FILTER_ENEMY_WALL && filter != HIT_FILTER_LIFT_PAD && !HIT_FILTER_FALL_PLANES.contains(&filter)
}

/// Loads a map's Havok collision (`/map/{map}/h{id}.hkxbhd` + `.hkxbdt`; `low` selects the
/// simplified `l{id}` set), placed by the MSB collision ("hit", kind 5) parts referencing
/// each model.
pub fn load_collision(vfs: &Vfs, map: &str, low: bool) -> Result<crate::hkx::CollisionMesh> {
    load_collision_parts(vfs, map, low).map(|c| c.0)
}

/// A ConnectCollision part: while the player stands on this collision, DS1 also loads `map`.
/// All maps share one world coordinate space, so no offset is needed.
#[derive(Debug, Clone, PartialEq)]
pub struct Connect {
    pub map: String,
    pub lo: [f32; 3],
    pub hi: [f32; 3],
    /// A lift stop ([`crate::guest`]) rather than a ConnectCollision: the neighbour's
    /// collision is kept within [`LIFT_STOP_REACH`] in every axis, not a vertical column.
    pub lift: bool,
    /// The ConnectCollision's display groups, in `map`'s numbering: the pieces of `map` DS1
    /// shows while the player stands on this collision.
    pub groups: [u32; 4],
    /// This map's collision triangles (scene `tris` indices) sharing the ConnectCollision's
    /// model: standing on them is standing on it.
    pub own: Vec<std::ops::Range<usize>>,
}

/// How far around a lift stop a neighbour's collision is kept (m).
pub const LIFT_STOP_REACH: f32 = 12.0;

/// Collision plus the bounds of the map's ConnectCollision parts.
pub fn load_collision_parts(vfs: &Vfs, map: &str, low: bool) -> Result<(crate::hkx::CollisionMesh, Vec<Connect>)> {
    let id = map.trim_start_matches('m');
    let pre = if low { 'l' } else { 'h' };
    let rd = |p: String| vfs.read(&p).and_then(dcx::maybe_decompress);
    let layout = msb::parse(&rd(format!("/map/MapStudio/{map}.msb"))?)?;
    let files = bnd3::parse_split(&rd(format!("/map/{map}/{pre}{id}.hkxbhd"))?, &rd(format!("/map/{map}/{pre}{id}.hkxbdt"))?)?;
    let mut models: HashMap<String, crate::hkx::CollisionMesh> = HashMap::new();
    for f in files {
        let base = f.name.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase();
        let stem = base.split('.').next().unwrap_or("");
        // "h0000B1A18" -> model "h0000b1" (trailing "A" + area); low-res "l..." files map to
        // the same "h..." parts.
        let key = format!("h{}", stem.get(1..stem.len().saturating_sub(3)).unwrap_or(""));
        let parsed = dcx::maybe_decompress(f.data).and_then(|d| {
            let h = crate::hkx::parse(&d)?;
            crate::hkx::read_collision(&h.objects(&d)?)
        });
        match parsed {
            Ok(t) => {
                let e = models.entry(key).or_default();
                e.tris.extend(t.tris);
                e.materials.extend(t.materials);
            }
            Err(e) => crate::logln!("{map}: collision {} unreadable: {e}", f.name),
        }
    }
    let mut out = crate::hkx::CollisionMesh::default();
    let mut connects = Vec::new();
    let mut model_tris: std::collections::HashMap<String, Vec<std::ops::Range<usize>>> = Default::default();
    let mut connect_models = Vec::new();
    for p in layout.parts.iter().filter(|p| p.kind == msb::PART_COLLISION || p.kind == msb::PART_CONNECT_COLLISION) {
        let Some(m) = layout.model_name(p).and_then(|m| models.get(&m.to_lowercase())) else { continue };
        let r = rotation(p.rot);
        let xf = |v: [f32; 3]| {
            let a = apply(&r, v);
            [a[0] + p.pos[0], a[1] + p.pos[1], a[2] + p.pos[2]]
        };
        if p.kind == msb::PART_COLLISION && HIT_FILTER_FALL_PLANES.contains(&p.hit_filter) {
            let start = out.falls.len();
            out.falls.extend(m.tris.iter().map(|q| q.map(xf)));
            if p.entity_id > 0 {
                out.fall_parts.push((p.entity_id as i64, start..out.falls.len()));
            }
            continue;
        }
        if p.kind == msb::PART_COLLISION && !player_blocking(p.hit_filter) {
            continue;
        }
        if p.kind == msb::PART_COLLISION {
            let start = out.tris.len();
            out.tris.extend(m.tris.iter().map(|q| q.map(xf)));
            if p.entity_id > 0 {
                out.parts.push((p.entity_id as i64, start..out.tris.len()));
            }
            if let Some(name) = layout.model_name(p) {
                model_tris.entry(name.to_lowercase()).or_default().push(start..out.tris.len());
            }
            out.groups.push((start..out.tris.len(), p.disp_groups));
            out.places.push(p.place_name);
            out.cams.push(p.lock_cam[0]);
            out.draws.push([p.light_id, p.fog_id, p.tone_correct_id, p.tone_map_id]);
            out.shadows.push(p.shadow_id);
            out.materials.extend_from_slice(&m.materials);
            continue;
        }
        let Some(target) = p.connect_map().filter(|t| t != map) else { continue };
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for v in m.tris.iter().flatten().map(|&v| xf(v)) {
            for k in 0..3 {
                lo[k] = lo[k].min(v[k]);
                hi[k] = hi[k].max(v[k]);
            }
        }
        if lo[0] <= hi[0] {
            connect_models.push(layout.model_name(p).map(|m| m.to_lowercase()).unwrap_or_default());
            connects.push(Connect { map: target, lo, hi, lift: false, groups: p.disp_groups, own: Vec::new() });
        }
    }
    for (c, m) in connects.iter_mut().zip(connect_models) {
        c.own = model_tris.get(&m).cloned().unwrap_or_default();
    }
    Ok((out, connects))
}

/// The neighbouring map the hero at `pos` stands in: the floor under its feet comes only from
/// that neighbour's collision (triangle ranges in `neighbors`), none from the current map
/// (triangles below `own`). Overlapping floors keep the current map, which avoids ping-pong
/// at borders.
pub fn standing_in<'a>(c: &crate::collide::Collider, own: usize, neighbors: &'a [(String, std::ops::Range<usize>)], pos: [f32; 3]) -> Option<&'a str> {
    let hits = c.surfaces(pos[0], pos[2], pos[1] + 0.5, 1.5);
    let top = hits.iter().map(|h| h.0).fold(f32::MIN, f32::max);
    let floor: Vec<usize> = hits.iter().filter(|h| h.0 > top - 0.3).map(|h| h.1).collect();
    if floor.is_empty() || floor.iter().any(|&i| i < own) {
        return None;
    }
    neighbors.iter().find(|(_, r)| floor.iter().any(|i| r.contains(i))).map(|(m, _)| m.as_str())
}

/// Seamless world: start loading a neighbouring map once its border floor is this close.
pub const PREFETCH_DIST: f32 = 35.0;

/// Per neighbouring map (`neighbors`: its border triangles' range in `tris`): the distance
/// from `pos` to its nearest border triangle centre, and that centre. Tells which map border
/// the hero is approaching (ConnectCollision boxes overlap: one box can be listed for two maps).
pub fn border_distances<'a>(tris: &[crate::collide::Tri], neighbors: &'a [(String, std::ops::Range<usize>)], pos: [f32; 3]) -> Vec<(&'a str, f32, [f32; 3])> {
    let centre = |t: &crate::collide::Tri| [0, 1, 2].map(|k| (t[0][k] + t[1][k] + t[2][k]) / 3.0);
    let d2 = |c: [f32; 3]| (0..3).map(|k| (c[k] - pos[k]).powi(2)).sum::<f32>();
    neighbors
        .iter()
        .filter_map(|(m, r)| {
            let c = tris.get(r.clone())?.iter().map(centre).min_by(|a, b| d2(*a).total_cmp(&d2(*b)))?;
            Some((m.as_str(), d2(c).sqrt(), c))
        })
        .collect()
}

/// Collision of the maps the given ConnectCollisions lead to, kept within `margin` metres
/// (horizontally) of those connect areas: lets the hero walk across a map border and
/// tells which map it stands in. Returns (map, triangles) per neighbour.
///
/// Both of a neighbour's sets are kept, low-detail and high-detail: each has floor the other
/// lacks. Darkroot's low set has none for 4 m past the Parish's passage by the Titanite
/// Demon (z 38-42), its high set has; the
/// Parish's high set stops short of Sen's bridge, its low set covers the seam.
pub fn neighbor_collision(vfs: &Vfs, connects: &[Connect], margin: f32) -> Vec<(String, Vec<crate::collide::Tri>)> {
    let mut maps: Vec<&str> = connects.iter().map(|c| c.map.as_str()).collect();
    maps.sort_unstable();
    maps.dedup();
    let mut out = Vec::new();
    for m in maps {
        let areas: Vec<&Connect> = connects.iter().filter(|c| c.map == m).collect();
        let near = |v: &[f32; 3]| {
            areas.iter().any(|c| {
                if c.lift {
                    (0..3).all(|k| v[k] >= c.lo[k] - LIFT_STOP_REACH && v[k] <= c.hi[k] + LIFT_STOP_REACH)
                } else {
                    v[0] >= c.lo[0] - margin && v[0] <= c.hi[0] + margin && v[2] >= c.lo[2] - margin && v[2] <= c.hi[2] + margin
                }
            })
        };
        match (load_collision(vfs, m, true), load_collision(vfs, m, false)) {
            (Ok(low), high) => {
                let tris = low.tris.into_iter().chain(high.map(|h| h.tris).unwrap_or_default()).filter(|t| t.iter().any(near)).collect();
                out.push((m.to_string(), tris));
            }
            (Err(e), _) => crate::logln!("neighbour {m}: no collision ({e})"),
        }
    }
    out
}

/// Floor for the seams two maps' high-detail collisions leave between them. Where the Parish's
/// arch meets Sen's bridge both maps' high-detail collision stop short (z 111.9 and 113.0):
/// a 1.07 m hole only the Parish's low-detail collision covers, and the hero (a 0.4 m capsule,
/// NpcParam hitRadius) fell 2.3 m through it. Returns the map's own low-detail walkable
/// triangles inside a ConnectCollision area where its high-detail `own` collision has no
/// floor, with floor level with them (within 0.35 m, 1.5 m away) both on this map's side and
/// on a neighbour's. 0-14 per map.
pub fn seam_floor(vfs: &Vfs, map: &str, own: &[crate::collide::Tri], connects: &[Connect], neighbors: &[(String, Vec<crate::collide::Tri>)]) -> Vec<crate::collide::Tri> {
    use crate::collide::{Collider, WALKABLE_NY};
    let areas: Vec<&Connect> = connects.iter().filter(|c| !c.lift).collect();
    let inside = |v: &[f32; 3], pad: f32| areas.iter().any(|c| (0..3).all(|k| v[k] >= c.lo[k] - pad && v[k] <= c.hi[k] + pad));
    let Ok(low) = load_collision(vfs, map, true) else { return Vec::new() };
    let near_border = |t: &&crate::collide::Tri| t.iter().any(|v| inside(v, 3.0));
    let mine = Collider::new(own.iter().filter(near_border).copied().collect(), 4.0);
    let theirs = Collider::new(neighbors.iter().flat_map(|n| n.1.iter()).filter(near_border).copied().collect(), 4.0);
    let level_near = |c: &Collider, p: [f32; 3]| {
        [0.75f32, 1.5].iter().any(|&r| {
            (0..8).any(|k| {
                let (s, co) = (k as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                c.ground(p[0] + r * co, p[2] + r * s, p[1] + 0.35, 0.7).is_some()
            })
        })
    };
    low.tris
        .into_iter()
        .filter(|t| {
            let c: [f32; 3] = std::array::from_fn(|j| (t[0][j] + t[1][j] + t[2][j]) / 3.0);
            let (e1, e2): ([f32; 3], [f32; 3]) = (std::array::from_fn(|j| t[1][j] - t[0][j]), std::array::from_fn(|j| t[2][j] - t[0][j]));
            let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            inside(&c, 1.0) && l > 1e-6 && (n[1] / l).abs() >= WALKABLE_NY && mine.ground(c[0], c[2], c[1] + 0.5, 1.0).is_none() && level_near(&mine, c) && level_near(&theirs, c)
        })
        .collect()
}

/// Boss doors that events shut behind the hero, shown as a fog wall instead (an openDS choice):
/// the door stays open, so it need not be reopened after every death.
/// (map, door entity). The fog is an extra object part named [`FOG_DOOR_PREFIX`] + entity.
pub const FOG_DOORS: &[(&str, i32)] = &[("m18_01_00_00", 1811111)];
pub const FOG_DOOR_PREFIX: &str = "fogdoor:";
/// Thickness of a fog door's wall (m).
pub const FOG_DOOR_DEPTH: f32 = 0.3;

/// A fog wall's Havok shape: one box, thin (half thickness <= 0.45 m) and at least 1.5 m wide.
/// How far (m) a mesh object's Havok box may lie outside its mesh's bounds and still collide.
const BOX_SLACK: f32 = 0.5;

/// The bone a Havok box (centre, half extents, model space) rides: the one most vertices
/// inside it (10 cm margin) follow, else the most common one; 255 = none.
fn box_bone(posed: &[([f32; 3], u8)], c: [f32; 3], h: [f32; 3]) -> u8 {
    let mut n = [0u32; 256];
    let inside = posed.iter().filter(|(p, _)| (0..3).all(|k| (p[k] - c[k]).abs() <= h[k] + 0.1));
    let mut any = false;
    for (_, b) in inside {
        n[*b as usize] += 1;
        any = true;
    }
    if !any {
        for (_, b) in posed {
            n[*b as usize] += 1;
        }
    }
    (0..255).max_by_key(|&b| n[b]).filter(|&b| n[b] > 0).map_or(255, |b| b as u8)
}

pub fn is_fog_box(boxes: &[([f32; 3], [f32; 3])]) -> bool {
    let [(_, h)] = boxes else { return false };
    let mut e = *h;
    e.sort_by(f32::total_cmp);
    e[0] <= 0.45 && e[1] >= 0.75
}

/// The shared additive mist material of fog walls.
fn fog_material(scene: &mut Scene, mat_index: &mut HashMap<(String, [Option<usize>; 5], bool), usize>) -> usize {
    *mat_index.entry(("<fog>".to_string(), [None; 5], true)).or_insert_with(|| {
        // Alpha-blended, not additive: additive white vanishes against bright sky behind a gate.
        let info = MatInfo { blend: Blend::Alpha, lit: false, fog_wall: true, ..Default::default() };
        scene.materials.push(SceneMaterial { name: "fog".into(), info, diffuse: None, lightmap: None, normal: None, specular: None, diffuse2: None, two_sided: true });
        scene.materials.len() - 1
    })
}

/// A fog wall surface from world-space triangles.
fn fog_batch(mi: usize, env: usize, tris: &[[[f32; 3]; 3]]) -> Batch {
    let mut bt = Batch::new(mi, env, false, ALL_GROUPS);
    // UVs in metres from the box centre (small numbers: fragment shaders may run at fp16).
    let n = (tris.len() * 3).max(1) as f32;
    let c: [f32; 3] = std::array::from_fn(|k| tris.iter().flatten().map(|v| v[k]).sum::<f32>() / n);
    // The gate's wide horizontal axis (its longest level edge) and half sizes: `uv1` is the
    // position across the gate in -1..1 (x along it, y up), for the soft edges of DS1's mist.
    let mut axis = [1.0f32, 0.0];
    let mut longest = 0.0;
    for t in tris {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (dx, dz) = (b[0] - a[0], b[2] - a[2]);
            let d = dx.hypot(dz);
            if (b[1] - a[1]).abs() < 0.05 && d > longest {
                longest = d;
                axis = [dx / d, dz / d];
            }
        }
    }
    let along = |v: [f32; 3]| (v[0] - c[0]) * axis[0] + (v[2] - c[2]) * axis[1];
    let half_w = tris.iter().flatten().map(|&v| along(v).abs()).fold(1e-3, f32::max);
    let half_h = tris.iter().flatten().map(|v| (v[1] - c[1]).abs()).fold(1e-3, f32::max);
    for t in tris {
        let e1 = [t[1][0] - t[0][0], t[1][1] - t[0][1], t[1][2] - t[0][2]];
        let e2 = [t[2][0] - t[0][0], t[2][1] - t[0][1], t[2][2] - t[0][2]];
        let n = normalize([e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]]);
        for &v in t {
            // Metre-scaled UVs, so the mist drifts at the same scale on every gate.
            let uv = [along(v) * 0.5, (v[1] - c[1]) * 0.5];
            let across = [along(v) / half_w, (v[1] - c[1]) / half_h];
            bt.lod_idx[0].push(bt.verts.len() as u16);
            bt.verts.push(Vertex { pos: v, uv0: uv, uv1: across, nrm: pack_unit(n, 0.0), tan: pack_unit([1.0, 0.0, 0.0], 1.0), uv2: uv, col: [255; 4] });
            for j in 0..3 {
                bt.lo[j] = bt.lo[j].min(v[j]);
                bt.hi[j] = bt.hi[j].max(v[j]);
            }
        }
    }
    bt
}

/// Fog door box filling a closed door's bounds: the door's thin horizontal axis shrunk to
/// [`FOG_DOOR_DEPTH`]. Returns (centre, half extents).
pub fn fog_door_box(lo: [f32; 3], hi: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
    let mut h = [(hi[0] - lo[0]) / 2.0, (hi[1] - lo[1]) / 2.0, (hi[2] - lo[2]) / 2.0];
    let thin = if h[0] < h[2] { 0 } else { 2 };
    h[thin] = FOG_DOOR_DEPTH / 2.0;
    (c, h)
}

/// Adds the fog wall of door `entity` as a new object part (hidden until an event shuts the door).
fn add_fog_door(scene: &mut Scene, mat_index: &mut HashMap<(String, [Option<usize>; 5], bool), usize>, entity: i32) {
    let Some(door) = scene.object_parts.iter().find(|p| p.entity_id == entity) else {
        crate::logln!("fog door {entity}: door not loaded");
        return;
    };
    let env = door.verts.first().map_or(0, |v| scene.batches[v.0].env);
    let (c, h) = fog_door_box(door.lo, door.hi);
    let tris = crate::hkx::box_tris(c, h);
    let mi = fog_material(scene, mat_index);
    let bt = fog_batch(mi, env, &tris);
    let verts = vec![(scene.batches.len(), 0, bt.verts.len() as u32)];
    let (lo, hi) = (bt.lo, bt.hi);
    scene.batches.push(bt);
    let tri0 = scene.tris.len();
    scene.tris.extend(tris);
    scene.object_parts.push(ObjectPart {
        model: "fogdoor".into(),
        name: format!("{FOG_DOOR_PREFIX}{entity}"),
        lo,
        hi,
        verts,
        tris: tri0..scene.tris.len(),
        havok: true,
        entity_id: -1,
        pos: c,
        yaw: 0.0,
        anim: None,
        default_anim: -1,
        place: flver::IDENTITY,
        vert_bones: Vec::new(),
        tri_bones: Vec::new(),
        vert_skin: Vec::new(),
        dummies: Vec::new(),
    });
}

/// Area-averaged normals for meshes without normals. DS1 front faces are clockwise in
/// model space, so the geometric cross product is negated.
fn smooth_normals(pos: &[[f32; 3]], idx: &[u32]) -> Vec<[f32; 3]> {
    let mut n = vec![[0.0f32; 3]; pos.len()];
    for t in idx.chunks_exact(3) {
        let (a, b, c) = (pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]);
        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let f = [u[2] * v[1] - u[1] * v[2], u[0] * v[2] - u[2] * v[0], u[1] * v[0] - u[0] * v[1]];
        for &i in t {
            for k in 0..3 {
                n[i as usize][k] += f[k];
            }
        }
    }
    n.into_iter().map(normalize).collect()
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 1e-12 { [v[0] / l, v[1] / l, v[2] / l] } else { [0.0, 1.0, 0.0] }
}

fn decode_into(out: &mut HashMap<String, dds::Image>, textures: &[tpf::Texture], max_tex: usize, wanted: Option<&HashSet<String>>) {
    for t in textures {
        let key = t.name.to_lowercase();
        if wanted.is_some_and(|w| !w.contains(&key)) || out.contains_key(&key) {
            continue;
        }
        match dds::decode(&t.dds) {
            Ok(img) => {
                out.insert(key, dds::downscale(img, max_tex));
            }
            Err(e) => crate::logln!("texture {} undecodable: {e}", t.name),
        }
    }
}

/// The area a map texture's name places it in (`m10_01_wall_23` -> `m10`), if any.
pub fn texture_area(name: &str) -> Option<&str> {
    let b = name.as_bytes();
    (b.len() > 4 && b[0] == b'm' && b[1].is_ascii_digit() && b[2].is_ascii_digit() && b[3] == b'_').then(|| &name[..3])
}

/// Loads the TPFs of an area (e.g. "m10") into a lowercase-name -> image map, decoding only
/// `wanted` names when given: its texture archives (`{area}_0000`..`_0015`) and its loose
/// `{area}_9999.tpf.dcx`, which holds the area's environment cubes and textures the archives
/// lack (Darkroot's sky and water, the Burg's sludge, ropes and barrels, the Gargoyle's ...).
pub fn load_area_textures(vfs: &Vfs, area: &str, max_tex: usize, wanted: Option<&HashSet<String>>) -> HashMap<String, dds::Image> {
    let mut out = HashMap::new();
    if let Ok(t) = vfs.read(&format!("/map/{area}/{area}_9999.tpf.dcx")).and_then(dcx::maybe_decompress).and_then(|d| tpf::parse(&d)) {
        decode_into(&mut out, &t, max_tex, wanted);
    }
    for i in 0..16 {
        let base = format!("/map/{area}/{area}_{i:04}");
        let (Ok(h), Ok(b)) = (vfs.read(&format!("{base}.tpfbhd")), vfs.read(&format!("{base}.tpfbdt"))) else { continue };
        let Ok(files) = bnd3::parse_split(&h, &b) else {
            crate::logln!("{base}: tpfbhd parse failed");
            continue;
        };
        for f in files {
            if let Some(w) = wanted {
                let stem = f.name.rsplit(['\\', '/']).next().unwrap_or(&f.name).to_lowercase();
                let stem = stem.split('.').next().unwrap_or("");
                if !w.contains(stem) {
                    continue;
                }
            }
            let Ok(data) = dcx::maybe_decompress(f.data) else { continue };
            let Ok(textures) = tpf::parse(&data) else { continue };
            decode_into(&mut out, &textures, max_tex, wanted);
        }
    }
    crate::logln!("{area}: {} textures decoded", out.len());
    out
}

const CACHE_MAGIC: &[u8; 4] = b"ODTC";

fn cache_path(o: &Options, map: &str) -> Option<PathBuf> {
    o.cache_dir.as_ref().map(|d| d.join(format!("{map}_{}.texcache", o.max_tex)))
}

pub fn write_texture_cache(path: &std::path::Path, tex: &HashMap<String, dds::Image>) -> std::io::Result<()> {
    let mut v = CACHE_MAGIC.to_vec();
    v.extend((tex.len() as u32).to_le_bytes());
    for (name, img) in tex {
        v.extend((name.len() as u16).to_le_bytes());
        v.extend(name.as_bytes());
        v.extend((img.w as u32).to_le_bytes());
        v.extend((img.h as u32).to_le_bytes());
        v.extend(&img.rgba);
    }
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, v)?;
    std::fs::rename(tmp, path)
}

pub fn read_texture_cache(path: &std::path::Path) -> Option<HashMap<String, dds::Image>> {
    let d = std::fs::read(path).ok()?;
    if d.get(..4)? != CACHE_MAGIC {
        return None;
    }
    let u32at = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    let n = u32at(4)?;
    let mut o = 8;
    let mut out = HashMap::new();
    for _ in 0..n {
        let l = u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?) as usize;
        let name = String::from_utf8(d.get(o + 2..o + 2 + l)?.to_vec()).ok()?;
        o += 2 + l;
        let (w, h) = (u32at(o)?, u32at(o + 4)?);
        o += 8;
        let rgba = d.get(o..o + w * h * 4)?.to_vec();
        o += w * h * 4;
        out.insert(name, dds::Image { w, h, rgba });
    }
    Some(out)
}

/// One placed model.
struct Inst<'a> {
    model: &'a flver::Model,
    bones: Vec<flver::Affine>,
    part: &'a msb::Part,
    object: bool,
    /// Skinning matrices per FLVER bone for posed skinned meshes (objects with an initial animation).
    skin: Option<Vec<flver::Affine>>,
    /// Havok box shapes of mesh-less objects (fog gates): (centre, half extents).
    boxes: &'a [([f32; 3], [f32; 3])],
}

/// A loaded object model: FLVER, textures, animations and Havok box shapes.
type ObjModel = (flver::Model, Vec<tpf::Texture>, Option<ObjAnim>, Vec<([f32; 3], [f32; 3])>);

/// An object's animation set (corpse poses, doors).
struct ObjAnim {
    skeleton: crate::hkx::Skeleton,
    lib: crate::character::AnimLib,
}

/// Skinning matrices for `model` posed by clip `a00_{id}` at t = 0. `id < 0` falls back to the
/// first clip for models with skinned meshes: their bind pose (a T-pose) is never shown in game.
fn object_pose(model: &flver::Model, anim: &mut ObjAnim, id: i16) -> Option<Vec<flver::Affine>> {
    if !model.meshes.iter().any(|m| m.dynamic && !m.bone_weights.is_empty()) {
        return None;
    }
    let clip = if id >= 0 {
        anim.lib.get(&format!("a00_{id:04}"))
    } else {
        let mut names: Vec<String> = anim.lib.names().cloned().collect();
        names.sort();
        names.first().and_then(|n| anim.lib.get(n))
    }?;
    let mut pose = anim.skeleton.ref_pose.clone();
    anim.lib.clips[clip].sample(0.0, &mut pose);
    let world = crate::anim::world_pose(&anim.skeleton, &pose);
    Some(crate::anim::Binding::new(model, &anim.skeleton).skin(&world))
}

/// Linear-blend skins a vertex position and direction with mesh-local bone slots.
fn skin_vertex(mesh: &flver::Mesh, i: usize, skin: &[flver::Affine], p: [f32; 3], n: [f32; 3]) -> Option<([f32; 3], [f32; 3])> {
    let (ids, w) = (mesh.bone_ids.get(i)?, mesh.bone_weights.get(i)?);
    let total: f32 = w.iter().sum();
    if total <= 1e-6 {
        return None;
    }
    let (mut op, mut on) = ([0.0f32; 3], [0.0f32; 3]);
    for k in 0..4 {
        if w[k] <= 0.0 {
            continue;
        }
        let s = ids[k] as usize;
        let b = if mesh.bone_indices.is_empty() { s as i32 } else { *mesh.bone_indices.get(s)? };
        let m = skin.get(b.max(0) as usize)?;
        let (q, d) = (flver::affine_point(m, p), flver::affine_dir(m, n));
        for j in 0..3 {
            op[j] += q[j] * w[k] / total;
            on[j] += d[j] * w[k] / total;
        }
    }
    Some((op, on))
}

fn load_objbnd(vfs: &Vfs, name: &str) -> Option<ObjModel> {
    let raw = vfs.read(&format!("/obj/{name}.objbnd.dcx")).or_else(|_| vfs.read(&format!("/obj/{name}.objbnd"))).ok()?;
    let files = dcx::maybe_decompress(raw).and_then(|d| bnd3::parse(&d)).ok()?;
    let mut model = None;
    let mut textures = Vec::new();
    let mut anim = None;
    let mut boxes = Vec::new();
    for f in files {
        let lower = f.name.to_lowercase();
        if lower.ends_with(".flver") && model.is_none() {
            match flver::parse(&f.data) {
                Ok(m) => model = Some(m),
                Err(e) => crate::logln!("{name}: {e}"),
            }
        } else if lower.ends_with(".hkx") {
            // The object's own `<name>.hkx`; `<name>_1.hkx` and the like hold a breakable's
            // debris pieces (o1497_1: 29 small boxes), not the intact object.
            let own = lower.rsplit(['\\', '/']).next().is_some_and(|f| f == format!("{}.hkx", name.to_lowercase()));
            if let Some(o) = own.then(|| crate::hkx::parse(&f.data).ok()).flatten().and_then(|h| h.objects(&f.data).ok().map(|o| crate::hkx::read_boxes(&o))) {
                boxes = o;
            }
        } else if lower.ends_with(".tpf") {
            if let Ok(t) = tpf::parse(&f.data) {
                textures.extend(t);
            }
        } else if lower.ends_with(".anibnd") {
            let mut lib = crate::character::AnimLib::default();
            let sk = bnd3::parse(&f.data).ok().and_then(|b| lib.add_bnd(b));
            match sk.map(|d| crate::character::parse_skeleton(&d)) {
                Some(Ok(skeleton)) if !lib.is_empty() => anim = Some(ObjAnim { skeleton, lib }),
                Some(Err(e)) => crate::logln!("{name}: skeleton: {e}"),
                _ => {}
            }
        }
    }
    model.map(|m| (m, textures, anim, boxes))
}

impl Scene {
    /// `map` like "m10_01_00_00".
    pub fn load(vfs: &Vfs, map: &str, opts: &Options) -> Result<Scene> {
        let t0 = std::time::Instant::now();
        let mut layout = msb::parse(&dcx::maybe_decompress(
            vfs.read(&format!("/map/MapStudio/{map}.msb")).or_else(|_| vfs.read(&format!("/map/MapStudio/{map}.msb.dcx")))?,
        )?)?;
        // Havok collision (used at the end) and the ConnectCollisions, read first: the guest
        // lifts are chosen by this map's floor.
        let collision = load_collision_parts(vfs, map, false);
        let (mut guest_events, mut lift_stops) = (Vec::new(), Vec::new());
        if opts.objects {
            if let Ok((c, connects)) = &collision {
                let mut near: Vec<String> = connects.iter().map(|c| c.map.clone()).collect();
                near.sort_unstable();
                near.dedup();
                let (guests, stops) = crate::guest::for_map(vfs, map, &layout, &near, &c.tris);
                for g in &guests {
                    crate::guest::merge(&mut layout, g);
                    guest_events.push(g.events.clone());
                }
                lift_stops = stops;
            }
        }
        let area = map.get(..3).unwrap_or("m10");
        let area_no: u32 = map.get(1..3).and_then(|a| a.parse().ok()).unwrap_or(0);
        let lib = Library::load(vfs);
        let banks = drawparam::Banks::load(vfs, map);

        // Models.
        let mut pieces: HashMap<usize, Option<flver::Model>> = HashMap::new();
        let mut objects: HashMap<usize, Option<ObjModel>> = HashMap::new();
        for part in &layout.parts {
            let Some(mname) = layout.model_name(part) else { continue };
            if part.kind == msb::PART_MAP_PIECE {
                pieces.entry(part.model).or_insert_with(|| {
                    let path = format!("/map/{map}/{mname}A{area_no:02}.flver.dcx");
                    vfs.read(&path)
                        .and_then(dcx::maybe_decompress)
                        .and_then(|d| flver::parse(&d))
                        .map_err(|e| crate::logln!("{path}: {e}"))
                        .ok()
                });
            } else if part.kind == msb::PART_OBJECT && opts.objects {
                objects.entry(part.model).or_insert_with(|| {
                    let r = load_objbnd(vfs, mname);
                    if r.is_none() {
                        crate::logln!("object model {mname}: objbnd missing or unreadable");
                    }
                    r
                });
            }
        }

        // Poses for skinned objects (corpses), shared per (model, animation).
        let mut poses: HashMap<(usize, i16), Option<Vec<flver::Affine>>> = HashMap::new();
        for part in layout.parts.iter().filter(|p| p.kind == msb::PART_OBJECT) {
            if let Some(Some((m, _, Some(a), _))) = objects.get_mut(&part.model) {
                poses.entry((part.model, part.object_anim)).or_insert_with(|| object_pose(m, a, part.object_anim));
            }
        }
        crate::logln!("{map}: {} posed object variants", poses.values().flatten().count());
        // Animations of rigid event objects (entity id > 0), shared per model.
        let mut object_anims: Vec<ObjectAnim> = Vec::new();
        let mut anim_of: HashMap<usize, usize> = HashMap::new();
        for part in layout.parts.iter().filter(|p| p.kind == msb::PART_OBJECT && p.entity_id > 0) {
            if anim_of.contains_key(&part.model) {
                continue;
            }
            // Skinned ones too (corpses that slump when their crate breaks, crows that fly off):
            // their vertices carry `SkinVert`s.
            if let Some(Some((m, _, Some(a), _))) = objects.get_mut(&part.model) {
                if let Some(oa) = ObjectAnim::load(m, a) {
                    anim_of.insert(part.model, object_anims.len());
                    object_anims.push(oa);
                }
            }
        }
        crate::logln!("{map}: {} animated object models", object_anims.len());
        let mut insts: Vec<Inst> = Vec::new();
        for part in &layout.parts {
            let (model, object, boxes) = match part.kind {
                msb::PART_MAP_PIECE => (pieces.get(&part.model).and_then(|m| m.as_ref()), false, &[][..]),
                msb::PART_OBJECT => {
                    let o = objects.get(&part.model).and_then(|m| m.as_ref());
                    (o.map(|m| &m.0), true, o.map_or(&[][..], |m| &m.3[..]))
                }
                _ => (None, false, &[][..]),
            };
            if let Some(model) = model {
                let skin = if object { poses.get(&(part.model, part.object_anim)).cloned().flatten() } else { None };
                insts.push(Inst { model, bones: model.bone_world(), part, object, skin, boxes });
            }
        }

        // Textures needed by the placed models.
        let slots = |m: &flver::Material| -> [Option<String>; 5] {
            [
                m.diffuse_stem(),
                if opts.lightmaps { m.texture_stem("g_Lightmap") } else { None },
                if opts.normal_maps { m.texture_stem("g_Bumpmap") } else { None },
                if opts.specular { m.texture_stem("g_Specular") } else { None },
                m.texture_stem("g_Diffuse_2"),
            ]
        };
        let mut wanted = HashSet::new();
        for i in &insts {
            for m in &i.model.materials {
                wanted.extend(slots(m).into_iter().flatten());
            }
        }
        let cache = cache_path(opts, map);
        let mut tex_by_name = cache.as_deref().and_then(read_texture_cache).unwrap_or_default();
        let from_cache = !tex_by_name.is_empty() && wanted.iter().all(|w| tex_by_name.contains_key(w));
        if from_cache {
            crate::logln!("{map}: {} textures from cache", tex_by_name.len());
        } else {
            tex_by_name = load_area_textures(vfs, area, opts.max_tex, Some(&wanted));
            for o in objects.values().flatten() {
                decode_into(&mut tex_by_name, &o.1, opts.max_tex, Some(&wanted));
            }
            // Pieces that wear another area's textures (Firelink's New Londo lift, Darkroot's
            // Burg walls, Anor Londo's Painted World room): from that area, by the name's prefix.
            let mut others: std::collections::BTreeMap<&str, HashSet<String>> = Default::default();
            for w in wanted.iter().filter(|w| !tex_by_name.contains_key(*w)) {
                if let Some(a) = texture_area(w).filter(|a| *a != area) {
                    others.entry(a).or_default().insert(w.clone());
                }
            }
            for (a, names) in others {
                for (k, img) in load_area_textures(vfs, a, opts.max_tex, Some(&names)) {
                    tex_by_name.entry(k).or_insert(img);
                }
            }
            if let Some(p) = &cache {
                match write_texture_cache(p, &tex_by_name) {
                    Ok(()) => crate::logln!("texture cache written: {}", p.display()),
                    Err(e) => crate::logln!("texture cache {} not written: {e}", p.display()),
                }
            }
        }

        let point_lights: Vec<([f32; 3], drawparam::PointLight)> = layout
            .lights
            .iter()
            .filter_map(|l| Some((layout.regions.get(usize::try_from(l.region).ok()?)?.pos, banks.as_ref()?.point_light(l.point_light)?)))
            .filter(|(_, p)| p.color.iter().any(|&c| c > 0.0))
            .collect();
        crate::logln!("{map}: {} point lights", point_lights.len());
        let shadows = banks.as_ref().map(|b| b.shadows()).unwrap_or_default();
        let scatters = banks.as_ref().map(|b| b.scatters()).unwrap_or_default();
        let mut scene = Scene { object_anims, point_lights, shadows, scatters, ..Scene::default() };
        let mut piece_tris: Vec<[[f32; 3]; 3]> = Vec::new();
        let mut tex_index: HashMap<String, usize> = HashMap::new();
        let mut missing: HashSet<String> = HashSet::new();
        let mut tex = |stem: Option<String>, scene: &mut Scene| -> Option<usize> {
            let s = stem?;
            if let Some(&i) = tex_index.get(&s) {
                return Some(i);
            }
            let Some(img) = tex_by_name.get(&s) else {
                missing.insert(s);
                return None;
            };
            scene.textures.push(img.clone());
            scene.texture_names.push(s.clone());
            tex_index.insert(s, scene.textures.len() - 1);
            Some(scene.textures.len() - 1)
        };
        let mut mat_index: HashMap<(String, [Option<usize>; 5], bool), usize> = HashMap::new();
        let mut env_index: HashMap<(u8, u8, i16, i16), usize> = HashMap::new();
        let mut open: HashMap<(usize, usize, i32, i32, [u32; 4], i64, bool, bool, bool, u8), usize> = HashMap::new();
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        let mut env_toned = |fog: u8, light: u8, tone: i16, tone_map: i16, scene: &mut Scene| -> usize {
            *env_index.entry((fog, light, tone, tone_map)).or_insert_with(|| {
                scene.envs.push(banks.as_ref().map(|b| b.env_toned(fog as i32, light as i32, tone as i32, tone_map as i32)).unwrap_or_default());
                scene.env_keys.push((fog, light, tone, tone_map));
                scene.envs.len() - 1
            })
        };
        let mut env_of = |fog: u8, light: u8, scene: &mut Scene| env_toned(fog, light, -1, -1, scene);

        for inst in &insts {
            let part = inst.part;
            let rot = rotation(part.rot);
            let env = env_of(part.fog_id, part.light_id, &mut scene);
            let xf = |p: [f32; 3]| {
                let q = apply(&rot, [p[0] * part.scale[0], p[1] * part.scale[1], p[2] * part.scale[2]]);
                [q[0] + part.pos[0], q[1] + part.pos[1], q[2] + part.pos[2]]
            };
            if inst.object {
                scene.ladders.extend(ladders_from_dummies(&inst.model.dummies, &xf, &rot));
            }
            let tri0 = scene.tris.len();
            let mut ranges: Vec<(usize, u32, u32)> = Vec::new();
            let anim = inst.object.then(|| anim_of.get(&part.model).copied()).flatten().filter(|_| part.entity_id > 0);
            let (mut vert_bones, mut tri_bones): (Vec<Vec<u8>>, Vec<u8>) = (Vec::new(), Vec::new());
            let mut vert_skin: Vec<Vec<SkinVert>> = Vec::new();
            let (mut olo, mut ohi) = ([f32::MAX; 3], [f32::MIN; 3]);
            // Animated objects: model-space vertices and their bones (which bone a Havok box rides).
            let mut posed_bones: Vec<([f32; 3], u8)> = Vec::new();
            for mesh in &inst.model.meshes {
                if mesh.indices.is_empty() || mesh.positions.is_empty() {
                    continue;
                }
                if mesh.positions.len() > MAX_BATCH_VERTS {
                    crate::logln!("mesh with {} vertices too large for 16-bit batch; skipped", mesh.positions.len());
                    continue;
                }
                let Some(fm) = inst.model.materials.get(mesh.material) else { continue };
                let [d, l, n, s, d2] = slots(fm).map(|x| tex(x, &mut scene));
                let info = lib.info(&fm.mtd);
                let key = (fm.mtd.to_lowercase(), [d, l, n, s, d2], !mesh.cull_backfaces);
                let mi = *mat_index.entry(key).or_insert_with(|| {
                    scene.materials.push(SceneMaterial {
                        name: fm.mtd.rsplit(['\\', '/']).next().unwrap_or(&fm.mtd).to_string(),
                        info,
                        diffuse: d,
                        lightmap: l,
                        normal: n,
                        specular: s,
                        diffuse2: d2,
                        two_sided: !mesh.cull_backfaces,
                    });
                    scene.materials.len() - 1
                });

                let normals = if mesh.normals.is_empty() { smooth_normals(&mesh.positions, &mesh.indices) } else { mesh.normals.clone() };
                let mut verts = Vec::with_capacity(mesh.positions.len());
                let mut vb: Vec<u8> = Vec::new();
                // An animated object's skinned mesh: every vertex with its bind pose and bones.
                let skinned = anim.is_some() && mesh.dynamic && !mesh.bone_weights.is_empty();
                let mut vs: Vec<SkinVert> = Vec::new();
                for (i, p) in mesh.positions.iter().enumerate() {
                    if anim.is_some() {
                        vb.push(inst.model.vertex_bone(mesh, i).map_or(255, |b| b.min(254) as u8));
                    }
                    if skinned {
                        let bind = xf(*p);
                        vs.push(SkinVert::new(inst.model, mesh, i, bind).unwrap_or(SkinVert { pos: bind, bones: [255; 4], w: [0; 4] }));
                    }
                    let bone = inst.model.vertex_bone(mesh, i).map(|b| &inst.bones[b]);
                    let t = mesh.tangents.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 1.0]);
                    let posed = inst.skin.as_deref().filter(|_| mesh.dynamic).and_then(|sk| {
                        let (lp, ln) = skin_vertex(mesh, i, sk, *p, normals[i])?;
                        Some((lp, ln, skin_vertex(mesh, i, sk, *p, [t[0], t[1], t[2]])?.1))
                    });
                    let (lp, ln, lt) = match (posed, bone) {
                        (Some(x), _) => x,
                        (None, Some(b)) => (flver::affine_point(b, *p), flver::affine_dir(b, normals[i]), flver::affine_dir(b, [t[0], t[1], t[2]])),
                        (None, None) => (*p, normals[i], [t[0], t[1], t[2]]),
                    };
                    if let Some(&b) = vb.last().filter(|_| anim.is_some()) {
                        posed_bones.push((lp, b));
                    }
                    let uv0 = mesh.uvs[i];
                    verts.push(Vertex {
                        pos: xf(lp),
                        uv0,
                        // The lightmap's UVs are the last set: the second on `[L]` materials,
                        // the third on two-texture `[ML]` blends (the second is Diffuse_2's).
                        uv1: mesh.uv2.get(i).or(mesh.uv1.get(i)).copied().unwrap_or(uv0),
                        nrm: pack_unit(normalize(apply(&rot, ln)), mesh.colors.get(i).map_or(0.0, |c| c[3] as f32 / 255.0)),
                        tan: pack_unit(normalize(apply(&rot, lt)), if t[3] < 0.0 { -1.0 } else { 1.0 }),
                        uv2: mesh.uv1.get(i).copied().unwrap_or(uv0),
                        col: mesh.colors.get(i).copied().unwrap_or([255; 4]),
                    });
                }

                // Skinned meshes of animated objects don't collide: DS1's corpses, crows and rats
                // ship no Havok collision, and their triangles would stay in the old pose.
                let blocks = matches!(info.blend, Blend::Opaque | Blend::AlphaTest) && !info.sky && !skinned;
                if blocks {
                    let dst = if inst.object { &mut scene.tris } else { &mut piece_tris };
                    for t in mesh.indices.chunks_exact(3) {
                        dst.push([verts[t[0] as usize].pos, verts[t[1] as usize].pos, verts[t[2] as usize].pos]);
                        if anim.is_some() {
                            tri_bones.push(vb[t[0] as usize]);
                        }
                    }
                }
                if !info.sky {
                    for v in &verts {
                        for k in 0..3 {
                            lo[k] = lo[k].min(v.pos[k]);
                            hi[k] = hi[k].max(v.pos[k]);
                        }
                    }
                }

                let (cx, cz) = if info.sky {
                    (i32::MIN, i32::MIN)
                } else {
                    ((part.pos[0] / CHUNK).floor() as i32, (part.pos[2] / CHUNK).floor() as i32)
                };
                // Map pieces keep their draw groups apart, so the hidden ones can be skipped.
                let draw = if inst.object || info.sky { ALL_GROUPS } else { part.draw_groups };
                // Map pieces with an entity id keep their own batches: events show and hide them.
                let ent = if inst.object || part.entity_id <= 0 { 0 } else { part.entity_id as i64 };
                let (casts, receives) = (part.casts_shadow && !info.sky, part.receives_shadow && !info.sky);
                let scatter = part.scatter_id;
                let key = (mi, env, cx, cz, draw, ent, inst.object, casts, receives, scatter);
                let new = |scene: &mut Scene| {
                    scene.batches.push(Batch { part: ent, object: inst.object, casts, receives, scatter, ..Batch::new(mi, env, info.sky, draw) });
                    scene.batches.len() - 1
                };
                let mut bi = match open.get(&key) {
                    Some(&b) => b,
                    None => {
                        let b = new(&mut scene);
                        open.insert(key, b);
                        b
                    }
                };
                if scene.batches[bi].verts.len() + verts.len() > MAX_BATCH_VERTS {
                    bi = new(&mut scene);
                    open.insert(key, bi);
                }
                let b = &mut scene.batches[bi];
                let base = b.verts.len() as u32;
                for v in &verts {
                    for k in 0..3 {
                        b.lo[k] = b.lo[k].min(v.pos[k]);
                        b.hi[k] = b.hi[k].max(v.pos[k]);
                        olo[k] = olo[k].min(v.pos[k]);
                        ohi[k] = ohi[k].max(v.pos[k]);
                    }
                }
                if inst.object {
                    ranges.push((bi, base, verts.len() as u32));
                    if anim.is_some() {
                        vert_bones.push(std::mem::take(&mut vb));
                        vert_skin.push(std::mem::take(&mut vs));
                    }
                }
                b.verts.extend(verts);
                let l1 = mesh.lods.first().unwrap_or(&mesh.indices);
                let l2 = mesh.lods.get(1).unwrap_or(l1);
                b.has_lods |= !mesh.lods.is_empty();
                for (k, list) in [&mesh.indices, l1, l2].into_iter().enumerate() {
                    b.lod_idx[k].extend(list.iter().map(|&i| (base + i) as u16));
                }
            }
            if inst.object && !ranges.is_empty() && !inst.boxes.is_empty() {
                // Objects with meshes and Havok boxes (doors, gates, cell doors): the boxes collide
                // too. Their render triangles are one-sided and barred gates have gaps the
                // collider's rays slip through; a closed box blocks from both sides.
                for &(c, h) in inst.boxes {
                    let tris: Vec<[[f32; 3]; 3]> = crate::hkx::box_tris(c, h).into_iter().map(|t| t.map(xf)).collect();
                    // A box away from its own mesh (a rigid body placed by a transform we don't
                    // read) would be an invisible wall: skip it.
                    let near = (0..3).all(|k| {
                        let (lo, hi) = tris.iter().flatten().fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v[k]), b.max(v[k])));
                        lo <= ohi[k] + BOX_SLACK && hi >= olo[k] - BOX_SLACK
                    });
                    if !near {
                        crate::logln!("{}: Havok box away from the mesh, skipped", part.name);
                        scene.boxes_skipped += 1;
                        continue;
                    }
                    let bone = box_bone(&posed_bones, c, h);
                    for t in tris {
                        scene.tris.push(t);
                        if anim.is_some() {
                            tri_bones.push(bone);
                        }
                    }
                    scene.boxes_added += 1;
                }
            }
            if inst.object && ranges.is_empty() && !inst.boxes.is_empty() {
                // Mesh-less objects with Havok boxes: box collision, and for fog walls an additive
                // "white light" surface standing in for their map SFX. (Objects with meshes collide
                // with their opaque/alpha-tested triangles.) A fog wall is a single thin box (103 in
                // DS1: boss gates, area and online-only boundaries), each its own model (o895x in the
                // Asylum, o14xx in the Burg, ...); many-box ones (the Catacombs' o3901) are not.
                let fog = inst.model.meshes.iter().all(|m| m.indices.is_empty()) && is_fog_box(inst.boxes);
                let mi = fog.then(|| fog_material(&mut scene, &mut mat_index));
                for &(c, h) in inst.boxes {
                    let tris: Vec<[[f32; 3]; 3]> = crate::hkx::box_tris(c, h).into_iter().map(|t| t.map(xf)).collect();
                    for v in tris.iter().flatten() {
                        for k in 0..3 {
                            olo[k] = olo[k].min(v[k]);
                            ohi[k] = ohi[k].max(v[k]);
                        }
                    }
                    if let Some(mi) = mi {
                        let bt = fog_batch(mi, env, &tris);
                        ranges.push((scene.batches.len(), 0, bt.verts.len() as u32));
                        scene.batches.push(bt);
                    }
                    scene.tris.extend(tris);
                }
            }
            if inst.object {
                scene.objects += 1;
                // Mesh-less event objects with dummies are kept too: Sen's arrow slits (o5510)
                // are only a dummy 101 that `ShootBullet` fires from.
                let marker = part.entity_id > 0 && !inst.model.dummies.is_empty();
                if marker && ranges.is_empty() && scene.tris.len() == tri0 {
                    (olo, ohi) = (part.pos, part.pos);
                }
                if !ranges.is_empty() || scene.tris.len() > tri0 || marker {
                    scene.object_parts.push(ObjectPart {
                        model: layout.model_name(part).unwrap_or("").to_lowercase(),
                        name: part.name.clone(),
                        lo: olo,
                        hi: ohi,
                        verts: ranges,
                        tris: tri0..scene.tris.len(),
                        havok: !inst.boxes.is_empty(),
                        entity_id: part.entity_id,
                        pos: part.pos,
                        yaw: part.rot[1].to_radians(),
                        anim,
                        default_anim: part.object_anim,
                        place: std::array::from_fn(|i| [rot[i][0] * part.scale[0], rot[i][1] * part.scale[1], rot[i][2] * part.scale[2], part.pos[i]]),
                        tri_bones: if anim.is_some() { tri_bones.iter().copied().chain(std::iter::repeat(255)).take(scene.tris.len() - tri0).collect() } else { Vec::new() },
                        vert_bones,
                        vert_skin,
                        dummies: if part.entity_id > 0 {
                            let bones = inst.model.bone_world();
                            inst.model
                                .dummies
                                .iter()
                                .map(|d| {
                                    let unit = |f: [f32; 3]| if f.iter().map(|x| x * x).sum::<f32>() > 1e-12 { normalize(f) } else { [0.0, 0.0, 1.0] };
                                    let parent = usize::try_from(d.parent_bone).ok().and_then(|b| bones.get(b));
                                    let (p, f) = parent.map_or((d.position, d.forward), |b| (flver::affine_point(b, d.position), flver::affine_dir(b, d.forward)));
                                    let bone = if d.attach_bone >= 0 { d.attach_bone } else { d.parent_bone };
                                    ObjDummy { id: d.reference_id, pos: xf(p), bone, dir: unit(apply(&rot, f)), local: unit(f) }
                                })
                                .collect()
                        } else {
                            Vec::new()
                        },
                    });
                }
            } else {
                scene.pieces += 1;
            }
        }
        for &(m, e) in FOG_DOORS {
            if map.eq_ignore_ascii_case(m) {
                add_fog_door(&mut scene, &mut mat_index, e);
            }
        }
        for b in &mut scene.batches {
            b.finish();
        }
        // Drop empty batches, keeping object vertex ranges pointing at the right batch.
        let mut remap = Vec::with_capacity(scene.batches.len());
        let mut next = 0;
        for b in &scene.batches {
            remap.push((!b.indices.is_empty()).then(|| {
                next += 1;
                next - 1
            }));
        }
        for o in &mut scene.object_parts {
            if !o.vert_bones.is_empty() {
                o.vert_bones = o.verts.iter().zip(std::mem::take(&mut o.vert_bones)).filter(|((b, _, _), _)| remap[*b].is_some()).map(|(_, v)| v).collect();
            }
            if !o.vert_skin.is_empty() {
                o.vert_skin = o.verts.iter().zip(std::mem::take(&mut o.vert_skin)).filter(|((b, _, _), _)| remap[*b].is_some()).map(|(_, v)| v).collect();
            }
            o.verts = o.verts.iter().filter_map(|&(b, s, n)| Some((remap[b]?, s, n))).collect();
        }
        scene.batches.retain(|b| !b.indices.is_empty());
        // Havok map collision replaces visual map-piece geometry; objects keep visual collision.
        scene.guest_events = guest_events;
        match collision {
            Ok((t, connects)) if !t.tris.is_empty() => {
                let mut near: Vec<String> = connects.iter().map(|c| c.map.clone()).collect();
                near.sort_unstable();
                near.dedup();
                // Collision triangles go after the scene's own (see `hit_groups` below).
                let base = scene.tris.len();
                scene.connects = connects;
                for c in &mut scene.connects {
                    for r in &mut c.own {
                        *r = base + r.start..base + r.end;
                    }
                }
                for p in &lift_stops {
                    scene.connects.extend(near.iter().map(|m| Connect { map: m.clone(), lo: *p, hi: *p, lift: true, groups: ALL_GROUPS, own: Vec::new() }));
                }
                let mut hist: std::collections::BTreeMap<u32, usize> = Default::default();
                for &m in &t.materials {
                    *hist.entry(m).or_default() += 1;
                }
                crate::logln!("{map}: HKX collision {} tris (visual pieces {} unused), hit materials {hist:?}", t.tris.len(), piece_tris.len());
                scene.hkx_collision = true;
                scene.hit_materials = vec![u32::MAX; scene.tris.len()];
                mark_visual_only(&mut scene);
                scene.hit_materials.extend(t.materials);
                let base = scene.tris.len();
                scene.hit_parts = t.parts.into_iter().map(|(e, r)| (e, base + r.start..base + r.end)).collect();
                scene.fall_planes = t.falls;
                scene.fall_parts = t.fall_parts.into_iter().collect();
                scene.hit_groups = t.groups.into_iter().map(|(r, g)| (base + r.start..base + r.end, g)).collect();
                scene.hit_places = t.places;
                scene.hit_cams = t.cams;
                scene.hit_shadows = t.shadows;
                scene.hit_envs = t.draws.iter().map(|&[light, fog, tone, tone_map]| env_toned(fog, light, tone as i16, tone_map as i16, &mut scene)).collect();
                scene.tris.extend(t.tris);
            }
            r => {
                crate::logln!("{map}: no HKX collision ({:?}); using visual mesh", r.err());
                scene.tris.extend(piece_tris);
                scene.hit_materials = vec![u32::MAX; scene.tris.len()];
                mark_visual_only(&mut scene);
            }
        }
        crate::logln!("{map}: {} climbable ladder sides", scene.ladders.len());
        if scene.tris.is_empty() {
            return crate::fmt_err(format!("map {map} produced no geometry"));
        }
        scene.missing_textures = missing.len();
        if !missing.is_empty() {
            let mut m: Vec<_> = missing.into_iter().collect();
            m.sort();
            crate::logln!("{map}: {} textures not found, e.g. {:?}", m.len(), &m[..m.len().min(8)]);
        }
        scene.bounds = (lo, hi);
        let player = layout.parts.iter().find(|p| p.kind == msb::PART_PLAYER);
        scene.spawn = player
            .map(|p| [p.pos[0], p.pos[1] + 1.0, p.pos[2]])
            .unwrap_or([(lo[0] + hi[0]) / 2.0, hi[1] + 5.0, (lo[2] + hi[2]) / 2.0]);
        scene.spawn_yaw = player.map_or(0.0, |p| p.rot[1].to_radians());
        for p in layout.parts.iter().filter(|p| p.kind == msb::PART_ENEMY) {
            let Some(m) = layout.model_name(p) else { continue };
            let m = m.to_lowercase();
            if m.len() == 5 && m.starts_with('c') && m[1..].bytes().all(|b| b.is_ascii_digit()) {
                let data = p.enemy.unwrap_or(crate::msb::EnemyData { think_id: -1, npc_param_id: -1, talk_id: -1, chara_init_id: -1, init_anim: -1, damage_anim: -1 });
                if m == "c0000" && data.chara_init_id < 0 {
                    crate::logln!("{map}: human NPC {} has no CharaInitParam; skipped", p.name);
                    continue;
                }
                scene.enemies.push(EnemySpawn { model: m, name: p.name.clone(), pos: p.pos, yaw: p.rot[1].to_radians(), data, entity_id: p.entity_id });
            }
        }
        scene.regions = layout.regions.clone();
        // Respawn points stand at a region; events name them by their own entity id.
        for &(entity, region) in &layout.spawn_points {
            if let Some(r) = usize::try_from(region).ok().and_then(|i| layout.regions.get(i)) {
                scene.regions.push(msb::Region { name: format!("spawn point {entity}"), entity_id: entity, ..r.clone() });
            }
        }
        scene.sounds = layout.sounds.iter().map(|s| (s.clone(), usize::try_from(s.region).ok().and_then(|i| layout.regions.get(i)).cloned())).collect();
        scene.treasures = layout.treasures.iter().filter_map(|t| {
            let p = layout.parts.get(usize::try_from(t.part).ok()?)?;
            Some((t.clone(), p.name.clone(), p.pos))
        }).collect();
        scene.objacts = layout.objacts.iter().filter_map(|o| Some((o.clone(), layout.parts.get(usize::try_from(o.part).ok()?)?.name.clone()))).collect();
        scene.messages = layout.messages.iter().filter_map(|m| {
            let r = layout.regions.get(usize::try_from(m.region).ok()?)?;
            Some((m.clone(), r.pos, r.rot[1].to_radians()))
        }).collect();
        scene.spawn_env = if scene.envs.is_empty() {
            scene.envs.push(Env::default());
            0
        } else {
            // The environment used by most map-piece geometry near the spawn point.
            let mut votes = vec![0usize; scene.envs.len()];
            for b in scene.batches.iter().filter(|b| !b.sky) {
                let c = b.center();
                let d = ((c[0] - scene.spawn[0]).powi(2) + (c[2] - scene.spawn[2]).powi(2)).sqrt();
                if d < 60.0 {
                    votes[b.env] += b.indices.len();
                }
            }
            votes.iter().enumerate().max_by_key(|x| x.1).map_or(0, |x| x.0)
        };
        crate::logln!(
            "{map}: {} pieces, {} objects, {} batches, {} materials, {} envs, {} tris, {} textures, {:.1}s",
            scene.pieces,
            scene.objects,
            scene.batches.len(),
            scene.materials.len(),
            scene.envs.len(),
            scene.tris.len(),
            scene.textures.len(),
            t0.elapsed().as_secs_f32()
        );
        Ok(scene)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A texture another area's piece wears is looked up in the area its name gives.
    #[test]
    fn texture_names_give_their_area() {
        assert_eq!(texture_area("m10_01_wall_23"), Some("m10"));
        assert_eq!(texture_area("m16_obj_chain"), Some("m16"));
        assert_eq!(texture_area("m12_sky"), Some("m12"));
        assert_eq!(texture_area("c3290_n"), None);
        assert_eq!(texture_area("m1_x"), None);
        assert_eq!(texture_area("m10_"), None);
    }

    #[test]
    fn enemy_only_walls_dont_stop_the_player() {
        assert!(player_blocking(8) && player_blocking(9), "level geometry");
        assert!(!player_blocking(HIT_FILTER_ENEMY_WALL), "Firelink's aqueduct doorway, the Burg's aqueduct end");
        assert!(!player_blocking(HIT_FILTER_LIFT_PAD), "New Londo lift shaft");
    }

    #[test]
    fn fog_walls_are_one_thin_wide_box_and_fog_doors_fill_the_doorway() {
        assert!(is_fog_box(&[([0.0; 3], [1.28, 1.975, 0.025])]), "Burg gate");
        assert!(is_fog_box(&[([0.0; 3], [2.55, 3.57, 0.4019])]), "thick boss gate");
        assert!(!is_fog_box(&[([0.0; 3], [0.2, 0.24, 0.19])]), "small box");
        assert!(!is_fog_box(&[([0.0; 3], [1.0, 1.0, 0.1]), ([1.0; 3], [1.0, 1.0, 0.1])]), "many boxes");
        assert!(!is_fog_box(&[]));
        // A door 2.4 m wide along x, 5 m tall, 0.17 m deep: the fog keeps width and height.
        let (c, h) = fog_door_box([2.0, 198.0, -4.0], [4.4, 203.0, -3.83]);
        assert!((c[0] - 3.2).abs() < 1e-4 && (c[2] + 3.915).abs() < 1e-4);
        assert_eq!(h, [1.2, 2.5, FOG_DOOR_DEPTH / 2.0].map(|v| v as f32));
        // Rotated door (thin along x).
        let (_, h) = fog_door_box([0.0, 0.0, 0.0], [0.2, 4.0, 3.0]);
        assert_eq!((h[0], h[2]), (FOG_DOOR_DEPTH / 2.0, 1.5));
    }

    #[test]
    fn standing_in_picks_neighbour_only_floors() {
        let quad = |x0: f32, x1: f32, y: f32| -> Vec<crate::collide::Tri> {
            vec![[[x0, y, 0.0], [x1, y, 0.0], [x0, y, 4.0]], [[x1, y, 0.0], [x1, y, 4.0], [x0, y, 4.0]]]
        };
        // Own floor x 0..4, neighbour floor x 2..8 (overlapping 2..4), plus a neighbour
        // ceiling far below own ground that must not count.
        let mut tris = quad(0.0, 4.0, 0.0);
        tris.extend(quad(2.0, 8.0, 0.0));
        tris.extend(quad(0.0, 2.0, -0.8));
        let c = crate::collide::Collider::new(tris, 4.0);
        let n = vec![("mB".to_string(), 2..6)];
        assert_eq!(standing_in(&c, 2, &n, [1.0, 0.0, 2.0]), None, "own floor");
        assert_eq!(standing_in(&c, 2, &n, [3.0, 0.0, 2.0]), None, "overlap keeps current map");
        assert_eq!(standing_in(&c, 2, &n, [6.0, 0.0, 2.0]), Some("mB"));
        assert_eq!(standing_in(&c, 2, &n, [10.0, 0.0, 2.0]), None, "no floor");
    }

    #[test]
    fn rotation_identity_and_yaw() {
        let i = rotation([0.0; 3]);
        assert_eq!(apply(&i, [1.0, 2.0, 3.0]), [1.0, 2.0, 3.0]);
        let r = apply(&rotation([0.0, 90.0, 0.0]), [1.0, 0.0, 0.0]);
        assert!((r[0]).abs() < 1e-6 && (r[2] + 1.0).abs() < 1e-6, "{r:?}");
    }

    #[test]
    fn normals_point_up_for_clockwise_floor() {
        let pos = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
        let n = smooth_normals(&pos, &[0, 1, 2]);
        assert!(n[0][1] > 0.99, "{n:?}");
    }

    #[test]
    fn vertex_layout_and_packing() {
        assert_eq!(VERT_BYTES, 48);
        assert_eq!(pack_unit([1.0, -1.0, 0.0], 2.0), [127, -127, 0, 127]);
    }

    #[test]
    fn lod_ranges() {
        let mut b = Batch::new(0, 0, false, ALL_GROUPS);
        b.lod_idx = [vec![0, 1, 2, 2, 1, 3], vec![0, 1, 2], vec![0, 1, 2]];
        b.has_lods = true;
        b.finish();
        assert_eq!(b.lods, [(0, 6), (6, 3), (9, 3)]);
        let mut c = Batch::new(0, 0, false, ALL_GROUPS);
        c.lod_idx = [vec![0, 1, 2], vec![0, 1, 2], vec![0, 1, 2]];
        c.finish();
        assert_eq!((c.indices.len(), c.lods), (3, [(0, 3); 3]));
    }

    #[test]
    fn texture_cache_roundtrip() {
        let dir = std::env::temp_dir().join(format!("opends_cache_test_{}", std::process::id()));
        let p = dir.join("x.texcache");
        let mut m = HashMap::new();
        m.insert("a_d".to_string(), dds::Image { w: 2, h: 1, rgba: vec![1, 2, 3, 4, 5, 6, 7, 8] });
        write_texture_cache(&p, &m).unwrap();
        let r = read_texture_cache(&p).unwrap();
        assert_eq!(r["a_d"].rgba, vec![1, 2, 3, 4, 5, 6, 7, 8]);
        std::fs::write(&p, b"junk").unwrap();
        assert!(read_texture_cache(&p).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
