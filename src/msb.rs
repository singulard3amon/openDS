//! MSB1 map layout (DS1): model list and part placements.
use crate::{fmt_err, Rd, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct ModelRef {
    pub name: String,
    pub kind: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub name: String,
    pub kind: i32,
    pub model: usize,
    pub pos: [f32; 3],
    /// Euler rotation in degrees.
    pub rot: [f32; 3],
    pub scale: [f32; 3],
    /// Draw-group bitmask (128 bits): the groups this part is drawn in. DS1 draws a part when
    /// one of them is among the display groups of the collision the player stands on.
    pub draw_groups: [u32; 4],
    /// Display-group bitmask (128 bits). On a collision part: the groups drawn while the player
    /// stands on it.
    pub disp_groups: [u32; 4],
    /// Entity data: event entity id and DrawParam bank row ids (-1 entity = none).
    pub entity_id: i32,
    pub light_id: u8,
    pub fog_id: u8,
    pub scatter_id: u8,
    /// ToneMapBank and ToneCorrectBank rows (entity data +10, +11): DS1 picks the colour
    /// grading per part, not by the light row.
    pub tone_map_id: u8,
    pub tone_correct_id: u8,
    pub lod_id: u8,
    /// ShadowBank row (entity data +8, after LensFlareBank's +7: the area archives' bank order
    /// Light, Fog, LightScattering, LensFlare, Shadow, Dof, ToneMap, ToneCorrect matches +4..+11).
    pub shadow_id: u8,
    /// Casts a shadow (+15: every enemy and the player, 44% of objects, 3 of 600 map pieces,
    /// whose shadows are baked into their lightmaps) and receives one (+16).
    pub casts_shadow: bool,
    pub receives_shadow: bool,
    /// Enemy/NPC parts only: param references from the type data block.
    pub enemy: Option<EnemyData>,
    /// Object parts only: initial animation id (a00_NNNN in the objbnd anibnd; corpse poses), -1 none.
    pub object_anim: i16,
    /// ConnectCollision parts only: map loaded when standing on this collision
    /// (area, block, 0, 0), e.g. [10, 1, 0, 0] = m10_01_00_00.
    pub connect: Option<[i8; 4]>,
    /// Collision parts only: hit filter id (8 and 9 normal; see `map::player_blocking`).
    pub hit_filter: u8,
    /// Collision parts only: the place name shown on stepping onto it (item FMG 19: 1020
    /// "Firelink Shrine"), -1 none.
    pub place_name: i16,
    /// Collision parts only: the LockCamParam rows of the camera used while standing on it
    /// (type data +0x3C, two i16; -1 = the default row 0). The first is the camera; the second
    /// is set only in Anor Londo (rows 110-113 and 1511, lock-on within 7 m: its dark state's).
    pub lock_cam: [i16; 2],
}

/// MSB1 enemy part type data (offset at entry+0x5C).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EnemyData {
    pub think_id: i32,
    pub npc_param_id: i32,
    pub talk_id: i32,
    pub chara_init_id: i32,
    /// The animation it waits in until disturbed (a mimic's closed chest, a sleeping or sitting
    /// pose), -1 none.
    pub init_anim: i32,
    /// The animation it plays when first hit out of `init_anim`, -1 none.
    pub damage_anim: i32,
}

pub const PART_MAP_PIECE: i32 = 0;
pub const PART_OBJECT: i32 = 1;
pub const PART_ENEMY: i32 = 2;
pub const PART_PLAYER: i32 = 4;
pub const PART_COLLISION: i32 = 5;
pub const PART_CONNECT_COLLISION: i32 = 11;

impl Part {
    /// "m10_01_00_00" for a ConnectCollision target.
    pub fn connect_map(&self) -> Option<String> {
        self.connect.map(|m| format!("m{:02}_{:02}_{:02}_{:02}", m[0], m[1], m[2].max(0), m[3].max(0)))
    }
}

/// Region shape (MSB1 POINT_PARAM_ST). Boxes/cylinders extend upwards from the position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    Point,
    Circle(f32),
    Sphere(f32),
    Cylinder { radius: f32, height: f32 },
    Square { width: f32, depth: f32 },
    Box { width: f32, depth: f32, height: f32 },
}

/// An event region (area/point) referenced by EMEVD entity ids.
#[derive(Debug, Clone, PartialEq)]
pub struct Region {
    pub name: String,
    pub entity_id: i32,
    pub shape: Shape,
    pub pos: [f32; 3],
    /// Euler rotation in degrees.
    pub rot: [f32; 3],
}

impl Region {
    /// Point-in-region test. Points/circles/squares are treated as 2D (any height).
    pub fn contains(&self, p: [f32; 3]) -> bool {
        // Into region space: undo the Y rotation (MSB yaw, degrees).
        let (dx, dy, dz) = (p[0] - self.pos[0], p[1] - self.pos[1], p[2] - self.pos[2]);
        let (s, c) = (-self.rot[1].to_radians()).sin_cos();
        let (lx, lz) = (dx * c + dz * s, -dx * s + dz * c);
        match self.shape {
            Shape::Point => dx * dx + dz * dz < 1.0 && dy.abs() < 2.0,
            Shape::Circle(r) => lx * lx + lz * lz <= r * r,
            Shape::Sphere(r) => dx * dx + dy * dy + dz * dz <= r * r,
            Shape::Cylinder { radius, height } => lx * lx + lz * lz <= radius * radius && dy >= 0.0 && dy <= height,
            Shape::Square { width, depth } => lx.abs() <= width / 2.0 && lz.abs() <= depth / 2.0,
            Shape::Box { width, depth, height } => lx.abs() <= width / 2.0 && lz.abs() <= depth / 2.0 && dy >= 0.0 && dy <= height,
        }
    }
}

/// MSB1 ObjAct event: interacting with object part `part` sets ObjAct flag `entity_id`
/// (`IfObjActEventFlag`). `param_id` -1 means "ObjActParam row = object model number".
#[derive(Debug, Clone, PartialEq)]
pub struct ObjAct {
    pub name: String,
    pub entity_id: i32,
    pub part: i32,
    pub param_id: i16,
    pub state: i16,
    pub flag: i32,
}

/// MSB1 treasure event: item lots placed on a part (corpse/chest).
#[derive(Debug, Clone, PartialEq)]
pub struct Treasure {
    pub name: String,
    pub part: i32,
    pub item_lots: Vec<i32>,
    /// Type data +0x30/+0x31. Start-disabled treasures are only given by events (Firelink's
    /// hidden ones hold every key item and Estus level, to hand back lost key items).
    pub in_chest: bool,
    pub start_disabled: bool,
}

/// MSB1 sound event: a sound placed in a region, `sound_type` picks the FMOD event prefix
/// (`SOUND_PREFIX`); type 6 is map music, 0 ambience. EMEVD `SetMapSoundState` toggles it by
/// `entity_id` (boss tracks are switched off by event 0 and on when the fight starts).
#[derive(Debug, Clone, PartialEq)]
pub struct Sound {
    pub name: String,
    pub entity_id: i32,
    /// Index into `Msb::regions` (-1 none).
    pub region: i32,
    pub sound_type: i32,
    pub sound_id: i32,
}

/// A point light (MSB event type 0): a region where a PointLightBank row shines (torches,
/// candles, the bonfires' glow).
#[derive(Debug, Clone, PartialEq)]
pub struct Light {
    pub name: String,
    /// Index into `Msb::regions` (-1 none).
    pub region: i32,
    /// Row of the area's DrawParam PointLightBank.
    pub point_light: i32,
}

/// FMOD event name prefix per sound type: a(mbience) c(haracter) f(fx) o(bject) p(cutscene)
/// s(fx) m(usic) v(oice) x(floor) b(armour) g(host).
pub const SOUND_PREFIX: &[u8; 11] = b"acfopsmvxbg";
pub const SOUND_BGM: i32 = 6;
pub const SOUND_AMBIENCE: i32 = 0;

impl Sound {
    /// "m100200000" for BGM 100200000.
    pub fn event_name(sound_type: i32, id: i32) -> Option<String> {
        let p = *SOUND_PREFIX.get(usize::try_from(sound_type).ok()?)? as char;
        Some(format!("{p}{id:09}"))
    }
}

#[derive(Debug, Clone, Default)]
pub struct Msb {
    pub models: Vec<ModelRef>,
    pub parts: Vec<Part>,
    pub regions: Vec<Region>,
    pub objacts: Vec<ObjAct>,
    pub treasures: Vec<Treasure>,
    pub sounds: Vec<Sound>,
    pub lights: Vec<Light>,
    /// Respawn points (event type 8): (entity id, index of the region the hero respawns at).
    /// `SetPlayerRespawnPoint` names them.
    pub spawn_points: Vec<(i32, i32)>,
    pub messages: Vec<Message>,
}

/// MSB1 message event (type 6): a message written on the floor (the Asylum's tutorial lines),
/// text `msg_id` of `menu.msgbnd` FMG 2, read at region `region`. A hidden one waits for its
/// script (`SetVisibilityOfMessage`).
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub name: String,
    pub entity_id: i32,
    pub region: i32,
    pub msg_id: i16,
    pub hidden: bool,
}

impl Msb {
    pub fn model_name(&self, p: &Part) -> Option<&str> {
        self.models.get(p.model).map(|m| m.name.as_str())
    }
}

/// Walks the chain of param sections; returns (section name, entry offsets).
fn sections(r: &Rd) -> Result<Vec<(String, Vec<usize>)>> {
    let mut out = Vec::new();
    let mut p = 0usize;
    for _ in 0..16 {
        let name_off = r.u32(p + 4)? as usize;
        let count = r.u32(p + 8)? as usize;
        if count == 0 || count > r.b.len() / 4 {
            return fmt_err("bad MSB section");
        }
        let mut offs = Vec::with_capacity(count - 1);
        for i in 0..count - 1 {
            offs.push(r.u32(p + 12 + i * 4)? as usize);
        }
        let next = r.u32(p + 12 + (count - 1) * 4)? as usize;
        out.push((r.cstr(name_off, false)?, offs));
        if next == 0 {
            break;
        }
        p = next;
    }
    Ok(out)
}

pub fn parse(d: &[u8]) -> Result<Msb> {
    let r = Rd::new(d, false);
    let mut msb = Msb::default();
    let secs = sections(&r)?;
    for (name, offs) in secs {
        match name.as_str() {
            "MODEL_PARAM_ST" => {
                for e in offs {
                    msb.models.push(ModelRef { name: r.cstr(e + r.u32(e)? as usize, false)?, kind: r.i32(e + 4)? });
                }
            }
            "PARTS_PARAM_ST" => {
                for e in offs {
                    let f3 = |o: usize| -> Result<[f32; 3]> { Ok([r.f32(e + o)?, r.f32(e + o + 4)?, r.f32(e + o + 8)?]) };
                    let ent = r.u32(e + 0x58).map(|o| e + o as usize).unwrap_or(0);
                    let ent = if ent > e && ent + 14 <= d.len() { Some(ent) } else { None };
                    let eb = |k: usize| ent.and_then(|x| r.u8(x + k).ok()).unwrap_or(0);
                    let kind = r.i32(e + 4)?;
                    let enemy = if kind == PART_ENEMY {
                        let td = r.u32(e + 0x5c).map(|o| e + o as usize).unwrap_or(0);
                        (td > e && td + 0x1c <= d.len()).then(|| EnemyData {
                            think_id: r.i32(td + 0x08).unwrap_or(-1),
                            npc_param_id: r.i32(td + 0x0c).unwrap_or(-1),
                            talk_id: r.i32(td + 0x10).unwrap_or(-1),
                            chara_init_id: r.i32(td + 0x18).unwrap_or(-1),
                            init_anim: r.i32(td + 0x38).unwrap_or(-1),
                            damage_anim: r.i32(td + 0x3c).unwrap_or(-1),
                        })
                    } else {
                        None
                    };
                    let object_anim = if kind == PART_OBJECT {
                        let td = r.u32(e + 0x5c).map(|o| e + o as usize).unwrap_or(0);
                        if td > e && td + 0x0e <= d.len() { r.u16(td + 0x0c).map_or(-1, |x| x as i16) } else { -1 }
                    } else {
                        -1
                    };
                    // Collision parts: hit filter (type data byte 0): 8/9 normal, 11 enemy-only walls, ...
                    let hit_filter = if kind == PART_COLLISION {
                        let td = r.u32(e + 0x5c).map(|o| e + o as usize).unwrap_or(0);
                        if td > e && td < d.len() { r.u8(td).unwrap_or(8) } else { 8 }
                    } else {
                        0
                    };
                    // Type data +0x24, after the navmesh groups (+0x08) and vagrant ids (+0x18).
                    let place_name = if kind == PART_COLLISION {
                        let td = r.u32(e + 0x5c).map(|o| e + o as usize).unwrap_or(0);
                        if td > e && td + 0x26 <= d.len() { r.u16(td + 0x24).map_or(-1, |x| x as i16) } else { -1 }
                    } else {
                        -1
                    };
                    let lock_cam = if kind == PART_COLLISION {
                        let td = r.u32(e + 0x5c).map(|o| e + o as usize).unwrap_or(0);
                        let i = |o: usize| if td > e && td + o + 2 <= d.len() { r.u16(td + o).map_or(-1, |x| x as i16) } else { -1 };
                        [i(0x3c), i(0x3e)]
                    } else {
                        [-1; 2]
                    };
                    let connect = if kind == PART_CONNECT_COLLISION {
                        let td = r.u32(e + 0x5c).map(|o| e + o as usize).unwrap_or(0);
                        (td > e && td + 8 <= d.len()).then(|| [0, 1, 2, 3].map(|k| r.u8(td + 4 + k).unwrap_or(0) as i8))
                    } else {
                        None
                    };
                    msb.parts.push(Part {
                        name: r.cstr(e + r.u32(e)? as usize, false)?,
                        kind,
                        model: r.u32(e + 0x0c)? as usize,
                        pos: f3(0x14)?,
                        rot: f3(0x20)?,
                        scale: f3(0x2c)?,
                        draw_groups: [r.u32(e + 0x38)?, r.u32(e + 0x3c)?, r.u32(e + 0x40)?, r.u32(e + 0x44)?],
                        disp_groups: [r.u32(e + 0x48)?, r.u32(e + 0x4c)?, r.u32(e + 0x50)?, r.u32(e + 0x54)?],
                        entity_id: ent.and_then(|x| r.i32(x).ok()).unwrap_or(-1),
                        light_id: eb(4),
                        fog_id: eb(5),
                        scatter_id: eb(6),
                        tone_map_id: eb(10),
                        tone_correct_id: eb(11),
                        lod_id: eb(13),
                        shadow_id: eb(8),
                        casts_shadow: eb(15) != 0,
                        receives_shadow: eb(16) != 0,
                        enemy,
                        object_anim,
                        connect,
                        hit_filter,
                        place_name,
                        lock_cam,
                    });
                }
            }
            "POINT_PARAM_ST" => {
                for e in offs {
                    // Kept even with an unreadable name: events refer to regions by index.
                    let name = r.u32(e).and_then(|o| r.cstr(e + o as usize, false)).unwrap_or_default();
                    let f3 = |o: usize| -> Result<[f32; 3]> { Ok([r.f32(e + o)?, r.f32(e + o + 4)?, r.f32(e + o + 8)?]) };
                    let so = e + r.u32(e + 0x30)? as usize;
                    let sf = |k: usize| r.f32(so + k * 4).unwrap_or(0.0);
                    let shape = match r.u32(e + 0x0c)? {
                        1 => Shape::Circle(sf(0)),
                        2 => Shape::Sphere(sf(0)),
                        3 => Shape::Cylinder { radius: sf(0), height: sf(1) },
                        4 => Shape::Square { width: sf(0), depth: sf(1) },
                        5 => Shape::Box { width: sf(0), depth: sf(1), height: sf(2) },
                        _ => Shape::Point,
                    };
                    let eo = r.u32(e + 0x34)? as usize;
                    let entity_id = if eo > 0 { r.i32(e + eo).unwrap_or(-1) } else { -1 };
                    msb.regions.push(Region { name, entity_id, shape, pos: f3(0x10)?, rot: f3(0x1c)? });
                }
            }
            "EVENT_PARAM_ST" => {
                for e in offs {
                    let name = r.u32(e).and_then(|o| r.cstr(e + o as usize, false)).unwrap_or_default();
                    let td = e + r.u32(e + 0x14)? as usize;
                    match r.u32(e + 8)? {
                        0 => {
                            let b = e + r.u32(e + 0x10)? as usize;
                            msb.lights.push(Light { name, region: r.i32(b + 4)?, point_light: r.i32(td)? });
                        }
                        1 => {
                            // Common data (+0x10): part index, region index, entity id.
                            let b = e + r.u32(e + 0x10)? as usize;
                            msb.sounds.push(Sound { name, entity_id: r.i32(b + 8)?, region: r.i32(b + 4)?, sound_type: r.i32(td)?, sound_id: r.i32(td + 4)? });
                        }
                        8 => {
                            let b = e + r.u32(e + 0x10)? as usize;
                            msb.spawn_points.push((r.i32(b + 8)?, r.i32(td)?));
                        }
                        6 => {
                            let b = e + r.u32(e + 0x10)? as usize;
                            msb.messages.push(Message { name, entity_id: r.i32(b + 8)?, region: r.i32(b + 4)?, msg_id: r.u16(td)? as i16, hidden: r.u8(td + 4)? != 0 });
                        }
                        7 => msb.objacts.push(ObjAct {
                            name,
                            entity_id: r.i32(td)?,
                            part: r.i32(td + 4)?,
                            param_id: r.u16(td + 8)? as i16,
                            state: r.u16(td + 10)? as i16,
                            flag: r.i32(td + 12)?,
                        }),
                        4 => msb.treasures.push(Treasure {
                            name,
                            // Type data: 0, part index, then 5 x (item lot, -1).
                            part: r.i32(td + 4)?,
                            item_lots: (0..5).filter_map(|k| r.i32(td + 8 + k * 8).ok()).filter(|&l| l > 0).collect(),
                            in_chest: r.u8(td + 0x30).is_ok_and(|b| b != 0),
                            start_disabled: r.u8(td + 0x31).is_ok_and(|b| b != 0),
                        }),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    if msb.models.is_empty() {
        return fmt_err("MSB has no models");
    }
    Ok(msb)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(v: &mut Vec<u8>, x: u32) {
        v.extend_from_slice(&x.to_le_bytes());
    }

    /// Two sections: one model "m1B0", one part referencing it.
    fn build() -> Vec<u8> {
        let mut v = Vec::new();
        // section 0 header at 0: version, nameOff, count(2), entry, next
        for x in [0u32, 0x100, 2, 0x140, 0x60] {
            put(&mut v, x);
        }
        v.resize(0x60, 0);
        for x in [0u32, 0x110, 2, 0x180, 0] {
            put(&mut v, x);
        }
        v.resize(0x100, 0);
        v.extend_from_slice(b"MODEL_PARAM_ST\0\0");
        v.resize(0x110, 0);
        v.extend_from_slice(b"PARTS_PARAM_ST\0\0");
        v.resize(0x220, 0);
        // model entry @0x140, name at +0x20
        v[0x140..0x144].copy_from_slice(&0x20u32.to_le_bytes());
        v[0x160..0x165].copy_from_slice(b"m1B0\0");
        // part entry @0x180, name at +0x68
        v[0x180..0x184].copy_from_slice(&0x68u32.to_le_bytes());
        for (i, f) in [1.0f32, 2.0, 3.0, 0.0, 90.0, 0.0, 1.0, 1.0, 1.0].iter().enumerate() {
            v[0x180 + 0x14 + i * 4..0x180 + 0x18 + i * 4].copy_from_slice(&f.to_le_bytes());
        }
        v[0x1e8..0x1ed].copy_from_slice(b"m1B0\0");
        // entity data @0x1f0: entity id 1234, lightID 7, fogID 3
        v[0x1d8..0x1dc].copy_from_slice(&0x70u32.to_le_bytes());
        v[0x1f0..0x1f4].copy_from_slice(&1234i32.to_le_bytes());
        v[0x1f4] = 7;
        v[0x1f5] = 3;
        v
    }

    #[test]
    fn parses_sections() {
        let m = parse(&build()).unwrap();
        assert_eq!(m.models, vec![ModelRef { name: "m1B0".into(), kind: 0 }]);
        assert_eq!(m.parts.len(), 1);
        assert_eq!(m.parts[0].pos, [1.0, 2.0, 3.0]);
        assert_eq!(m.parts[0].rot[1], 90.0);
        assert_eq!(m.model_name(&m.parts[0]), Some("m1B0"));
        assert_eq!((m.parts[0].entity_id, m.parts[0].light_id, m.parts[0].fog_id), (1234, 7, 3));
        assert_eq!(m.parts[0].enemy, None);
    }

    #[test]
    fn parses_enemy_type_data() {
        let mut v = build();
        v[0x184..0x188].copy_from_slice(&PART_ENEMY.to_le_bytes());
        v[0x1dc..0x1e0].copy_from_slice(&0x90u32.to_le_bytes());
        v.resize(0x240, 0);
        for (k, x) in [0i32, 0, 6000, 6001, 101600, 0, 6002].iter().enumerate() {
            v[0x210 + k * 4..0x214 + k * 4].copy_from_slice(&x.to_le_bytes());
        }
        let m = parse(&v).unwrap();
        assert_eq!(m.parts[0].enemy, Some(EnemyData { think_id: 6000, npc_param_id: 6001, talk_id: 101600, chara_init_id: 6002, init_anim: -1, damage_anim: -1 }));
        assert_eq!(m.parts[0].object_anim, -1);
    }

    #[test]
    fn parses_object_initial_animation() {
        let mut v = build();
        v[0x184..0x188].copy_from_slice(&PART_OBJECT.to_le_bytes());
        v[0x1dc..0x1e0].copy_from_slice(&0x90u32.to_le_bytes());
        v.resize(0x240, 0);
        v[0x21c..0x21e].copy_from_slice(&21i16.to_le_bytes());
        assert_eq!(parse(&v).unwrap().parts[0].object_anim, 21);
    }

    #[test]
    fn region_contains_respects_shape_and_yaw() {
        let r = Region { name: "b".into(), entity_id: 1, shape: Shape::Box { width: 2.0, depth: 10.0, height: 3.0 }, pos: [0.0; 3], rot: [0.0, 90.0, 0.0] };
        // Rotated 90 degrees: the long side lies along X.
        assert!(r.contains([4.0, 1.0, 0.0]));
        assert!(!r.contains([0.0, 1.0, 4.0]));
        assert!(!r.contains([4.0, 4.0, 0.0]));
        let c = Region { shape: Shape::Cylinder { radius: 1.0, height: 2.0 }, rot: [0.0; 3], ..r.clone() };
        assert!(c.contains([0.5, 1.0, 0.5]));
        assert!(!c.contains([0.5, -1.0, 0.5]));
        let s = Region { shape: Shape::Sphere(2.0), ..r };
        assert!(s.contains([0.0, 1.9, 0.0]) && !s.contains([1.5, 1.5, 0.0]));
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse(&[0u8; 16]).is_err());
        assert!(parse(b"").is_err());
    }
}

