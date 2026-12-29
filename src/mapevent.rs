//! World bindings for the EMEVD interpreter: entity lookup (hero 10000, NPCs,
//! objects, regions), ObjAct doors/levers, bonfires, fog-gate walks, boss bars and on-screen
//! messages. GL-free: the player applies `Host::dirty` object changes to vertex buffers and
//! collision, and draws `Host::ui`.
use crate::event::{compare, Arg, World as EventWorld};
use crate::game::World;
use crate::gameparam::GameParams;
use crate::map::{ObjectPart, Scene};
use crate::msb::Region;
use crate::talk::Flags;
use std::collections::{HashMap, HashSet};

pub const PLAYER: i64 = 10000;

/// Whether an EMEVD team type fights the player (None: 0, the character's own default).
/// 3 black phantom, 6 enemy, 7 strong enemy, 9 hostile ally (an NPC you hit), 11, 13 intruder;
/// 1 human, 2 white phantom, 8 ally, 12 fighting ally, 14 neutral, 15 charmed do not.
pub fn team_hostile(team: i64) -> Option<bool> {
    match team {
        0 => None,
        3 | 6 | 7 | 9 | 11 | 13 => Some(true),
        _ => Some(false),
    }
}
/// Fog-gate walk animation: the hero passes through the fog.
pub const ANIM_FOG_WALK: i64 = 7410;
use crate::actor::FOG_WALK_DIST;
/// Distance (m) from an ObjAct object's bounds at which "Open"/"Pull lever" is offered.
const OBJACT_DIST: f32 = 1.2;
const MESSAGE_TIME: f32 = 3.0;
const BANNER_TIME: f32 = 3.5;
const DOOR_OPEN_TIME: f32 = 1.2;
/// The longest step (m) between two frames that still counts as a fall through a fall-death
/// plane: a falling body covers about 2 m a frame at most; a warp jumps further.
const FALL_STEP_MAX: f32 = 6.0;

/// Prompt shown at the bottom of the screen: an FMG message id or a built-in text.
#[derive(Debug, Clone, PartialEq)]
pub enum Prompt {
    Msg(i64),
    /// A floor message's text (`menu.msgbnd` FMG 2).
    Floor(i64),
    Text(&'static str),
    Owned(String),
    /// An event message whose `<?joinName?>` / `<?deadName?>` tag is this name ("Phantom
    /// <?joinName?> summoned").
    Named(i64, String),
}

#[derive(Debug, Clone, Default)]
pub struct Ui {
    /// Interaction prompt available this frame (nearest wins).
    pub prompt: Option<Prompt>,
    prompt_dist: f32,
    /// Timed messages: (text, remaining seconds).
    pub messages: Vec<(Prompt, f32)>,
    /// Banner type (13 Bonfire Lit, 1 Victory Achieved, ...) and remaining seconds.
    pub banner: Option<(i64, f32)>,
    /// The place the hero is in (place name id, item FMG 19), and its name's banner: the id
    /// and seconds since it began (DS1 names a place on stepping into it).
    pub place: Option<i32>,
    pub place_banner: Option<(i32, f32)>,
    /// Set by a death's reload or a respawn in another map: the next place the hero stands in
    /// is taken without its banner (DS1 shows no name after a respawn).
    pub quiet_place: bool,
    /// Active boss health bars: (character entity, name message id).
    pub boss_bars: Vec<(i64, i64)>,
    /// The items just obtained, one row each (menu.drb F25: icon, name, count), up until the
    /// action button closes them (checked in the original: it closes when you press;
    /// the recordings' boxes go within 1-2 s because the player pressed), and for how long
    /// they have been up (the "OK" guide joins them a moment later). Part 1 6:09-6:10, 8:59,
    /// 9:03 and 9:32: "Dungeon Cell Key 1", "Estus Flask 5", "Pyromancy Flame 1" alone, then
    /// "(A):OK" under them.
    pub got: Vec<crate::inventory::Item>,
    pub got_time: f32,
}

/// The area-name banner (menu.drb F23_MapName) fades in, holds and fades out: part 1, "Northern
/// Undead Asylum" at 6:08.8-6:09.6, full to 6:11.4, gone by 6:11.8.
pub const PLACE_IN: f32 = 0.8;
pub const PLACE_HOLD: f32 = 1.8;
pub const PLACE_OUT: f32 = 0.5;

/// The place a collision part names, from its MSB place name id in map (area, block), given
/// the place the hero is in (`now`): a positive id is its own; -1 keeps the place, and names
/// the map's own only on the first ground in a map (m18_01 is all -1: 1810 "Northern Undead
/// Asylum"), since half the Burg's parts are -1 between its 1010 and the Parish's 1011
/// ground, and reading them as the map's own would flash "Undead Burg" on a walk through
/// the Parish; another negative id (the Burg's -1011 by the Parish, Izalith's -1411) keeps the
/// place too. [?] That reading of -1 and the negative ids is ours.
pub fn place_of(id: i16, map: (i64, i64), now: Option<i32>) -> Option<i32> {
    match id {
        -1 if now.is_none() => Some((map.0 * 100 + map.1 * 10) as i32),
        i if i < 0 => None,
        i => Some(i as i32),
    }
}

/// Opacity of the area-name banner `t` seconds after it began, `None` once it is over.
pub fn place_alpha(t: f32) -> Option<f32> {
    if t < PLACE_IN {
        Some(t / PLACE_IN)
    } else if t < PLACE_IN + PLACE_HOLD {
        Some(1.0)
    } else if t < PLACE_IN + PLACE_HOLD + PLACE_OUT {
        Some(1.0 - (t - PLACE_IN - PLACE_HOLD) / PLACE_OUT)
    } else {
        None
    }
}

/// Seconds before the item box's "OK" guide shows (part 1, 9:32.4 -> 9:32.8).
pub const GOT_OK_DELAY: f32 = 0.4;

/// What DS1's one band at the foot of the screen (menu.drb F03) holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Band<'a> {
    /// The item box's "OK" (the action button closes it).
    Ok,
    /// The latest event message ("Used Dungeon Cell Key", part 1 6:07).
    Message(&'a Prompt),
    /// The action prompt ("Read message", 6:13), with the action button.
    Action(&'a Prompt),
}

impl Ui {
    fn offer(&mut self, p: Prompt, dist: f32) {
        if self.prompt.is_none() || dist < self.prompt_dist {
            self.prompt = Some(p);
            self.prompt_dist = dist;
        }
    }

    pub fn message(&mut self, p: Prompt) {
        self.messages.retain(|m| m.0 != p);
        self.messages.push((p, MESSAGE_TIME));
    }

    /// The band's text: the item box's "OK" once it has been up a moment (nothing before),
    /// else the latest event message, else the action prompt (when `prompts` allows it: no
    /// menu or talk over the world). Floor messages show elsewhere.
    pub fn band(&self, prompts: bool) -> Option<Band<'_>> {
        if !self.got.is_empty() {
            return (self.got_time >= GOT_OK_DELAY).then_some(Band::Ok);
        }
        if let Some((m, _)) = self.messages.iter().rev().find(|m| !matches!(m.0, Prompt::Floor(_))) {
            return Some(Band::Message(m));
        }
        self.prompt.as_ref().filter(|_| prompts).map(Band::Action)
    }
}

/// English banner text.
pub fn banner_text(kind: i64) -> &'static str {
    match kind {
        1 => "VICTORY ACHIEVED",
        2 => "YOU DIED",
        3 => "HUMANITY RESTORED",
        5 => "TARGET DESTROYED",
        13 => "BONFIRE LIT",
        14 => "HUMANITY ACQUIRED",
        _ => "",
    }
}

/// An interactive object (door, lever, chest) from an MSB ObjAct event.
#[derive(Debug, Clone)]
pub struct ObjAct {
    pub entity: i64,
    pub object: usize,
    pub msg: i64,
    pub fail_msg: i64,
    /// Key item (goods id) required unless `pass_flag` is on.
    pub key: Option<i64>,
    pub pass_flag: i64,
    /// Object animation played when used (ObjActParam objAnimId; -1 = swing open).
    pub anim: i64,
    /// The hero's move when he uses it (ObjActParam playerAnimId: chests 7521, doors 7110,
    /// levers 8000; -1 none).
    pub player_anim: i64,
    /// MSB ObjAct state and its flag: 1 (doors) sets the flag when used, and the door stays
    /// open on later loads; 2 (levers worked both ways: the Burg's gate by the church) flips it
    /// on every use, and the scripts read it to raise or lower what the lever works.
    pub state: i16,
    pub flag: i64,
    pub enabled: bool,
    /// Activated and not yet consumed by `IfObjActEventFlag`.
    pub pending: bool,
    pub used: bool,
}

/// An MSB treasure: item lots picked up at a part (corpse, chest, ...). Chest treasures
/// (`object` is an ObjAct part) become available once the chest was opened.
#[derive(Debug, Clone)]
pub struct Treasure {
    pub lots: Vec<i64>,
    pub pos: [f32; 3],
    pub object: Option<usize>,
    /// The object part the treasure lies on (a corpse, a chest), when loaded.
    pub part: Option<usize>,
    /// Disabled by `SetObjectTreasureState`.
    pub disabled: bool,
}

const PICKUP_DIST: f32 = 1.5;

/// A message written on the floor (MSB message event): the Asylum's tutorial lines ("<?cancel?> :
/// Backstep"), read with the action button. Hidden ones need Seek Guidance (offline: never)
/// unless a script shows them (`SetVisibilityOfMessage`: the Asylum's class hints).
#[derive(Debug, Clone, PartialEq)]
pub struct FloorMessage {
    pub entity: i64,
    pub msg: i64,
    pub pos: [f32; 3],
    pub yaw: f32,
    pub visible: bool,
}

/// "Read message" (event text, FMG 30).
pub const MSG_READ_MESSAGE: i64 = 50000210;
/// How near (m) the hero reads a floor message.
pub const READ_DIST: f32 = 1.5;
/// Object clips this short (s) are a held pose, not motion.
const POSE_CLIP: f32 = 0.05;
/// A summon sign's reach (m) and the event messages around it (event text FMG): "Phantom
/// Sign" (the prompt), "Summon this phantom?", "Summoning phantom...", "Phantom <?joinName?>
/// summoned", "Phantom <?deadName?> was vanquished".
const SIGN_DIST: f32 = 1.3;
pub const MSG_SIGN: i64 = 140000;
pub const MSG_SIGN_ASK: i64 = 140001;
const MSG_SUMMONING: i64 = 140010;
const MSG_SUMMONED: i64 = 140030;
const MSG_VANQUISHED: i64 = 140180;
/// Seconds from "Summoning phantom..." to the phantom rising at the sign.
pub const SUMMON_TIME: f32 = 3.0;
/// An enemy engaged with the hero this near puts the bonfires out of use (m). DS1's exact rule
/// is unknown; the wikis only say "nearby".
const BONFIRE_ENEMY_DIST: f32 = 20.0;

/// An NPC summon sign (EMEVD PlaceNpcSummonSign): touched by a human hero, it summons `npc`
/// as a phantom on his side, rising at the sign (`at`, the spawn point region). The scripts
/// watch `summon_flag` (set as it arrives: Solaire then follows through the Bell Gargoyles'
/// fog, m10_01 11015101) and `dismiss_flag` (set when it leaves).
#[derive(Debug, Clone, PartialEq)]
pub struct SummonSign {
    pub npc: i64,
    pub at: [f32; 3],
    pub summon_flag: i64,
    pub dismiss_flag: i64,
    /// signType: 0 white (a phantom on the hero's side), others red.
    pub kind: i64,
}

/// A summoned phantom's display name: the NPC name FMG row its entity / 10 names (Knight
/// Lautrec 6590 -> 659, Iron Tarkus, Witch Beatrice...); Solaire's phantoms (654x) use 600.
pub fn phantom_name(w: &World, npc: i64) -> String {
    let id = if npc / 10 == 654 { 600 } else { npc / 10 };
    w.names.npc(id).map_or_else(|| "phantom".to_string(), str::to_string)
}

#[derive(Debug, Clone)]
pub struct Bonfire {
    pub flag: i64,
    pub object: usize,
    pub dist: f32,
    /// Standard kindling level (`RegisterBonfire`): 0, 10, 20 or 30, for 5, 10, 15 or 20 Estus.
    /// Firelink Shrine's is 10 from the start (the reference walkthrough, part 1, 13:01: 10 Estus).
    pub kindle: i64,
}

/// The bonfire menu's Kindle at the bonfire the hero rests at: spends a humanity, raises the
/// kindling and refills the flask to the new count at once.
pub fn kindle(w: &mut World, host: &Host) -> Result<i64, crate::progress::KindleError> {
    let b = host.resting_at.and_then(|k| host.bonfires.get(k)).ok_or(crate::progress::KindleError::Full)?;
    let rite = w.inventory.count(crate::inventory::ItemKind::Goods, crate::progress::RITE_OF_KINDLING) > 0;
    let level = w.progress.kindle(b.flag, b.kindle, rite)?;
    if let Some((_, h)) = &mut w.hero {
        if h.estus.max > 0 {
            h.estus.max = kindled_estus(level);
            h.estus.refill();
        }
    }
    Ok(level)
}

/// Estus charges a rest at a bonfire of kindling level `kindle` (0, 10, 20, 30) gives.
pub fn kindled_estus(kindle: i64) -> u32 {
    crate::actor::ESTUS_MAX * (1 + (kindle / 10).clamp(0, 3) as u32)
}

/// Visual state of a placed object driven by events.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ObjVis {
    pub hidden: bool,
    /// Door swing: (hinge, signed final angle, progress 0..1). Fallback for objects without
    /// animation data.
    pub door: Option<([f32; 3], f32, f32)>,
    /// Playing (or finished) object animation.
    pub anim: Option<ObjAnimState>,
}

/// An object animation (`a00_{clip}`) at time `t`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ObjAnimState {
    pub clip: i32,
    pub t: f32,
    pub looping: bool,
}

/// `CreateDamagingObject`: a damage sphere riding on an animated object (the Asylum boulder).
/// It hits the hero and breakable objects once each until its lifespan runs out.
#[derive(Debug, Clone)]
pub struct Damager {
    pub obj: usize,
    /// The object's dummy poly it strikes from, carried by the animation (o5000's blade tip
    /// 101); -1: the object's centre.
    pub dummy: i16,
    pub radius: f32,
    /// Seconds left; a script's lifespan 0 never runs out (Sen's blades swing for good).
    pub life: f32,
    /// Seconds before it can hit the hero again (`repetitionTime`); 0: once.
    pub repeat: f32,
    pub atk: crate::combat::Attack,
    /// Seconds until it can hit the hero again (infinite once a one-hit damager has struck).
    cooldown: f32,
    hit_breakables: HashSet<usize>,
    /// Where it struck from last frame: its motion is the way it knocks the hero.
    last: Option<[f32; 3]>,
}

impl Damager {
    pub fn new(obj: usize, dummy: i16, radius: f32, lifespan: f32, repeat: f32, atk: crate::combat::Attack) -> Damager {
        let life = if lifespan > 0.0 { lifespan } else { f32::INFINITY };
        Damager { obj, dummy, radius, life, repeat, atk, cooldown: 0.0, hit_breakables: HashSet::new(), last: None }
    }
}

/// A boss door shown as a fog wall instead of shutting (`map::FOG_DOORS`, an openDS choice):
/// the door stays open, the fog blocks the doorway while the fight is on.
#[derive(Debug, Clone)]
pub struct FogDoor {
    /// Object parts of the door and of its fog wall.
    pub door: usize,
    pub fog: usize,
    /// Shut by an event and not reopened since: after a death the fog comes back once the hero
    /// walks through the doorway again.
    pub armed: bool,
    /// Side of the doorway (+1/-1 along its thin axis) the hero stood on when it shut; 0 unknown.
    pub inside: f32,
}

/// Door animations that fog doors replace / that clear them.
pub const FOG_DOOR_CLOSE: i32 = 3;
pub const FOG_DOOR_OPEN: i32 = 1;
/// How far (m) past the doorway the hero must be before a re-armed fog wall rises behind him.
pub const FOG_DOOR_REARM: f32 = 2.0;

/// Per-map event-side state.
#[derive(Default)]
pub struct Host {
    /// Map pieces hidden by EMEVD `ActivateMapPart` (entity ids): Anor Londo's dark sky,
    /// New Londo's water levels.
    pub parts_off: HashSet<i64>,
    /// DrawParam bank slot set by `SetAreaDrawParamBankSlotIndex` (0 at load).
    pub drawparam_slot: u8,
    /// Cutscenes the scripts asked for, in order: (id, map it plays in when it comes with a warp
    /// to another map). The game plays them (`remo`), the warp waits for this map's ones.
    pub cutscenes: Vec<(i64, Option<String>)>,
    pub regions: HashMap<i64, Region>,
    /// Object entity id -> index into `Scene::object_parts`.
    pub objects: HashMap<i64, usize>,
    /// Placement and bounds of every object part.
    pub parts: Vec<([f32; 3], [f32; 3], [f32; 3])>,
    pub vis: Vec<ObjVis>,
    /// Objects whose vertices must be re-uploaded / whose collision must follow `vis`.
    pub dirty: HashSet<usize>,
    /// Animations of the map's event objects and, per object part, (animation, placement).
    pub anims: Vec<crate::map::ObjectAnim>,
    pub obj_anim: Vec<Option<(usize, crate::flver::Affine)>>,
    /// Per object part: the bone most of its vertices follow (where a damage object rides).
    pub anim_bone: Vec<u8>,
    /// Per skinned animated object part: its bind-pose centre on its weightiest bone (where
    /// [`Host::object_center`] follows a corpse or a crow).
    pub skin_anchor: Vec<Option<crate::map::SkinVert>>,
    /// Per object part: its dummy polys in world space (event objects only).
    pub dummies: Vec<Vec<crate::map::ObjDummy>>,
    pub damagers: Vec<Damager>,
    pub objacts: Vec<ObjAct>,
    pub bonfires: Vec<Bonfire>,
    /// The bonfire the hero sits at (index into `bonfires`), for its menu's Kindle.
    pub resting_at: Option<usize>,
    pub treasures: Vec<Treasure>,
    pub floor_messages: Vec<FloorMessage>,
    pub ui: Ui,
    pub map: (i64, i64),
    /// Interact pressed this frame and not yet used.
    pub interact: bool,
    /// Set when the hero rests at a bonfire (the caller reloads events).
    pub rested: bool,
    /// Pending `WarpPlayer`: (map name, destination region entity).
    pub warp: Option<(String, i64)>,
    pub frame: u64,
    /// Event-switchable collision parts: entity -> range of collision triangles.
    pub hits: HashMap<i64, std::ops::Range<usize>>,
    /// Collision parts switched off by `ActivateHit(.., 0)`.
    pub hits_off: HashSet<i64>,
    /// Collision parts switched on or off since the caller last synced its collider.
    pub hits_dirty: Vec<i64>,
    /// DS1's fall-death planes ([`crate::map::HIT_FILTER_FALL_PLANES`]), those with an entity id
    /// (entity -> range of `falls`), the ones switched off, and where the hero was last frame.
    pub falls: Vec<[[f32; 3]; 3]>,
    pub fall_parts: HashMap<i64, std::ops::Range<usize>>,
    pub falls_off: HashSet<i64>,
    fall_from: Option<[f32; 3]>,
    /// Collision triangle the hero stands on (set by the caller each frame).
    pub standing: Option<usize>,
    /// The map collision parts' triangles and place name ids ([`place_of`]).
    places: Vec<(std::ops::Range<usize>, i16)>,
    /// The same parts' cameras (LockCamParam rows, -1 the default), as `places`.
    cams: Vec<i16>,
    /// The same parts' environments ([`crate::map::Scene::hit_envs`]), as `places`.
    hit_envs: Vec<usize>,
    /// ... and ShadowBank rows ([`crate::map::Scene::hit_shadows`]).
    hit_shadows: Vec<u8>,
    /// The environment of the collision the hero last stood on: the characters' light (DS1
    /// keeps the last one in the air and off the map's own collision).
    pub hero_env: Option<usize>,
    /// The ShadowBank row of the collision underfoot (kept in the air), as `hero_env`.
    pub hero_shadow: Option<u8>,
    pub fog_doors: Vec<FogDoor>,
    /// The map's MSB sound events, switched by `SetMapSoundState`.
    pub sounds: Vec<MapSound>,
    /// `PlaySe` requests not yet played: (FMOD event name, where).
    pub sound_requests: Vec<(String, Option<[f32; 3]>)>,
    /// ObjActs already used when the map loaded have been posed open.
    objacts_restored: bool,
    logged: HashSet<(u32, u32, i64)>,
    /// NPC summon signs the scripts placed (shown to a human hero only).
    pub signs: Vec<SummonSign>,
    /// The sign touched, waiting for the answer to "Summon this phantom?" ([`Host::answer_sign`]),
    /// and the highlighted answer (0 OK, 1 CANCEL).
    pub sign_question: Option<usize>,
    pub sign_sel: usize,
    /// A sign answered: the phantom rises when the seconds run out.
    pub summoning: Option<(SummonSign, f32)>,
    /// Phantoms summoned and still here.
    pub phantoms: Vec<SummonSign>,
}

/// A placed sound (MSB sound event) and whether events left it on.
#[derive(Debug, Clone)]
pub struct MapSound {
    pub entity: i64,
    pub sound_type: i32,
    pub sound_id: i32,
    /// Where it is heard; `None` = the whole map.
    pub region: Option<Region>,
    pub on: bool,
}

fn dist2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum()
}

/// Horizontal distance from `p` to an AABB.
fn box_dist(p: [f32; 3], lo: [f32; 3], hi: [f32; 3]) -> f32 {
    let dx = (lo[0] - p[0]).max(p[0] - hi[0]).max(0.0);
    let dz = (lo[2] - p[2]).max(p[2] - hi[2]).max(0.0);
    let dy = (lo[1] - p[1] - 2.0).max(p[1] - hi[1]).max(0.0);
    (dx * dx + dz * dz + dy * dy).sqrt()
}

/// Model number of "o1318" / "o1318_0001".
fn model_number(model: &str) -> Option<i64> {
    model.trim_start_matches(|c: char| c.is_ascii_alphabetic()).split('_').next()?.parse().ok()
}

/// (area, block) of a map name such as "m10_01_00_00".
pub fn map_ids(map: &str) -> (i64, i64) {
    let p = |r: std::ops::Range<usize>| map.get(r).and_then(|s| s.parse().ok()).unwrap_or(-1);
    (p(1..3), p(4..6))
}

/// MSB sound type 3 ('o'): object sounds on points (the Darkroot frogs).
pub const SOUND_OBJECT: i32 = 3;

/// A sound region that is a source rather than a zone: a point or a sphere under 3 m.
fn is_emitter(r: &crate::msb::Region) -> bool {
    matches!(r.shape, crate::msb::Shape::Point) || matches!(r.shape, crate::msb::Shape::Sphere(s) if s < 3.0)
}

impl Host {
    pub fn new(scene: &Scene, gp: &GameParams, map: &str) -> Host {
        let mut h = Host { map: map_ids(map), ..Default::default() };
        h.regions = scene.regions.iter().filter(|r| r.entity_id > 0).map(|r| (r.entity_id as i64, r.clone())).collect();
        h.sounds = scene.sounds.iter().map(|(s, r)| MapSound { entity: s.entity_id as i64, sound_type: s.sound_type, sound_id: s.sound_id, region: r.clone(), on: true }).collect();
        h.parts = scene.object_parts.iter().map(|p| (p.pos, p.lo, p.hi)).collect();
        h.hits = scene.hit_parts.clone();
        h.places = scene.hit_groups.iter().zip(&scene.hit_places).map(|((r, _), &p)| (r.clone(), p)).collect();
        h.cams = scene.hit_cams.clone();
        h.hit_envs = scene.hit_envs.clone();
        h.hit_shadows = scene.hit_shadows.clone();
        h.falls = scene.fall_planes.clone();
        h.fall_parts = scene.fall_parts.clone();
        h.anims = scene.object_anims.clone();
        h.obj_anim = scene.object_parts.iter().map(|p| p.anim.map(|a| (a, p.place))).collect();
        h.anim_bone = scene
            .object_parts
            .iter()
            .map(|p| {
                let mut n = [0usize; 256];
                for &b in p.vert_bones.iter().flatten() {
                    n[b as usize] += 1;
                }
                (0..256).max_by_key(|&b| n[b]).unwrap_or(0) as u8
            })
            .collect();
        h.skin_anchor = scene.object_parts.iter().map(|p| skin_anchor(&p.vert_skin)).collect();
        h.dummies = scene.object_parts.iter().map(|p| p.dummies.clone()).collect();
        h.vis = vec![ObjVis::default(); scene.object_parts.len()];
        // MSB default animations that the TAE loops by default play from the start, over and
        // over: Sen's swinging blades.
        for (i, p) in scene.object_parts.iter().enumerate() {
            let clip = p.default_anim as i32;
            if p.anim.is_some_and(|a| h.anims[a].loops.contains(&clip) && h.anims[a].clips.contains_key(&clip)) {
                h.vis[i].anim = Some(ObjAnimState { clip, t: 0.0, looping: true });
            }
        }
        for (i, p) in scene.object_parts.iter().enumerate().filter(|(_, p)| p.entity_id > 0) {
            h.objects.insert(p.entity_id as i64, i);
        }
        for (fog, p) in scene.object_parts.iter().enumerate() {
            let door = p.name.strip_prefix(crate::map::FOG_DOOR_PREFIX).and_then(|e| e.parse::<i64>().ok()).and_then(|e| h.objects.get(&e).copied());
            if let Some(door) = door {
                h.fog_doors.push(FogDoor { door, fog, armed: false, inside: 0.0 });
                h.set_hidden(fog, true);
            }
        }
        for (oa, part) in &scene.objacts {
            let Some(object) = scene.object_parts.iter().position(|p| &p.name == part) else {
                crate::logln!("objact {}: part {part} not loaded", oa.entity_id);
                continue;
            };
            let mut a = objact(oa.entity_id as i64, oa.param_id as i64, object, &scene.object_parts[object], gp);
            (a.state, a.flag) = (oa.state, oa.flag as i64);
            h.objacts.push(a);
        }
        for (t, part, pos) in &scene.treasures {
            let lots: Vec<i64> = t.item_lots.iter().map(|&l| l as i64).filter(|&l| l > 0).collect();
            if lots.is_empty() {
                continue;
            }
            let on = scene.object_parts.iter().position(|p| &p.name == part);
            let object = on.filter(|&o| h.objacts.iter().any(|a| a.object == o));
            h.treasures.push(Treasure { lots, pos: *pos, object, part: on, disabled: t.start_disabled });
        }
        h.floor_messages = scene
            .messages
            .iter()
            .map(|(m, pos, yaw)| FloorMessage { entity: m.entity_id as i64, msg: m.msg_id as i64, pos: *pos, yaw: *yaw, visible: !m.hidden })
            .collect();
        crate::logln!(
            "map events: {} regions, {} entity objects, {} objacts, {} treasures",
            h.regions.len(),
            h.objects.len(),
            h.objacts.len(),
            h.treasures.len()
        );
        h
    }

    /// Clears per-frame outputs; `interact` is the (unused) interact press of this frame.
    pub fn begin_frame(&mut self, interact: bool) {
        // The action button closes the item box first: that press does nothing else.
        let close = interact && !self.ui.got.is_empty();
        if close {
            self.ui.got.clear();
        }
        self.interact = interact && !close;
        self.ui.prompt = None;
        self.frame += 1;
    }

    fn take_interact(&mut self) -> bool {
        std::mem::take(&mut self.interact)
    }

    fn log_once(&mut self, bank: u32, id: u32, entity: i64, what: &str) {
        if self.logged.insert((bank, id, entity)) {
            crate::logln!("emevd {bank}[{id}]: {what} {entity}");
        }
    }

    /// `ActivateHit`: switches a collision part on or off.
    pub fn set_hit(&mut self, e: i64, on: bool) {
        if self.fall_parts.contains_key(&e) {
            if on {
                self.falls_off.remove(&e);
            } else {
                self.falls_off.insert(e);
            }
            return;
        }
        if !self.hits.contains_key(&e) {
            self.log_once(2011, 1, e, "collision part not loaded:");
            return;
        }
        let changed = if on { self.hits_off.remove(&e) } else { self.hits_off.insert(e) };
        if changed {
            self.hits_dirty.push(e);
        }
    }

    /// Whether the segment `from` -> `to` passes through a fall-death plane that is switched on.
    pub fn fall_plane_between(&self, from: [f32; 3], to: [f32; 3]) -> bool {
        let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if len < 1e-6 {
            return false;
        }
        let dir = d.map(|x| x / len);
        let off = |i: usize| self.fall_parts.iter().any(|(e, r)| r.contains(&i) && self.falls_off.contains(e));
        self.falls.iter().enumerate().any(|(i, t)| crate::collide::ray_tri(from, dir, t).is_some_and(|s| s <= len) && !off(i))
    }

    /// Object parts events can change: entity objects, ObjAct objects and fog door walls.
    pub fn event_objects(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self.objects.values().copied().chain(self.objacts.iter().map(|a| a.object)).chain(self.fog_doors.iter().map(|f| f.fog)).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Thin (crossing) axis, the other horizontal axis and the centre of a fog door's wall.
    fn fog_frame(&self, fog: usize) -> (usize, usize, [f32; 3]) {
        let (_, lo, hi) = self.parts[fog];
        let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
        if hi[0] - lo[0] < hi[2] - lo[2] { (0, 2, c) } else { (2, 0, c) }
    }

    /// Animation `clip` asked of object `obj`. On a fog door, shutting raises the fog instead
    /// (true: the door keeps its pose) and opening clears it (the door animates unless it is
    /// already open).
    pub fn fog_door_anim(&mut self, obj: usize, clip: i32, hero: Option<[f32; 3]>) -> bool {
        let Some(k) = self.fog_doors.iter().position(|f| f.door == obj) else { return false };
        let fog = self.fog_doors[k].fog;
        match clip {
            FOG_DOOR_CLOSE => {
                let (axis, _, c) = self.fog_frame(fog);
                let f = &mut self.fog_doors[k];
                f.armed = true;
                f.inside = hero.map_or(0.0, |p| if p[axis] < c[axis] { -1.0 } else { 1.0 });
                crate::logln!("fog door: part {obj} stays open, fog wall (part {fog}) raised");
                self.set_hidden(fog, false);
                true
            }
            FOG_DOOR_OPEN => {
                self.fog_doors[k].armed = false;
                self.set_hidden(fog, true);
                // Already open (the fog kept it so): don't swing it shut and open again.
                self.vis[obj].anim.is_some_and(|s| s.clip == FOG_DOOR_OPEN)
            }
            _ => false,
        }
    }

    /// The door can no longer be opened (its ObjAct switched off while the fog stands in for it):
    /// DS1 leaves it shut, so the stand-in ends and the door closes for real. The Asylum escape
    /// does this to the main door (event 11810312); back in is through the balcony fog gate.
    pub fn fog_door_shut(&mut self, obj: usize) {
        let Some(k) = self.fog_doors.iter().position(|f| f.door == obj && f.armed) else { return };
        let fog = self.fog_doors[k].fog;
        self.fog_doors[k].armed = false;
        self.set_hidden(fog, true);
        if self.play_anim(obj, FOG_DOOR_CLOSE, false, true) {
            crate::logln!("fog door: part {obj} can't be opened any more; fog cleared, door shut");
        }
    }

    /// After a death the fight resets: an armed fog wall rises again once the hero has walked
    /// through its doorway to the side he was on when it first rose.
    fn rearm_fog_doors(&mut self, hero: [f32; 3]) {
        for k in 0..self.fog_doors.len() {
            let f = self.fog_doors[k].clone();
            if !f.armed || f.inside == 0.0 || !self.vis[f.fog].hidden {
                continue;
            }
            let (axis, other, c) = self.fog_frame(f.fog);
            let (_, lo, hi) = self.parts[f.fog];
            let past = (hero[axis] - c[axis]) * f.inside;
            let beside = (hero[other] - c[other]).abs() - (hi[other] - lo[other]) / 2.0;
            if (FOG_DOOR_REARM..FOG_DOOR_REARM + 3.0).contains(&past) && beside < 1.0 && hero[1] > lo[1] - 1.0 && hero[1] < hi[1] {
                crate::logln!("fog door: hero passed part {}, fog wall raised again", f.door);
                self.set_hidden(f.fog, false);
            }
        }
    }

    /// True when the hero stands on collision part `e`.
    pub fn standing_on(&self, e: i64) -> bool {
        matches!((self.standing, self.hits.get(&e)), (Some(t), Some(r)) if r.contains(&t))
    }

    fn set_hidden(&mut self, obj: usize, hidden: bool) {
        if self.vis[obj].hidden != hidden {
            self.vis[obj].hidden = hidden;
            self.dirty.insert(obj);
        }
    }

    /// Plays animation `clip` of object `obj` (from its end when `at_end`: the final pose at
    /// once). False when the object has no such animation.
    pub fn play_anim(&mut self, obj: usize, clip: i32, looping: bool, at_end: bool) -> bool {
        let Some(Some((a, _))) = self.obj_anim.get(obj) else { return false };
        let Some(d) = self.anims[*a].duration(clip) else { return false };
        crate::logln!("object part {obj}: animation {clip} ({d:.2} s{})", if at_end { ", final pose" } else { "" });
        self.vis[obj].door = None;
        self.vis[obj].anim = Some(ObjAnimState { clip, t: if at_end { d } else { 0.0 }, looping });
        self.dirty.insert(obj);
        true
    }

    /// True while the hero stands on an object that is moving (a lift mid-ride): the
    /// triangle under him (`standing`) is one of `scene`'s object parts, and it is animating.
    /// Autosave waits: a save mid-shaft would resume over nothing.
    pub fn riding(&self, scene: &crate::map::Scene) -> bool {
        self.standing.and_then(|t| scene.object_parts.iter().position(|o| o.tris.contains(&t))).is_some_and(|o| self.anim_playing(o))
    }

    /// True while object `obj` plays a (non-looping) animation.
    pub fn anim_playing(&self, obj: usize) -> bool {
        let Some(s) = self.vis.get(obj).and_then(|v| v.anim) else { return false };
        !s.looping && self.obj_anim[obj].and_then(|(a, _)| self.anims[a].duration(s.clip)).is_some_and(|d| s.t < d)
    }

    /// World-space motion per FLVER bone of an animated object's current pose.
    pub fn bone_motion(&self, obj: usize) -> Option<Vec<crate::flver::Affine>> {
        let s = self.vis.get(obj)?.anim?;
        let (a, place) = self.obj_anim.get(obj).copied().flatten()?;
        self.anims[a].bone_motion(s.clip, s.t, &place)
    }

    /// Where dummy poly `id` of object `obj` is now: carried by its bone while it animates.
    pub fn dummy_pos(&self, obj: usize, id: i16) -> Option<[f32; 3]> {
        let d = self.dummies.get(obj)?.iter().find(|d| d.id == id)?;
        Some(match (self.bone_motion(obj), usize::try_from(d.bone).ok()) {
            (Some(m), Some(b)) if b < m.len() => crate::flver::affine_point(&m[b], d.pos),
            _ => d.pos,
        })
    }

    /// Centre of object `obj` where its animation has carried it.
    pub fn object_center(&self, obj: usize) -> [f32; 3] {
        let (_, lo, hi) = self.parts[obj];
        let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
        let b = self.anim_bone.get(obj).copied().unwrap_or(0) as usize;
        let anchor = self.skin_anchor.get(obj).copied().flatten();
        match self.bone_motion(obj) {
            Some(m) if anchor.is_some() => anchor.and_then(|a| a.moved(&m)).unwrap_or(c),
            Some(m) if b < m.len() => crate::flver::affine_point(&m[b], c),
            _ => c,
        }
    }

    /// Moves the damage objects with their objects and applies their hits.
    fn tick_damagers(&mut self, w: &mut World, dt: f32) {
        let mut ds = std::mem::take(&mut self.damagers);
        for d in &mut ds {
            d.life -= dt;
            d.cooldown -= dt;
            if self.vis.get(d.obj).is_some_and(|v| v.hidden) {
                continue;
            }
            let c = self.dummy_pos(d.obj, d.dummy).unwrap_or_else(|| self.object_center(d.obj));
            let last = d.last.replace(c);
            if let Some((_, h)) = w.hero.as_mut().filter(|(_, h)| !h.dead() && d.cooldown <= 0.0) {
                if crate::combat::hits_capsule(c, c, d.radius, h.body.pos, crate::game::HERO_RADIUS, crate::game::HERO_HEIGHT) {
                    d.cooldown = if d.repeat > 0.0 { d.repeat } else { f32::INFINITY };
                    let (r, dmg) = h.receive(&d.atk, c);
                    crate::logln!("damage object (part {}) -> hero: {r:?} {dmg:.0}", d.obj);
                    // Knocked the way the blade (or boulder) moves; away from a still one.
                    let moved = last.map_or([0.0; 2], |l| [c[0] - l[0], c[2] - l[2]]);
                    let dir = if moved[0].hypot(moved[1]) > 1e-3 { moved } else { [h.body.pos[0] - c[0], h.body.pos[2] - c[2]] };
                    if matches!(r, crate::actor::HitResult::Hurt | crate::actor::HitResult::Blocked | crate::actor::HitResult::GuardBroken) {
                        h.knock_back(dir, d.atk.knockback, d.atk.knock_time);
                    }
                }
            }
            for (i, b) in w.breakables.iter_mut().enumerate() {
                // Hidden objects (event-swapped spares such as the wall's broken copy) aren't there.
                let hidden = self.vis.get(b.part).is_some_and(|v| v.hidden);
                if b.intact() && !hidden && b.part != d.obj && !d.hit_breakables.contains(&i) && crate::combat::hits_capsule(c, c, d.radius, b.base(), b.radius(), b.height()) {
                    d.hit_breakables.insert(i);
                    if b.damage(d.atk.obj, c) {
                        w.broken.push(i);
                    }
                }
            }
        }
        ds.retain(|d| d.life > 0.0);
        self.damagers = ds;
    }

    /// Once, after the map's events first ran: ObjActs already used stand in their used pose, as
    /// DS1's engine shows them, and can't be used again.
    /// - Used: the ObjAct's flag is on, set by the map's events (Firelink's event 50 unlocks the
    ///   Lift Chamber door), or a door's state flag (set when opened, or by a script).
    /// - Levers worked both ways (state 2) are left to their scripts, which pose what they work.
    fn restore_objacts(&mut self, w: &World, flags: &Flags) {
        if std::mem::replace(&mut self.objacts_restored, true) {
            return;
        }
        let from = w.hero.as_ref().map(|(_, h)| h.body.pos);
        for k in 0..self.objacts.len() {
            let a = &self.objacts[k];
            // Entity 0: an ObjAct without a flag of its own (Lower Burg's o1312/o1313); flag 0
            // is no record of its use.
            let door_open = a.state == 1 && a.flag > 0 && crate::event::flag(flags, a.flag);
            if a.used || a.state == 2 || !(door_open || a.entity > 0 && crate::event::flag(flags, a.entity)) {
                continue;
            }
            let (obj, clip) = (a.object, a.anim);
            self.objacts[k].used = true;
            crate::logln!("objact {}: already used, object {obj} posed open", self.objacts[k].entity);
            if clip < 0 || !self.play_anim(obj, clip as i32, false, true) {
                let from = from.unwrap_or(self.parts[obj].0);
                self.open_door(obj, from, true);
            }
        }
    }

    /// Starts swinging a door open away from `from` (instant when `instant`).
    pub fn open_door(&mut self, obj: usize, from: [f32; 3], instant: bool) {
        if self.vis[obj].door.is_some() {
            return;
        }
        let (_, lo, hi) = self.parts[obj];
        let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
        // Hinge on the vertical edge at the low end of the door's long horizontal axis.
        let hinge = if hi[0] - lo[0] >= hi[2] - lo[2] { [lo[0], c[1], c[2]] } else { [c[0], c[1], lo[2]] };
        let ang = [std::f32::consts::FRAC_PI_2, -std::f32::consts::FRAC_PI_2]
            .into_iter()
            .max_by(|a, b| dist2(rotate_about(c, hinge, *a), from).total_cmp(&dist2(rotate_about(c, hinge, *b), from)))
            .unwrap();
        self.vis[obj].door = Some((hinge, ang, if instant { 1.0 } else { 0.0 }));
        self.dirty.insert(obj);
    }

    /// Where vertex `p` of object `obj` is drawn now.
    pub fn transform(&self, obj: usize, p: [f32; 3]) -> [f32; 3] {
        let v = self.vis[obj];
        if v.hidden {
            return [p[0], p[1] - 1.0e5, p[2]];
        }
        match v.door {
            Some((hinge, ang, t)) => rotate_about(p, hinge, ang * smooth(t)),
            None => p,
        }
    }

    /// Whether object `obj` should currently collide.
    pub fn solid(&self, obj: usize) -> bool {
        let v = self.vis[obj];
        !v.hidden && v.door.is_none()
    }

    /// The map music to play with the hero at `p`: the first switched-on BGM sound whose
    /// region holds `p` ("m100200000", Firelink Shrine).
    pub fn music(&self, p: [f32; 3]) -> Option<String> {
        let s = self.sounds.iter().find(|s| s.on && s.sound_type == crate::msb::SOUND_BGM && s.region.as_ref().is_none_or(|r| r.contains(p)))?;
        crate::msb::Sound::event_name(s.sound_type, s.sound_id)
    }

    /// The ambience beds (MSB sound type 0, switched on) whose zones hold `p`: the Asylum's
    /// "turtorial" hall, its wet cells, the wind on the roofs, Firelink's valley.
    pub fn ambience(&self, p: [f32; 3]) -> Vec<String> {
        let mut out: Vec<String> = self
            .sounds
            .iter()
            .filter(|s| s.on && s.sound_type == crate::msb::SOUND_AMBIENCE && s.region.as_ref().is_none_or(|r| !is_emitter(r) && r.contains(p)))
            .filter_map(|s| crate::msb::Sound::event_name(s.sound_type, s.sound_id))
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// Looping point sources within `range` of `p`, nearest first: ambience on a point or a
    /// small sphere (the Asylum cell's burning "fry", 0.6 m) and object sounds (type 3, the
    /// Darkroot frogs).
    pub fn emitters(&self, p: [f32; 3], range: f32) -> Vec<(String, [f32; 3], f32)> {
        let mut out: Vec<(String, [f32; 3], f32)> = self
            .sounds
            .iter()
            .filter(|s| s.on && (s.sound_type == crate::msb::SOUND_AMBIENCE || s.sound_type == SOUND_OBJECT))
            .filter_map(|s| {
                let r = s.region.as_ref().filter(|r| is_emitter(r))?;
                let d = ((r.pos[0] - p[0]).powi(2) + (r.pos[1] - p[1]).powi(2) + (r.pos[2] - p[2]).powi(2)).sqrt();
                (d < range).then(|| (crate::msb::Sound::event_name(s.sound_type, s.sound_id), r.pos, d)).and_then(|(n, at, d)| Some((n?, at, d)))
            })
            .collect();
        out.sort_by(|a, b| a.2.total_cmp(&b.2));
        out
    }

    fn entity_pos(&self, w: &World, e: i64) -> Option<[f32; 3]> {
        if e == PLAYER {
            return w.hero.as_ref().map(|(_, h)| h.body.pos);
        }
        if let Some(n) = w.npcs.iter().find(|n| n.entity as i64 == e) {
            return Some(n.pos);
        }
        if let Some(&o) = self.objects.get(&e) {
            return Some(self.parts[o].0);
        }
        self.regions.get(&e).map(|r| r.pos)
    }

    /// Engine-side interactions after the events ran: ObjActs, bonfires, timers.
    pub fn end_frame(&mut self, w: &mut World, flags: &mut Flags, dt: f32) {
        // DS1's fall-death planes: a hero falling through one dies (a warp's jump is no fall).
        if let Some((_, h)) = w.hero.as_mut() {
            let now = h.body.pos;
            if let Some(from) = self.fall_from.replace(now) {
                let moved = ((now[0] - from[0]).powi(2) + (now[1] - from[1]).powi(2) + (now[2] - from[2]).powi(2)).sqrt();
                if !h.dead() && !h.body.grounded && now[1] < from[1] && moved < FALL_STEP_MAX && self.fall_plane_between(from, now) {
                    h.fall_to_death();
                }
            }
        }
        // ObjAct activations were visible to the events for one update.
        for a in &mut self.objacts {
            a.pending = false;
        }
        for m in &mut self.ui.messages {
            m.1 -= dt;
        }
        self.ui.messages.retain(|m| m.1 > 0.0);
        if self.ui.got.is_empty() {
            self.ui.got_time = 0.0;
        } else {
            self.ui.got_time += dt;
        }
        if let Some(b) = &mut self.ui.banner {
            b.1 -= dt;
            if b.1 <= 0.0 {
                self.ui.banner = None;
            }
        }
        // Stepping into another place shows its name.
        let part = self.standing.and_then(|t| Some(self.places.partition_point(|(r, _)| r.end <= t)).filter(|&k| self.places.get(k).is_some_and(|(r, _)| r.contains(&t))));
        let here = part.and_then(|k| place_of(self.places[k].1, self.map, self.ui.place));
        // ... and its camera and the characters' light (kept while in the air).
        if let Some(k) = part {
            self.hero_env = self.hit_envs.get(k).copied().or(self.hero_env);
            self.hero_shadow = self.hit_shadows.get(k).copied().or(self.hero_shadow);
            w.set_lock_cam(self.cams.get(k).copied().unwrap_or(-1));
        }
        if let Some(b) = &mut self.ui.place_banner {
            b.1 += dt;
            if place_alpha(b.1).is_none() {
                self.ui.place_banner = None;
            }
        }
        if here.is_some() && self.ui.quiet_place {
            self.ui.quiet_place = false;
            self.ui.place = here;
            crate::logln!("place {here:?}: taken quietly (respawn)");
        } else if here.is_some() && here != self.ui.place {
            self.ui.place = here;
            self.ui.place_banner = here.map(|p| (p, 0.0));
            crate::logln!("place {here:?}: banner");
        }
        for (i, v) in self.vis.iter_mut().enumerate() {
            if let Some((_, _, t)) = &mut v.door {
                if *t < 1.0 {
                    *t = (*t + dt / DOOR_OPEN_TIME).min(1.0);
                    self.dirty.insert(i);
                }
            }
            if let (Some(s), Some(Some((a, _)))) = (&mut v.anim, self.obj_anim.get(i)) {
                let d = self.anims[*a].duration(s.clip).unwrap_or(0.0);
                // A looped one-frame pose (the Burg corpse's 100 in its crate: 0.03 s) holds
                // still: `play_anim` posed it once.
                if s.looping && d > POSE_CLIP {
                    s.t = (s.t + dt) % d;
                    self.dirty.insert(i);
                } else if s.looping {
                } else if s.t < d {
                    s.t = (s.t + dt).min(d);
                    self.dirty.insert(i);
                }
            }
        }
        self.tick_damagers(w, dt);
        self.restore_objacts(w, flags);
        let Some(hero) = w.hero.as_ref().filter(|(_, h)| !h.dead()).map(|(_, h)| h.body.pos) else { return };
        self.rearm_fog_doors(hero);
        for k in 0..self.objacts.len() {
            let a = &self.objacts[k];
            if !a.enabled || a.used || a.pending {
                continue;
            }
            let (_, lo, hi) = self.parts[a.object];
            let d = box_dist(hero, lo, hi);
            if d > OBJACT_DIST {
                continue;
            }
            let has_key = a.key.is_some_and(|k| w.inventory.count(crate::inventory::ItemKind::Goods, k) > 0);
            let locked = a.key.is_some() && !has_key && !crate::event::flag(flags, a.pass_flag);
            let msg = Prompt::Msg(a.msg);
            self.ui.offer(msg, d);
            if self.interact {
                self.interact = false;
                let a = &mut self.objacts[k];
                if locked {
                    crate::logln!("objact {}: locked (needs key {:?})", a.entity, a.key);
                    let m = if a.fail_msg > 0 { Prompt::Msg(a.fail_msg) } else { Prompt::Text("Locked") };
                    self.ui.message(m);
                } else {
                    crate::logln!("objact {} activated (object {})", a.entity, a.object);
                    a.pending = true;
                    a.used = true;
                    match (a.state, a.flag) {
                        (1, f) if f > 0 => {
                            flags.insert(f, true);
                        }
                        (2, f) if f > 0 => {
                            let on = !crate::event::flag(flags, f);
                            flags.insert(f, on);
                            crate::logln!("objact {}: flag {f} now {on}", a.entity);
                        }
                        _ => {}
                    }
                    let (obj, clip, move_, entity) = (a.object, a.anim, a.player_anim, a.entity);
                    if clip < 0 || !self.play_anim(obj, clip as i32, false, false) {
                        self.open_door(obj, hero, false);
                    }
                    // The hero turns to it and makes his move: lifts the chest's lid, pushes
                    // the door, pulls the lever. (He faces the object itself: a lever's
                    // objDummyId 191 is where the player stands, 1.2 m in front of it.)
                    let at = self.parts[obj].0;
                    if let Some((_, h)) = w.hero.as_mut() {
                        let (dx, dz) = (at[0] - hero[0], at[2] - hero[2]);
                        if dx.hypot(dz) > 0.05 {
                            h.facing = dx.atan2(dz);
                        }
                        if move_ > 0 && !h.force_anim(move_ as i32) {
                            crate::logln!("objact {}: no hero clip {move_}", entity);
                        }
                    }
                }
            }
        }
        self.pickups(w, flags, hero);
        self.summon_signs(w, flags, hero, dt);
        self.bonfire_prompts(w, flags, hero);
        self.read_floor_messages(hero);
    }

    /// Floor messages near the hero offer "Read message", last and only while nothing else is
    /// on offer: the bonfire's "Rest" beside the Asylum's 9019, a corpse's "Pick up" under
    /// "Get your Shield!" and every door or lever keep the button.
    fn read_floor_messages(&mut self, hero: [f32; 3]) {
        if self.ui.prompt.is_some() {
            return;
        }
        let near = self
            .floor_messages
            .iter()
            .filter(|m| m.visible && (hero[1] - m.pos[1]).abs() <= 2.0)
            .map(|m| (dist2(hero, m.pos).sqrt(), m.msg))
            .filter(|&(d, _)| d <= READ_DIST)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((d, msg)) = near {
            self.ui.offer(Prompt::Msg(MSG_READ_MESSAGE), d);
            if self.take_interact() {
                // A second press closes it (checked in the original).
                if self.ui.messages.iter().any(|m| m.0 == Prompt::Floor(msg)) {
                    self.ui.messages.retain(|m| !matches!(m.0, Prompt::Floor(_)));
                } else {
                    crate::logln!("read floor message {msg}");
                    self.ui.message(Prompt::Floor(msg));
                }
            }
        }
    }

    /// Bonfires in reach: "Light bonfire" / "Rest at bonfire".
    fn bonfire_prompts(&mut self, w: &mut World, flags: &mut Flags, hero: [f32; 3]) {
        // Already resting: no prompt (DS1 shows none while seated). Nor while the bonfires are
        // out of use (summoned phantoms, an enemy on the hero).
        let blocked = self.bonfires_blocked(w);
        for k in (0..self.bonfires.len()).filter(|_| w.resting.is_none() && !blocked) {
            let b = self.bonfires[k].clone();
            let d = dist2(hero, self.parts[b.object].0).sqrt();
            if d > b.dist {
                continue;
            }
            let lit = crate::event::flag(flags, b.flag);
            self.ui.offer(Prompt::Text(if lit { "Rest at bonfire" } else { "Light bonfire" }), d);
            if self.take_interact() {
                let (flag, obj) = (b.flag, b.object);
                if lit {
                    let p = self.parts[obj].0;
                    // Mid-roll, mid-drink, in the air: no rest (DS1 waits for him to be free).
                    if !rest(w, p, hero, w.progress.kindle_level(b.flag, b.kindle)) {
                        return;
                    }
                    self.resting_at = Some(k);
                    self.rested = true;
                    crate::logln!("rested at bonfire (flag {flag})");
                } else {
                    flags.insert(flag, true);
                    self.ui.banner = Some((13, BANNER_TIME));
                    crate::logln!("bonfire lit (flag {flag})");
                }
                return;
            }
        }
    }

    /// NPC summon signs (EMEVD PlaceNpcSummonSign). Only a human hero sees them, as in DS1;
    /// touching one asks "Summon this phantom?" (answered through [`Host::answer_sign`]), and
    /// a few seconds after "Summoning phantom..." the phantom rises at the sign on his side.
    /// One that dies is "vanquished"; the boss's death or the hero's sends them home.
    fn summon_signs(&mut self, w: &mut World, flags: &mut Flags, hero: [f32; 3], dt: f32) {
        if let Some((s, t)) = &mut self.summoning {
            *t -= dt;
            if *t <= 0.0 {
                let s = s.clone();
                self.summoning = None;
                let name = phantom_name(w, s.npc);
                match w.npcs.iter_mut().find(|n| n.entity as i64 == s.npc) {
                    Some(n) => {
                        n.reset();
                        (n.enabled, n.ai, n.ally, n.leaving, n.immortal) = (true, true, true, false, false);
                        (n.pos, n.lead, n.opacity) = (s.at, Some(hero), 0.0);
                        n.facing = (hero[0] - s.at[0]).atan2(hero[2] - s.at[2]);
                        n.stats.hostile = false;
                        flags.insert(s.summon_flag, true);
                        crate::logln!("phantom {name} summoned (npc {}, hp {:.0})", s.npc, n.stats.max_hp);
                        self.ui.message(Prompt::Named(MSG_SUMMONED, name));
                        self.phantoms.push(s);
                    }
                    None => self.ui.message(Prompt::Msg(140050)),
                }
            }
        }
        // A phantom that died is vanquished; one that faded home is gone.
        let mut k = 0;
        while k < self.phantoms.len() {
            let s = &self.phantoms[k];
            let n = w.npcs.iter().find(|n| n.entity as i64 == s.npc);
            if n.is_some_and(|n| n.dead()) {
                let s = self.phantoms.remove(k);
                crate::logln!("phantom {} vanquished", s.npc);
                self.ui.message(Prompt::Named(MSG_VANQUISHED, phantom_name(w, s.npc)));
                flags.insert(s.dismiss_flag, true);
                flags.insert(s.summon_flag, false);
            } else if n.is_none_or(|n| !n.ally) {
                self.phantoms.remove(k);
            } else {
                k += 1;
            }
        }
        if !w.progress.human || w.resting.is_some() || self.sign_question.is_some() || self.summoning.is_some() {
            return;
        }
        for k in 0..self.signs.len() {
            let d = dist2(hero, self.signs[k].at).sqrt();
            if d > SIGN_DIST {
                continue;
            }
            self.ui.offer(Prompt::Msg(MSG_SIGN), d);
            if self.take_interact() {
                self.sign_question = Some(k);
                return;
            }
        }
    }

    /// Whether the bonfires are out of use, as DS1 has them while phantoms are summoned or an
    /// enemy is upon the hero (the wikis: no resting, the flame shrinks as if unlit): a phantom
    /// summoned or on its way, or a hostile NPC chasing or attacking within
    /// [`BONFIRE_ENEMY_DIST`].
    pub fn bonfires_blocked(&self, w: &World) -> bool {
        if !self.phantoms.is_empty() || self.summoning.is_some() {
            return true;
        }
        let Some((_, h)) = &w.hero else { return false };
        let p = h.body.pos;
        w.npcs.iter().any(|n| {
            n.enabled && n.ai && !n.ally && !n.dead() && n.stats.hostile && matches!(n.state, crate::actor::AiState::Chase | crate::actor::AiState::Attack) && dist2(n.pos, p) < BONFIRE_ENEMY_DIST * BONFIRE_ENEMY_DIST
        })
    }

    /// The hero's answer to "Summon this phantom?": yes summons the sign's phantom.
    pub fn answer_sign(&mut self, yes: bool) {
        self.sign_sel = 0;
        let Some(k) = self.sign_question.take() else { return };
        if yes && k < self.signs.len() {
            let s = self.signs.remove(k);
            crate::logln!("summoning npc {}", s.npc);
            self.ui.message(Prompt::Msg(MSG_SUMMONING));
            self.summoning = Some((s, SUMMON_TIME));
        }
    }

    /// The summoned phantoms leave (the area's boss died): they fade away, their dismissal
    /// flags go on.
    pub fn send_phantoms_home(&mut self, w: &mut World, flags: &mut Flags) {
        for s in self.phantoms.drain(..) {
            flags.insert(s.dismiss_flag, true);
            flags.insert(s.summon_flag, false);
        }
        self.summoning = None;
        self.sign_question = None;
        self.signs.clear();
        w.dismiss_phantoms();
    }

    /// Treasures and enemy drops near the hero: offers "Pick up" and awards the items.
    /// Whether treasure `k` can be picked up now (and so glows): enabled, its chest opened if
    /// it lies in one, and some lot of it not taken yet.
    pub fn treasure_available(&self, k: usize, params: &GameParams, flags: &Flags) -> bool {
        let Some(t) = self.treasures.get(k) else { return false };
        !t.disabled && !t.object.is_some_and(|o| !self.objacts.iter().any(|a| a.object == o && a.used)) && t.lots.iter().any(|&l| crate::inventory::lot_available(params, l, flags))
    }

    fn pickups(&mut self, w: &mut World, flags: &mut Flags, hero: [f32; 3]) {
        for k in 0..self.treasures.len() {
            let d = dist2(hero, self.treasures[k].pos).sqrt();
            if d > PICKUP_DIST || !self.treasure_available(k, &w.params, flags) {
                continue;
            }
            self.ui.offer(Prompt::Text("Pick up"), d);
            if self.take_interact() {
                let lots = self.treasures[k].lots.clone();
                let mut items = Vec::new();
                for l in lots {
                    items.extend(crate::inventory::award_lot(&w.params, l, flags, &mut w.rng));
                }
                self.give(w, items);
            }
        }
        // A drop whose every item was taken already (a unique one, dropped again) isn't there.
        w.drops.retain(|d| d.available(flags));
        for k in 0..w.drops.len() {
            let d = dist2(hero, w.drops[k].pos).sqrt();
            if d > PICKUP_DIST {
                continue;
            }
            self.ui.offer(Prompt::Text("Pick up"), d);
            if self.take_interact() {
                let drop = w.drops.remove(k);
                let items = drop.items.iter().filter(|&&(_, f)| f <= 0 || !crate::event::flag(flags, f)).map(|&(i, _)| i).collect();
                for &(_, f) in drop.items.iter().filter(|x| x.1 > 0) {
                    flags.insert(f, true);
                }
                self.give(w, items);
                return;
            }
        }
    }

    /// Adds items to the inventory and to the item box (F25) until the action button.
    pub fn give(&mut self, w: &mut World, items: Vec<crate::inventory::Item>) {
        if items.is_empty() {
            return;
        }
        let text = crate::inventory::describe(&w.names, &items);
        crate::logln!("obtained {text}");
        for it in items {
            w.obtain(it);
            self.ui.got.push(it);
        }
        // A new item gets the box's full time.
        self.ui.got_time = 0.0;
    }

    /// Map reload after death or rest: characters return to their event-free defaults and
    /// the events (restarted by the caller) re-apply flags.
    pub fn reload(&mut self, w: &mut World) {
        for n in &mut w.npcs {
            n.enabled = true;
            n.ai = true;
            n.immortal = false;
        }
        // The scripts place the signs again; phantoms went home with the hero's death. They
        // make their damage objects again too (Sen's 17 blades last for good: kept, they
        // would pile up with every death).
        self.signs.clear();
        self.damagers.clear();
        self.phantoms.clear();
        (self.summoning, self.sign_question) = (None, None);
        self.ui.boss_bars.clear();
        // The place is found again where he wakes, without its name.
        (self.ui.place, self.ui.quiet_place) = (None, true);
        for a in &mut self.objacts {
            a.pending = false;
        }
        // Collision parts come back with the map; the events switch them off again.
        for e in std::mem::take(&mut self.hits_off) {
            self.hits_dirty.push(e);
        }
        self.falls_off.clear();
        self.fall_from = None;
        // Fog walls drop with the fight, so the open door lets the hero back in, unless the
        // door has been locked meanwhile (escaped through the side gate).
        for k in 0..self.fog_doors.len() {
            let (door, fog) = (self.fog_doors[k].door, self.fog_doors[k].fog);
            if !self.objacts.iter().any(|a| a.object == door && !a.enabled) {
                self.set_hidden(fog, true);
            }
        }
    }
}

/// Original collision of event-driven objects and of switchable collision parts. [`sync`]
/// keeps a collider in step with the events: objects follow their animation's bones, hidden or
/// broken objects drop out, `ActivateHit` parts switch on and off.
///
/// [`sync`]: EventCollision::sync
#[derive(Default)]
pub struct EventCollision {
    /// Object part -> (first collider triangle, original triangles, bone per triangle).
    objs: HashMap<usize, (usize, Vec<crate::collide::Tri>, Vec<u8>)>,
    /// Collision part entity -> (first collider triangle, original triangles).
    hits: HashMap<i64, (usize, Vec<crate::collide::Tri>)>,
}

impl EventCollision {
    /// Every object events can touch (entity objects, ObjAct objects, fog doors) and every
    /// collision part with an entity id, from the scene's triangles (collider indices).
    pub fn new(scene: &Scene, host: &Host) -> EventCollision {
        let mut ec = EventCollision::default();
        for o in host.event_objects() {
            let part = &scene.object_parts[o];
            let bones = if part.anim.is_some() { part.tri_bones.clone() } else { Vec::new() };
            ec.objs.insert(o, (part.tris.start, scene.tris[part.tris.clone()].to_vec(), bones));
        }
        for (&e, r) in &scene.hit_parts {
            ec.hits.insert(e, (r.start, scene.tris[r.clone()].to_vec()));
        }
        ec
    }

    /// Applies switched collision parts and the collision of objects `objs` (taken from
    /// [`Host::dirty`]) to the collider.
    pub fn sync(&self, host: &mut Host, objs: &[usize], collider: &mut crate::collide::Collider) {
        for e in std::mem::take(&mut host.hits_dirty) {
            if let Some((start, tris)) = self.hits.get(&e) {
                if host.hits_off.contains(&e) {
                    collider.remove(*start..*start + tris.len());
                } else {
                    collider.restore(*start, tris);
                }
            }
        }
        for &obj in objs {
            let Some((start, tris, bones)) = self.objs.get(&obj) else { continue };
            if !host.solid(obj) {
                collider.remove(*start..*start + tris.len());
            } else if let Some(m) = host.bone_motion(obj) {
                let follow = |k: usize, p: [f32; 3]| match bones.get(k) {
                    Some(&b) if (b as usize) < m.len() => crate::flver::affine_point(&m[b as usize], p),
                    _ => p,
                };
                let moved: Vec<crate::collide::Tri> = tris.iter().enumerate().map(|(k, t)| t.map(|p| follow(k, p))).collect();
                collider.restore(*start, &moved);
            } else {
                collider.restore(*start, tris);
            }
        }
    }
}

/// A skinned object's bind-pose centre, bound to the bone that carries the most weight.
fn skin_anchor(skin: &[Vec<crate::map::SkinVert>]) -> Option<crate::map::SkinVert> {
    let (mut sum, mut n, mut weight) = ([0.0f32; 3], 0usize, [0u32; 256]);
    for v in skin.iter().flatten() {
        for k in 0..3 {
            sum[k] += v.pos[k];
        }
        n += 1;
        for k in 0..4 {
            weight[v.bones[k] as usize] += v.w[k] as u32;
        }
    }
    weight[255] = 0;
    let bone = (0..255).max_by_key(|&b| weight[b])?;
    (n > 0 && weight[bone] > 0).then(|| crate::map::SkinVert { pos: sum.map(|x| x / n as f32), bones: [bone as u8, 255, 255, 255], w: [255, 0, 0, 0] })
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn rotate_about(p: [f32; 3], c: [f32; 3], ang: f32) -> [f32; 3] {
    let (s, co) = ang.sin_cos();
    let (dx, dz) = (p[0] - c[0], p[2] - c[2]);
    [c[0] + dx * co + dz * s, p[1], c[2] - dx * s + dz * co]
}

fn objact(entity: i64, param_id: i64, object: usize, part: &ObjectPart, gp: &GameParams) -> ObjAct {
    let row = if param_id >= 0 { Some(param_id) } else { model_number(&part.model) };
    let get = |f: &str| row.and_then(|r| gp.int("ObjActParam", r, f));
    let key = (get("spQualifiedType") == Some(1)).then(|| get("spQualifiedId").unwrap_or(0)).filter(|k| *k > 0);
    ObjAct {
        entity,
        object,
        msg: get("actionEnableMsgId").unwrap_or(-1),
        fail_msg: get("actionFailedMsgId").unwrap_or(-1),
        key,
        pass_flag: get("spQualifiedPassEventFlag").unwrap_or(-1),
        anim: get("objAnimId").unwrap_or(-1),
        player_anim: get("playerAnimId").unwrap_or(-1),
        state: 0,
        flag: 0,
        enabled: true,
        pending: false,
        used: false,
    }
}

/// Bonfire rest: the hero sits down, full HP, Estus as the bonfire's kindling gives (once he
/// has the flask), enemies back home, respawn here. False (nothing happens) when he can't sit
/// now.
pub fn rest(w: &mut World, bonfire: [f32; 3], hero: [f32; 3], kindle: i64) -> bool {
    let facing = (bonfire[0] - hero[0]).atan2(bonfire[2] - hero[2]);
    if let Some((_, h)) = &mut w.hero {
        if !h.sit() {
            return false;
        }
        h.hp = h.max_hp;
        h.stamina = h.max_stamina;
        if h.estus.max > 0 {
            h.estus.max = kindled_estus(kindle);
        }
        h.estus.refill();
        w.equipment.refill_spells(&w.params);
        // Resting cures poison/toxic/bleed and ends timed effects.
        h.effects.clear_all();
    }
    let map = w.map.clone();
    w.set_home(Some(crate::game::Home { map, pos: hero, facing }));
    for n in &mut w.npcs {
        n.reset();
    }
    true
}

/// The event-world binding for one frame.
pub struct Bind<'a> {
    pub host: &'a mut Host,
    pub world: &'a mut World,
}

impl Bind<'_> {
    fn npc(&mut self, e: i64) -> Option<&mut crate::actor::Npc> {
        self.world.npcs.iter_mut().find(|n| n.entity as i64 == e)
    }

    fn hero_pos(&self) -> Option<[f32; 3]> {
        self.world.hero.as_ref().map(|(_, h)| h.body.pos)
    }

    /// Action-button style conditions: in reach (and roughly facing) + interact pressed.
    fn action_button(&mut self, a: &[Arg], flags: &Flags) -> bool {
        let _ = flags;
        let (kind, e, angle, dummy, dist, msg) = (a[1].i(), a[2].i(), a[3].f(), a[4].i(), a[5].f(), a[6].i());
        let Some((_, h)) = self.world.hero.as_ref().filter(|(_, h)| !h.dead() && h.action != crate::actor::Action::Event) else { return false };
        let (p, facing) = (h.body.pos, h.facing);
        // A character's button sits at one of its dummy polys (the mimic's lid, 7).
        let at_dummy = match self.world.npcs.iter_mut().find(|n| n.entity as i64 == e).filter(|_| kind == 2 && dummy >= 0) {
            Some(n) => {
                if !n.dummy_req.contains(&(dummy as i16)) {
                    n.dummy_req.push(dummy as i16);
                }
                let at = n.dummy_pos.iter().find(|d| d.0 == dummy as i16).map(|d| d.1);
                if std::env::var_os("OPENDS_DUMMY_TRACE").is_some() {
                    eprintln!("action button {e} dummy {dummy}: {at:?}, centre {:?}, hero {p:?}", n.pos);
                }
                at
            }
            None => None,
        };
        let (target, inside) = match kind {
            1 => match self.host.regions.get(&e) {
                Some(r) => (r.pos, r.contains(p)),
                None => return false,
            },
            _ => match at_dummy.or_else(|| self.host.entity_pos(self.world, e)) {
                Some(t) => (t, false),
                None => return false,
            },
        };
        let d = ((p[0] - target[0]).powi(2) + (p[2] - target[2]).powi(2)).sqrt();
        if !inside && (d > dist.max(1.0) || (p[1] - target[1]).abs() > 3.0) {
            return false;
        }
        if !inside && d > 0.3 {
            let to = (target[0] - p[0]).atan2(target[2] - p[2]);
            let diff = crate::actor::wrap_angle(to - facing).abs().to_degrees();
            if diff > angle.max(45.0) {
                return false;
            }
        }
        self.host.ui.offer(if msg > 0 { Prompt::Msg(msg) } else { Prompt::Text("Examine") }, d);
        self.host.take_interact()
    }

    fn warp(&mut self, e: i64, dest_kind: i64, dest: i64) -> bool {
        let pos = if dest_kind == 1 { self.host.regions.get(&dest).map(|r| (r.pos, r.rot[1].to_radians())) } else { self.host.entity_pos(self.world, dest).map(|p| (p, f32::NAN)) };
        let Some((p, yaw)) = pos else { return false };
        if e == PLAYER {
            if let Some((_, h)) = &mut self.world.hero {
                h.body.pos = p;
                if yaw.is_finite() {
                    h.facing = crate::actor::wrap_angle(yaw - std::f32::consts::PI);
                }
            }
        } else if let Some(n) = self.npc(e) {
            n.pos = p;
        } else {
            return false;
        }
        true
    }
}

impl EventWorld for Bind<'_> {
    fn anim_playing(&mut self, e: i64) -> bool {
        self.host.objects.get(&e).is_some_and(|&o| self.host.anim_playing(o))
    }

    fn condition(&mut self, bank: u32, id: u32, a: &[Arg], flags: &Flags) -> Option<bool> {
        let ai = |k: usize| a.get(k).map_or(0, |x| x.i());
        let w = &*self.world;
        let pos = |e: i64| self.host.entity_pos(w, e);
        let npc = |e: i64| w.npcs.iter().find(|n| n.entity as i64 == e);
        Some(match (bank, id) {
            (3, 2) => {
                let inside = match (pos(ai(2)), self.host.regions.get(&ai(3))) {
                    (Some(p), Some(r)) => r.contains(p),
                    _ => false,
                };
                inside == (ai(1) == 1)
            }
            (3, 3) => {
                let near = match (pos(ai(2)), pos(ai(3))) {
                    (Some(p), Some(q)) => dist2(p, q) <= a[4].f() * a[4].f(),
                    _ => false,
                };
                near == (ai(1) == 1)
            }
            (3, 7) => {
                let inside = matches!((pos(PLAYER), self.host.regions.get(&ai(2))), (Some(p), Some(r)) if r.contains(p));
                inside == (ai(1) == 1)
            }
            (3, 8) => ((ai(2), ai(3)) == self.host.map) == (ai(1) == 1),
            (3, 4) | (3, 16) => {
                let owned = crate::inventory::ItemKind::from_event(ai(1)).is_some_and(|k| w.inventory.count(k, ai(2)) > 0);
                owned == (ai(3) == 1)
            }
            (3, 5) | (3, 13) | (3, 18) | (3, 19) => return Some(self.action_button(a, flags)),
            (3, 9) | (3, 14) | (3, 15) => false,
            (3, 11) | (3, 17) => compare(ai(2), 0.0, ai(3) as f64),
            (3, 21) => ai(1) == 1,
            (3, 22) => ai(1) == 0,
            (4, 0) => {
                let dead = if ai(1) == PLAYER { w.hero.as_ref().is_some_and(|(_, h)| h.dead()) } else { npc(ai(1)).is_some_and(|n| n.dead()) };
                dead == (ai(2) == 1)
            }
            (4, 1) => npc(ai(1)).is_some_and(|n| n.hit_by > 0) && (ai(2) == PLAYER || ai(2) <= 0),
            (4, 2) | (4, 14) => {
                let (hp, max) = if ai(1) == PLAYER {
                    w.hero.as_ref().map_or((0.0, 1.0), |(_, h)| (h.hp, h.max_hp))
                } else {
                    npc(ai(1)).map_or((1.0, 1.0), |n| (n.stats.hp, n.stats.max_hp))
                };
                if id == 2 {
                    compare(ai(2), (hp / max.max(1.0)) as f64, a[3].f() as f64)
                } else {
                    compare(ai(2), hp as f64, ai(3) as f64)
                }
            }
            // The player's character type: 0 human, 8 Hollow.
            (4, 3) => (ai(1) == PLAYER) && ai(2) == if w.progress.human { 0 } else { 8 },
            // IfPlayersClass(class index: 0 Warrior .. 9 Deprived).
            (4, 11) => i64::from(w.class - crate::title::FIRST_CLASS) == ai(1),
            (4, 4) => npc(ai(1)).is_some_and(|n| n.engaged() && n.enabled) == (ai(3) == 1),
            // IfCharacterAiState(entity, state): 0 normal, 1 recognition, 2 alert, 3 battle.
            // openDS's NPCs are either fighting (battle) or not (normal); the scripts only ask
            // for 0 and 3 (an ambusher waking when its neighbour fights: the Depths 11005050).
            (4, 9) => npc(ai(1)).is_some_and(|n| {
                let battle = n.enabled && n.engaged();
                match ai(2) {
                    3 => battle,
                    0 => !battle,
                    _ => false,
                }
            }),
            // IfCharacterHasSpEffect: the mimic's form (5420 awake, 5421 chest).
            (4, 5) => {
                let has = if ai(1) == PLAYER { w.hero.as_ref().is_some_and(|(_, h)| h.effects.has(ai(2))) } else { npc(ai(1)).is_some_and(|n| n.effects.has(ai(2))) };
                has == (ai(3) != 0)
            }
            // IfCharacterHasEventMessage: its clip passed a TAE 231 with that id.
            (4, 8) => npc(ai(1)).is_some_and(|n| n.messages.contains(&(ai(2) as i32))) == (ai(3) == 1),
            // IfNpcPartHp (a part not made yet compares as not there).
            (4, 6) => npc(ai(1)).and_then(|n| n.parts.iter().find(|p| p.id == ai(2))).is_some_and(|p| compare(ai(4), p.hp as f64, ai(3) as f64)),
            // Backread: the character is loaded, enabled or not (Solaire's sign event disables
            // his phantom, then waits for it to be backread).
            (4, 7) => (ai(1) == PLAYER || npc(ai(1)).is_some()) == (ai(2) == 1),
            (5, 0) => {
                let gone = self.host.objects.get(&ai(2)).is_some_and(|&o| self.host.vis[o].hidden || w.breakables.iter().any(|b| b.part == o && !b.intact()));
                gone == (ai(1) == 1)
            }
            (5, 1) => false,
            // Seen by every event for one frame (cleared in `end_frame`): New Londo's lift
            // and its "lift in use" prompt both watch Firelink's lever.
            (5, 2) => self.host.objacts.iter().any(|o| o.entity == ai(1) && o.pending),
            (5, 3) => compare(ai(2), 1.0, ai(3) as f64),
            (11, 2) => self.host.standing_on(ai(1)),
            _ => return None,
        })
    }

    fn command(&mut self, bank: u32, id: u32, a: &[Arg], flags: &mut Flags) -> bool {
        let ai = |k: usize| a.get(k).map_or(0, |x| x.i());
        let _ = flags;
        match (bank, id) {
            (2004, 1) | (2004, 5) | (2004, 12) => {
                let on = ai(1) != 0;
                match self.npc(ai(0)) {
                    Some(n) => match id {
                        1 => n.ai = on,
                        5 => n.enabled = on,
                        _ => n.immortal = on,
                    },
                    None => self.host.log_once(bank, id, ai(0), "character not loaded:"),
                }
            }
            (2004, 15) => {
                if let Some(n) = self.npc(ai(0)) {
                    n.invincible = ai(1) != 0;
                }
            }
            // SetCharacterAiId: another NpcThinkParam row, its senses and Lua battle goal (a
            // human NPC turned hostile gets row 1, the generic fighter, goal 11000).
            (2004, 19) => match self.world.npcs.iter().position(|n| n.entity as i64 == ai(0)) {
                Some(i) => self.world.set_ai_id(i, ai(1)),
                None => self.host.log_once(bank, id, ai(0), "character not loaded:"),
            },
            // RequestCharacterAiRePlan: the AI drops its plan and reads its event requests now
            // (the mimic's "eat" order lasts 0.1 s).
            (2004, 20) => {
                if let Some(n) = self.npc(ai(0)) {
                    if let Some(b) = &mut n.brain {
                        b.clear();
                    }
                }
            }
            // SetCharacterTeamType / ChangeCharacterTeamTypeAndForceExitSpecialAnimations: an NPC
            // hit by the player turns on them (9, hostile ally); 44 also leaves its pose.
            (2004, 2) | (2004, 44) => {
                let hostile = team_hostile(ai(1));
                match self.npc(ai(0)) {
                    Some(n) => {
                        if let Some(h) = hostile {
                            n.stats.hostile = h;
                        }
                        if id == 44 {
                            n.leave_pose();
                        }
                    }
                    None => self.host.log_once(bank, id, ai(0), "character not loaded:"),
                }
            }
            // SetCharacterBackreadState(entity, removed): unloads a character; reloading brings
            // back only what the unload took away (an event-disabled NPC stays disabled).
            (2004, 29) => {
                if let Some(n) = self.npc(ai(0)) {
                    if ai(1) != 0 && n.enabled {
                        n.enabled = false;
                        n.unloaded = true;
                    } else if ai(1) == 0 && n.unloaded {
                        n.enabled = true;
                        n.unloaded = false;
                    }
                }
            }
            // ForceCharacterTreasure(entity): puts the character's drop down where it stands (its
            // NpcParam item lots, the rows not picked up yet). The scripts bring a killed NPC's
            // treasure back this way on every load (event 11010520: "if it died before").
            (2004, 37) => {
                let e = ai(0) as i32;
                let w = &mut *self.world;
                if !w.drops.iter().any(|d| d.from == e) {
                    if let Some(n) = w.npcs.iter().find(|n| n.entity == e) {
                        let discovery = crate::progress::item_discovery(w.progress.humanity, w.discovery_bonus);
                        if let Some(d) = crate::game::Drop::of(&w.params, n, flags, &mut w.rng, discovery) {
                            crate::logln!("{}: treasure {:?}", n.name, d.items);
                            w.drops.push(d);
                        }
                    }
                }
            }
            // SetCharacterAnimationState (1 on): frozen in its pose while off.
            (2004, 39) => {
                if let Some(n) = self.npc(ai(0)) {
                    n.frozen = ai(1) == 0;
                }
            }
            // SetCharacterGravity (1 on) / SetCharacterMapHits (1 = disabled).
            (2004, 10) | (2004, 31) => {
                if let Some(n) = self.npc(ai(0)) {
                    if id == 10 {
                        n.gravity = ai(1) != 0;
                    } else {
                        n.map_hits = ai(1) == 0;
                    }
                }
            }
            (2004, 17) => {
                if let Some(n) = self.npc(ai(0)) {
                    if let Some(r) = n.ai_requests.get_mut(ai(2) as usize) {
                        *r = ai(1) as i32;
                    }
                }
            }
            // Overhead enemy HP bars are not drawn; nothing to toggle.
            (2004, 30) => {}
            // SetSpEffect / ClearSpEffect (entity, SpEffectParam id).
            (2004, 8) | (2004, 21) => {
                let to = if ai(0) == PLAYER { Some(crate::game::EffectTarget::Hero) } else { self.world.npcs.iter().position(|n| n.entity as i64 == ai(0)).map(crate::game::EffectTarget::Npc) };
                match to {
                    Some(t) if id == 8 => {
                        if self.world.apply_speffect(t, ai(1)).is_none() {
                            self.host.log_once(bank, id, ai(1), "speffect missing:");
                        }
                    }
                    Some(t) => {
                        self.world.clear_speffect(t, ai(1));
                    }
                    None => self.host.log_once(bank, id, ai(0), "character not loaded:"),
                }
            }
            (2004, 4) => {
                if let Some(n) = self.npc(ai(0)) {
                    n.immortal = false;
                    if !n.dead() {
                        n.hurt(f32::MAX);
                    }
                }
            }
            (2004, 13) => {
                let p = self.host.regions.get(&ai(1)).map(|r| r.pos);
                if let (Some(p), Some(n)) = (p, self.npc(ai(0))) {
                    n.home = p;
                }
            }
            (2004, 14) => {
                let (Some(p), Some(t)) = (self.host.entity_pos(self.world, ai(0)), self.host.entity_pos(self.world, ai(1))) else { return true };
                let f = (t[0] - p[0]).atan2(t[2] - p[2]);
                if ai(0) == PLAYER {
                    if let Some((_, h)) = &mut self.world.hero {
                        h.facing = f;
                    }
                } else if let Some(n) = self.npc(ai(0)) {
                    n.facing = f;
                }
            }
            // WarpCharacterAndCopyFloor onto a character's dummy poly (a cut tail where it came
            // off): there now, onto the dummy once its position is known (`World::dummy_warps`).
            (2004, 42) if ai(1) == 2 && ai(3) >= 0 && ai(0) != PLAYER && self.world.npcs.iter().any(|n| n.entity as i64 == ai(2)) => {
                let (e, dest, dummy) = (ai(0), ai(2), ai(3) as i16);
                self.warp(e, 2, dest);
                if let Some(n) = self.npc(dest) {
                    if !n.dummy_req.contains(&dummy) {
                        n.dummy_req.push(dummy);
                    }
                }
                self.world.dummy_warps.push((e, dest, dummy, 10));
            }
            (2004, 3) | (2004, 40) | (2004, 41) | (2004, 42) => {
                if !self.warp(ai(0), ai(1), ai(2)) {
                    self.host.log_once(bank, id, ai(2), "warp destination unknown:");
                }
            }
            (2003, 1) | (2003, 18) if self.world.npcs.iter().any(|n| n.entity as i64 == ai(0)) => {
                let (anim, looped) = (ai(1), ai(2) != 0);
                let mut played = true;
                if let Some(n) = self.npc(ai(0)) {
                    played = n.force_anim(anim as i32, looped);
                    // A phantom follows the hero through a fog gate (m10_01 11015101).
                    if anim == ANIM_FOG_WALK {
                        n.fog_walk = FOG_WALK_DIST;
                    }
                }
                if !played {
                    self.host.log_once(bank, id, anim, "character animation not found:");
                }
            }
            (2004, 9) => {
                if let Some(n) = self.npc(ai(0)) {
                    n.special_anims(ai(1) as i32, ai(3) as i32);
                }
            }
            // CreateNpcPart (the tails: the gargoyle's 5350, 65 HP; the drake's 3430, 200).
            (2004, 22) => {
                let (part, group, hp) = (ai(1), ai(2), ai(3) as f32);
                let (damage_rate, body_rate) = (a.get(4).map_or(1.0, |x| x.f()), a.get(5).map_or(1.0, |x| x.f()));
                if let Some(n) = self.npc(ai(0)) {
                    n.parts.retain(|p| p.id != part);
                    n.parts.push(crate::actor::NpcPart { id: part, group, hp, max_hp: hp, damage_rate, body_rate });
                    if group != 1 {
                        crate::logln!("{}: part {part} (group {group}) has no hit region here", n.name);
                    }
                }
            }
            // SetNpcPartHp (up to its max unless allowed above).
            (2004, 23) => {
                if let Some(p) = self.npc(ai(0)).and_then(|n| n.parts.iter_mut().find(|p| p.id == ai(1))) {
                    p.hp = if ai(3) != 0 { ai(2) as f32 } else { (ai(2) as f32).min(p.max_hp) };
                }
            }
            // ChangeCharacterDispMask: 0 off, 1 on, 2 toggled (a cut tail is hidden: bit 0).
            (2004, 26) => {
                let bit = 1u64 << ai(1).clamp(0, 63);
                if let Some(n) = self.npc(ai(0)) {
                    n.disp_mask = match ai(2) {
                        0 => n.disp_mask & !bit,
                        1 => n.disp_mask | bit,
                        _ => n.disp_mask ^ bit,
                    };
                }
            }
            // ChangeCharacterHitMask (the cut tail's hit capsules: our tail hits stop with its
            // part's HP) and RequestCharacterAnimationReset (the next forced clip replaces it).
            (2004, 27) | (2004, 43) => {}
            (2003, 1) | (2003, 18) => {
                if ai(0) == PLAYER && ai(1) == ANIM_FOG_WALK {
                    // Walks through over ~1.5 s, a smooth move rather than a jump.
                    if let Some((_, h)) = &mut self.world.hero {
                        h.start_fog_walk(FOG_WALK_DIST);
                        crate::logln!("fog gate: hero walks through from {:?}", h.body.pos);
                    }
                } else if ai(0) == PLAYER {
                    // The mimic's bite (7521), lever pulls and other scripted moves.
                    let ok = self.world.hero.as_mut().is_some_and(|(_, h)| h.force_anim(ai(1) as i32));
                    if !ok {
                        self.host.log_once(bank, id, ai(1), "player animation not played:");
                    }
                } else if let Some(&o) = self.host.objects.get(&ai(0)) {
                    // The object's own animation (doors, gates, the boulder); without animation
                    // data, doors/levers with an ObjAct swing open.
                    let hero = self.hero_pos();
                    if self.host.fog_door_anim(o, ai(1) as i32, hero) || self.host.play_anim(o, ai(1) as i32, ai(2) != 0, false) {
                    } else if self.host.objacts.iter().any(|x| x.object == o) {
                        let from = self.hero_pos().unwrap_or(self.host.parts[o].0);
                        self.host.open_door(o, from, false);
                    } else {
                        self.host.log_once(bank, id, ai(0), &format!("no animation {} for object", ai(1)));
                    }
                }
            }
            // ShootBullet(team, producer, dummy, behaviour, angle x, y, z): from the producer
            // object's dummy, turned by the angles (Sen's arrow slits pass their own yaw).
            (2003, 5) => {
                let (producer, dummy, behavior) = (ai(1), ai(2), ai(3));
                let angles = [ai(4) as f32, ai(5) as f32, ai(6) as f32];
                let from = self.host.objects.get(&producer).and_then(|&o| self.host.dummies.get(o)?.iter().find(|d| d.id as i64 == dummy).copied());
                match (from, crate::bullet::def(&self.world.params, behavior)) {
                    (Some(d), Some(def)) => {
                        let dir = crate::bullet::aim(angles, d.local);
                        crate::logln!("bullet {} (behaviour {behavior}) from {producer} at {:?} towards {:?}", def.id, d.pos, dir);
                        self.world.bullets.push(crate::bullet::Bullet::new(def, d.pos, dir, producer));
                        self.world.bullets_fired += 1;
                    }
                    _ => self.host.log_once(bank, id, producer, &format!("bullet {behavior} not fired from dummy {dummy} of")),
                }
            }
            (2011, 1) => self.host.set_hit(ai(0), ai(1) != 0),
            // ActivateMapPart(entity, state).
            (2012, 1) => {
                if ai(1) == 0 {
                    self.host.parts_off.insert(ai(0));
                } else {
                    self.host.parts_off.remove(&ai(0));
                }
            }
            // SetAreaDrawParamBankSlotIndex(area, slot): this map's area only.
            (2003, 19) => {
                if self.host.map.0 == ai(0) {
                    self.host.drawparam_slot = ai(1).clamp(0, 9) as u8;
                }
            }
            // CreateDamagingObject(flag, entity, dummy poly, behaviour, target, radius, lifespan,
            // repetition): strikes from the dummy poly as the object moves; lifespan 0 lasts.
            (2005, 9) => {
                let obj = self.host.objects.get(&ai(1)).copied();
                match (obj, crate::combat::behavior_attack(&self.world.params, ai(3))) {
                    (Some(obj), Some(atk)) => {
                        let (radius, life, repeat) = (a.get(5).map_or(0.5, |x| x.f()), a.get(6).map_or(1.0, |x| x.f()), a.get(7).map_or(0.0, |x| x.f()));
                        crate::logln!("damage object on part {obj}: behaviour {} radius {radius} for {life} s, every {repeat} s", ai(3));
                        self.host.damagers.push(Damager::new(obj, ai(2) as i16, radius, life, repeat, atk));
                    }
                    _ => self.host.log_once(bank, id, ai(1), "damage object not created:"),
                }
            }
            (2005, 7) => {
                if let Some(&o) = self.host.objects.get(&ai(0)) {
                    let hero = self.hero_pos();
                    if self.host.fog_door_anim(o, ai(1) as i32, hero) || self.host.play_anim(o, ai(1) as i32, false, true) {
                    } else if self.host.objacts.iter().any(|x| x.object == o) {
                        let from = self.hero_pos().unwrap_or(self.host.parts[o].0);
                        self.host.open_door(o, from, true);
                        for x in self.host.objacts.iter_mut().filter(|x| x.object == o) {
                            x.used = true;
                        }
                    } else {
                        self.host.log_once(bank, id, ai(0), &format!("no animation {} for object", ai(1)));
                    }
                }
            }
            (2003, 11) => {
                let (e, name) = (ai(1), ai(3));
                self.host.ui.boss_bars.retain(|b| b.0 != e);
                if ai(0) != 0 {
                    self.host.ui.boss_bars.push((e, name));
                }
            }
            (2003, 12) => {
                // The entity doubles as the GameAreaParam row holding the boss soul reward.
                let souls = self.world.params.int("GameAreaParam", ai(0), "bonusSoul_single").unwrap_or(0);
                crate::logln!("boss {} defeated: +{souls} souls", ai(0));
                self.world.progress.souls += souls.max(0);
                // The fight is over: every boss bar goes, the partner's too (the second Bell
                // Gargoyle's bar 1010801 stayed up after HandleBossDefeat(1010800), the event
                // that waits for both).
                self.host.ui.boss_bars.clear();
                self.host.ui.banner = Some((1, BANNER_TIME));
                // A Warrior of Sunlight's phantom (Solaire) still standing earns the hero a
                // Sunlight Medal. Wikidot: "Upon clearing a boss, all party members are awarded
                // a Sunlight Medal if the survivors include at least one Gold Phantom (...,
                // including NPC Phantom Knight Solaire)"; fextralife: "make sure he lives until
                // the end".
                let gold = self.host.phantoms.iter().any(|s| {
                    self.world.npcs.iter().any(|n| n.entity as i64 == s.npc && n.ally && n.enabled && !n.dead() && !n.leaving && n.human.as_ref().is_some_and(|h| h.vow == crate::actor::SUNLIGHT_VOW))
                });
                if gold {
                    let medal = crate::inventory::Item { kind: crate::inventory::ItemKind::Goods, id: crate::actor::SUNLIGHT_MEDAL, num: 1 };
                    self.host.give(self.world, vec![medal]);
                }
                // The area's boss is dead: summoned phantoms go home.
                self.host.send_phantoms_home(self.world, flags);
            }
            // PlaceNpcSummonSign(signType, npc, spawn point region, summon flag, dismissal flag).
            (2003, 25) => {
                let (npc, region) = (ai(1), ai(2));
                let busy = self.host.signs.iter().chain(&self.host.phantoms).chain(self.host.summoning.as_ref().map(|s| &s.0)).any(|s| s.npc == npc);
                match self.host.regions.get(&region).map(|r| r.pos) {
                    Some(at) if !busy => {
                        crate::logln!("summon sign: npc {npc} at {at:?}");
                        self.host.signs.push(SummonSign { npc, at, summon_flag: ai(3), dismiss_flag: ai(4), kind: ai(0) });
                    }
                    Some(_) => {}
                    None => self.host.log_once(bank, id, region, "summon sign region missing:"),
                }
            }
            (2003, 15) => self.host.ui.boss_bars.retain(|b| b.0 != ai(0)),
            (2007, 1) | (2007, 3) | (2007, 4) => self.host.ui.message(Prompt::Msg(ai(0))),
            (2007, 2) => self.host.ui.banner = Some((ai(0), BANNER_TIME)),
            // SetVisibilityOfMessage(message entity, state).
            (2003, 26) => {
                let mut found = false;
                for m in self.host.floor_messages.iter_mut().filter(|m| m.entity == ai(0)) {
                    m.visible = ai(1) != 0;
                    found = true;
                }
                if !found {
                    self.host.log_once(bank, id, ai(0), "floor message not loaded:");
                }
            }
            (2003, 4) | (2003, 36) => {
                let items = crate::inventory::award_lot(&self.world.params, ai(0), flags, &mut self.world.rng);
                self.host.give(self.world, items);
            }
            (2003, 14) => {
                let m = format!("m{:02}_{:02}_00_00", ai(0), ai(1));
                crate::logln!("warp player to {m} region {}", ai(2));
                self.host.warp = Some((m, ai(2)));
            }
            // Cutscenes (`remo`): queued for the game to play. The ones that move the player warp
            // afterwards and play in the destination, e.g. the crow carrying the hero from the
            // Asylum ledge to Firelink (event 11810000: 180125 here, then 100225 at m10_02
            // point 1022100).
            (2002, 2) | (2002, 4) => {
                let m = format!("m{:02}_{:02}_00_00", ai(3), ai(4));
                crate::logln!("cutscene {}: then warp player to {m} point {}", ai(0), ai(2));
                let here = m == format!("m{:02}_{:02}_00_00", self.host.map.0, self.host.map.1);
                self.host.cutscenes.push((ai(0), (!here).then(|| m.clone())));
                self.host.warp = Some((m, ai(2)));
            }
            (2002, 1) | (2002, 3) | (2002, 5) => {
                crate::logln!("cutscene {}", ai(0));
                self.host.cutscenes.push((ai(0), None));
            }
            (2005, 4) => {
                // SetObjectTreasureState(object, state): treasures placed on that object (by
                // position only for treasures whose part is not loaded: the Asylum's ten classes'
                // corpses share their spots, each holding only its class's weapons).
                if let Some(&o) = self.host.objects.get(&ai(0)) {
                    let pos = self.host.parts[o].0;
                    for t in self.host.treasures.iter_mut().filter(|t| t.part == Some(o) || t.part.is_none() && dist2(t.pos, pos) < 0.01) {
                        t.disabled = ai(1) == 0;
                    }
                }
            }
            (2003, 24) => {
                if let Some(k) = crate::inventory::ItemKind::from_event(ai(0)) {
                    let n = self.world.inventory.count(k, ai(1));
                    self.world.inventory.remove(k, ai(1), n);
                }
            }
            (2005, 1) | (2005, 2) | (2005, 3) => {
                let Some(&o) = self.host.objects.get(&ai(0)) else {
                    self.host.log_once(bank, id, ai(0), "object not loaded:");
                    return true;
                };
                let hide = match id {
                    1 => true,
                    2 => false,
                    _ => ai(1) == 0,
                };
                self.host.set_hidden(o, hide);
            }
            // ReproduceObjectDestruction(object, slot): it was destroyed before (a reload after the
            // event that broke it: the Burg's crate 1011103 by its ambusher): gone at once, its
            // collision too, without breaking again.
            (2005, 8) => match self.host.objects.get(&ai(0)).copied() {
                Some(o) => {
                    for (i, b) in self.world.breakables.iter_mut().enumerate().filter(|(_, b)| b.part == o) {
                        if b.intact() {
                            b.state = crate::dynamic::BreakState::Gone;
                            self.world.broken.push(i);
                        }
                    }
                    self.host.set_hidden(o, true);
                }
                None => self.host.log_once(bank, id, ai(0), "object not loaded:"),
            },
            // SetObjectInvulnerability(object, state): 1 blows can't break it, 0 they can.
            (2005, 13) => match self.host.objects.get(&ai(0)).copied() {
                Some(o) => {
                    for b in self.world.breakables.iter_mut().filter(|b| b.part == o) {
                        b.invulnerable = ai(1) != 0;
                    }
                }
                None => self.host.log_once(bank, id, ai(0), "object not loaded:"),
            },
            // InitializeObjAct(entity, param, index): the ObjAct is ready for use again (the
            // church gate's lever once its gate stands open).
            (2005, 5) => {
                let e = ai(0);
                let o = self.host.objects.get(&e).copied();
                for x in self.host.objacts.iter_mut().filter(|x| x.entity == e || Some(x.object) == o) {
                    (x.enabled, x.used) = (true, false);
                }
            }
            (2005, 6) | (2005, 14) => {
                let on = ai(if id == 6 { 2 } else { 3 }) != 0;
                let e = ai(0);
                let o = self.host.objects.get(&e).copied();
                for x in self.host.objacts.iter_mut().filter(|x| x.entity == e || Some(x.object) == o) {
                    x.enabled = on;
                    // Re-enabled: usable again (a lift's call lever works every time).
                    if on {
                        x.used = false;
                    }
                }
                if let (false, Some(o)) = (on, o) {
                    self.host.fog_door_shut(o);
                }
            }
            // RegisterBonfire(flag, object, reach, angle, standard kindling level); registering
            // again raises the level (Firelink: 10, then 30 once 11020108 is set).
            (2009, 3) => {
                let (flag, e, dist, kindle) = (ai(0), ai(1), a[2].f(), ai(4));
                match self.host.objects.get(&e) {
                    Some(&object) => match self.host.bonfires.iter_mut().find(|b| b.object == object) {
                        Some(b) => b.kindle = kindle,
                        None => self.host.bonfires.push(Bonfire { flag, object, dist: dist.max(2.0), kindle }),
                    },
                    None => self.host.log_once(bank, id, e, "bonfire object not loaded:"),
                }
            }
            (2009, 0) => {}
            // SetMapSoundState(entity, on).
            (2010, 3) => {
                let mut found = false;
                for s in self.host.sounds.iter_mut().filter(|s| s.entity == ai(0)) {
                    s.on = ai(1) != 0;
                    found = true;
                }
                if !found {
                    self.host.log_once(bank, id, ai(0), "sound not in the map:");
                }
            }
            // PlaySe(entity, sound type, sound id).
            (2010, 2) => {
                if let Some(name) = crate::msb::Sound::event_name(ai(1) as i32, ai(2) as i32) {
                    let at = self.host.entity_pos(self.world, ai(0));
                    self.host.sound_requests.push((name, at));
                }
            }
            // SetRespawnPoint / SetPlayerRespawnPoint: a respawn point's region (its yaw as the
            // map's start point's: the hero faces the opposite way).
            (2003, 20) | (2003, 23) => {
                if let Some(r) = self.host.regions.get(&ai(0)) {
                    self.world.spawn = (r.pos, r.rot[1].to_radians() + std::f32::consts::PI);
                } else if let Some(p) = self.host.entity_pos(self.world, ai(0)) {
                    self.world.spawn.0 = p;
                }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::msb::Shape;

    fn host() -> Host {
        let mut h = Host { map: (10, 1), ..Default::default() };
        h.regions.insert(500, Region { name: "r".into(), entity_id: 500, shape: Shape::Box { width: 4.0, depth: 4.0, height: 3.0 }, pos: [10.0, 0.0, 0.0], rot: [0.0; 3] });
        h.parts = vec![([0.0, 0.0, 5.0], [-1.0, 0.0, 4.9], [1.0, 2.5, 5.1])];
        h.vis = vec![ObjVis::default()];
        h.objects.insert(700, 0);
        h
    }

    fn world() -> World {
        let mut w = World::new(GameParams::default(), 30.0);
        w.hero = Some((0, crate::actor::Hero::new([0.0, 0.0, 0.0], 0.0, crate::actor::Clips::default())));
        w
    }

    /// Boss music: off from the start (event 0), on when the fight starts, heard only in its
    /// region; `PlaySe` asks for an event sound where its entity is.
    #[test]
    fn map_music_follows_sound_state_and_region() {
        let (mut h, mut w) = (host(), world());
        let arena = h.regions[&500].clone();
        h.sounds.push(MapSound { entity: 1013800, sound_type: crate::msb::SOUND_BGM, sound_id: 100100000, region: Some(arena), on: true });
        h.sounds.push(MapSound { entity: 1013801, sound_type: crate::msb::SOUND_AMBIENCE, sound_id: 100100001, region: None, on: true });
        let mut f = Flags::new();
        let mut b = Bind { host: &mut h, world: &mut w };
        assert!(b.command(2010, 3, &[Arg::I(1013800), Arg::I(0)], &mut f));
        assert_eq!(b.host.music([10.0, 1.0, 0.0]), None, "switched off");
        assert!(b.command(2010, 3, &[Arg::I(1013800), Arg::I(1)], &mut f));
        assert_eq!(b.host.music([10.0, 1.0, 0.0]).as_deref(), Some("m100100000"));
        assert_eq!(b.host.music([0.0, 0.0, 0.0]), None, "outside the arena");
        assert!(b.command(2010, 2, &[Arg::I(700), Arg::I(3), Arg::I(125200000)], &mut f));
        assert_eq!(b.host.sound_requests, vec![("o125200000".to_string(), Some([0.0, 0.0, 5.0]))]);
    }

    #[test]
    fn area_map_and_item_conditions() {
        let (mut h, mut w) = (host(), world());
        let f = Flags::new();
        let mut b = Bind { host: &mut h, world: &mut w };
        let inside = |b: &mut Bind| b.condition(3, 2, &[Arg::I(0), Arg::I(1), Arg::I(PLAYER), Arg::I(500)], &f);
        assert_eq!(inside(&mut b), Some(false));
        b.world.hero.as_mut().unwrap().1.body.pos = [10.5, 1.0, -1.0];
        assert_eq!(inside(&mut b), Some(true));
        assert_eq!(b.condition(3, 8, &[Arg::I(0), Arg::I(1), Arg::I(10), Arg::I(1)], &f), Some(true));
        assert_eq!(b.condition(3, 4, &[Arg::I(0), Arg::I(3), Arg::I(2001), Arg::I(1)], &f), Some(false));
        assert_eq!(b.condition(99, 0, &[], &f), None);
    }

    #[test]
    fn objact_door_needs_interact_then_fires_once_and_swings_away() {
        let (mut h, mut w) = (host(), world());
        h.objacts.push(ObjAct { entity: 11010160, object: 0, msg: 10010400, fail_msg: -1, key: None, pass_flag: -1, anim: -1, player_anim: -1, state: 0, flag: 0, enabled: true, pending: false, used: false });
        let mut f = Flags::new();
        w.hero.as_mut().unwrap().1.body.pos = [0.0, 0.0, 4.0];
        h.begin_frame(false);
        h.end_frame(&mut w, &mut f, 0.1);
        assert_eq!(h.ui.prompt, Some(Prompt::Msg(10010400)));
        let cond = |h: &mut Host, w: &mut World| Bind { host: h, world: w }.condition(5, 2, &[Arg::I(0), Arg::I(11010160)], &Flags::new());
        assert_eq!(cond(&mut h, &mut w), Some(false));
        h.begin_frame(true);
        h.end_frame(&mut w, &mut f, 0.1);
        assert_eq!(cond(&mut h, &mut w), Some(true));
        assert_eq!(cond(&mut h, &mut w), Some(true), "every event sees it this frame");
        h.end_frame(&mut w, &mut f, 0.1);
        assert_eq!(cond(&mut h, &mut w), Some(false), "for one frame");
        assert!(!h.solid(0) && h.dirty.contains(&0));
        for _ in 0..20 {
            h.end_frame(&mut w, &mut f, 0.1);
        }
        // Fully open: the door's far end swung away from the hero standing at z=4.
        let p = h.transform(0, [1.0, 1.0, 5.0]);
        assert!((p[0] + 1.0).abs() < 1e-3 && (p[2] - 7.0).abs() < 1e-3, "{p:?}");
    }

    /// MSB ObjAct states: the Burg's church-gate lever (2) flips its flag 61010610 on every pull
    /// and is armed again by its scripts (SetObjActState / InitializeObjAct); a door (1) sets
    /// its flag and stands open on the next load; an ObjAct without a flag (entity 0) doesn't
    /// take flag 0 as a record of its use.
    #[test]
    fn objact_states_lever_flips_both_ways_and_doors_stay_open() {
        let lever = ObjAct { entity: 11010600, object: 0, msg: 10010400, fail_msg: -1, key: None, pass_flag: -1, anim: -1, player_anim: -1, state: 2, flag: 61010610, enabled: true, pending: false, used: false };
        let (mut h, mut w) = (host(), world());
        h.objacts.push(lever.clone());
        let mut f = Flags::new();
        w.hero.as_mut().unwrap().1.body.pos = [0.0, 0.0, 4.0];
        let pull = |h: &mut Host, w: &mut World, f: &mut Flags| {
            h.begin_frame(true);
            h.end_frame(w, f, 0.1);
        };
        pull(&mut h, &mut w, &mut f);
        assert!(f[&61010610] && h.objacts[0].used, "first pull: on");
        pull(&mut h, &mut w, &mut f);
        assert!(f[&61010610], "used until its script arms it again");
        assert!(Bind { host: &mut h, world: &mut w }.command(2005, 6, &[Arg::I(11010600), Arg::I(-1), Arg::I(1)], &mut f));
        pull(&mut h, &mut w, &mut f);
        assert!(!f[&61010610], "second pull: off");
        assert!(Bind { host: &mut h, world: &mut w }.command(2005, 5, &[Arg::I(700), Arg::I(-1), Arg::I(-1)], &mut f));
        assert!(!h.objacts[0].used, "InitializeObjAct arms it too");
        // A door sets its flag; on the next load it stands open and can't be used again.
        let door = ObjAct { entity: 11010191, state: 1, flag: 61010504, ..lever.clone() };
        let (mut h, mut w) = (host(), world());
        h.objacts.push(door.clone());
        let mut f = Flags::new();
        w.hero.as_mut().unwrap().1.body.pos = [0.0, 0.0, 4.0];
        pull(&mut h, &mut w, &mut f);
        assert!(f[&61010504]);
        let (mut h, mut w) = (host(), world());
        h.objacts.push(door);
        h.end_frame(&mut w, &mut f, 0.1);
        assert!(h.objacts[0].used, "open on the next load");
        // No flag of its own: flag 0 (event 0's) is no record of its use.
        let (mut h, mut w) = (host(), world());
        h.objacts.push(ObjAct { entity: 0, state: 1, flag: 0, ..lever });
        let mut f = Flags::from([(0, true)]);
        h.end_frame(&mut w, &mut f, 0.1);
        assert!(!h.objacts[0].used);
    }

    #[test]
    fn locked_objact_shows_failure_message() {
        let (mut h, mut w) = (host(), world());
        h.objacts.push(ObjAct { entity: 1, object: 0, msg: 10010400, fail_msg: 10010160, key: Some(2002), pass_flag: 777, anim: -1, player_anim: -1, state: 0, flag: 0, enabled: true, pending: false, used: false });
        let mut f = Flags::new();
        w.hero.as_mut().unwrap().1.body.pos = [0.0, 0.0, 4.0];
        h.begin_frame(true);
        h.end_frame(&mut w, &mut f, 0.1);
        assert!(!h.objacts[0].pending && h.ui.messages[0].0 == Prompt::Msg(10010160));
        f.insert(777, true);
        h.begin_frame(true);
        h.end_frame(&mut w, &mut f, 0.1);
        assert!(h.objacts[0].pending);
    }

    #[test]
    fn key_items_treasures_and_drops() {
        use crate::inventory::{Item, ItemKind};
        let (mut h, mut w) = (host(), world());
        crate::gameparam::tests::table(&mut w.params, "ItemLotParam", &["lotItemId01", "lotItemCategory01", "lotItemBasePoint01", "lotItemNum01", "getItemFlagId"], &[(500, &[2002.0, 1073741824.0, 100.0, 1.0, 900.0])]);
        let mut f = Flags::new();
        // Item condition before/after owning the key (possession state 1 = owns).
        let owns = |h: &mut Host, w: &mut World, f: &Flags| Bind { host: h, world: w }.condition(3, 4, &[Arg::I(0), Arg::I(3), Arg::I(2002), Arg::I(1)], f);
        assert_eq!(owns(&mut h, &mut w, &f), Some(false));
        // Treasure pickup awards the lot once.
        h.treasures.push(Treasure { lots: vec![500], pos: [0.0, 0.0, 0.5], object: None, part: None, disabled: false });
        w.hero.as_mut().unwrap().1.body.pos = [0.0, 0.0, 0.0];
        h.begin_frame(true);
        h.end_frame(&mut w, &mut f, 0.1);
        assert_eq!(w.inventory.count(ItemKind::Goods, 2002), 1);
        assert!(f[&900] && h.ui.got == [Item { kind: ItemKind::Goods, id: 2002, num: 1 }], "in the item box");
        // DS1's band: the item box's OK once it has been up a moment, else the latest event
        // message over the action prompt.
        let mut ui = Ui { prompt: Some(Prompt::Text("Pick up")), ..Ui::default() };
        assert_eq!(ui.band(true), Some(Band::Action(&Prompt::Text("Pick up"))));
        assert_eq!(ui.band(false), None, "no prompt under a menu");
        ui.message(Prompt::Msg(10010160));
        assert_eq!(ui.band(true), Some(Band::Message(&Prompt::Msg(10010160))));
        ui.message(Prompt::Floor(9000));
        assert_eq!(ui.band(true), Some(Band::Message(&Prompt::Msg(10010160))), "floor messages show elsewhere");
        ui.got.push(Item { kind: ItemKind::Goods, id: 2002, num: 1 });
        assert_eq!(ui.band(true), None);
        ui.got_time = GOT_OK_DELAY;
        assert_eq!(ui.band(true), Some(Band::Ok));
        // It stays up a moment; the action button closes it, and that press does nothing else.
        for _ in 0..10 {
            h.begin_frame(false);
            h.end_frame(&mut w, &mut f, 0.1);
        }
        assert_eq!(h.ui.got.len(), 1);
        h.begin_frame(true);
        assert!(h.ui.got.is_empty() && !h.interact, "closed, the press spent");
        h.end_frame(&mut w, &mut f, 0.1);
        // Unpressed, it stays: only the press closes it, as in the original.
        h.ui.got.push(Item { kind: ItemKind::Goods, id: 2002, num: 1 });
        h.ui.got_time = 0.0;
        for _ in 0..100 {
            h.begin_frame(false);
            h.end_frame(&mut w, &mut f, 0.1);
        }
        assert_eq!(h.ui.got.len(), 1, "still up after 10 s");
        h.begin_frame(true);
        assert!(h.ui.got.is_empty(), "the press closes it");
        h.end_frame(&mut w, &mut f, 0.1);
        // Another item while it is up joins it and gets the full time.
        h.ui.got.push(Item { kind: ItemKind::Goods, id: 2002, num: 1 });
        h.ui.got_time = 1.0;
        h.give(&mut w, vec![Item { kind: ItemKind::Goods, id: 380, num: 1 }]);
        assert_eq!((h.ui.got.len(), h.ui.got_time), (2, 0.0));
        h.ui.got.clear();
        h.begin_frame(true);
        h.end_frame(&mut w, &mut f, 0.1);
        assert_eq!(w.inventory.count(ItemKind::Goods, 2002), 1);
        assert_eq!(owns(&mut h, &mut w, &f), Some(true));
        // The key opens a locked door without its pass flag.
        h.objacts.push(ObjAct { entity: 1, object: 0, msg: 10010400, fail_msg: 10010160, key: Some(2002), pass_flag: 777, anim: -1, player_anim: -1, state: 0, flag: 0, enabled: true, pending: false, used: false });
        w.hero.as_mut().unwrap().1.body.pos = [0.0, 0.0, 4.0];
        h.begin_frame(true);
        h.end_frame(&mut w, &mut f, 0.1);
        assert!(h.objacts[0].pending);
        // Enemy drops lie on the ground until picked up.
        let drop = |id| crate::game::Drop { pos: [0.0, 0.0, 20.0], items: vec![(Item { kind: ItemKind::Weapon, id, num: 1 }, 8100)], from: -1 };
        w.drops.push(drop(203000));
        w.hero.as_mut().unwrap().1.body.pos = [0.0, 0.0, 19.5];
        h.begin_frame(true);
        h.end_frame(&mut w, &mut f, 0.1);
        assert!(w.drops.is_empty() && w.inventory.count(ItemKind::Weapon, 203000) == 1 && f[&8100], "taken, and its lot flag set");
        // The same unique item dropped again: its flag is set, so the drop isn't there.
        w.drops.push(drop(203000));
        h.begin_frame(true);
        h.end_frame(&mut w, &mut f, 0.1);
        assert!(w.drops.is_empty() && w.inventory.count(ItemKind::Weapon, 203000) == 1, "no second one");
    }

    #[test]
    fn bonfire_lights_then_rests() {
        let (mut h, mut w) = (host(), world());
        let mut f = Flags::new();
        assert!(Bind { host: &mut h, world: &mut w }.command(2009, 3, &[Arg::I(11010984), Arg::I(700), Arg::F(2.0), Arg::F(180.0), Arg::I(0)], &mut f));
        w.hero.as_mut().unwrap().1.body.pos = [0.0, 0.0, 4.0];
        h.begin_frame(true);
        h.end_frame(&mut w, &mut f, 0.1);
        assert!(crate::event::flag(&f, 11010984));
        assert_eq!(h.ui.banner.map(|b| b.0), Some(13));
        w.hero.as_mut().unwrap().1.hp = 1.0;
        // On the ground, free: he can sit down to rest.
        w.hero.as_mut().unwrap().1.body.grounded = true;
        h.begin_frame(true);
        h.end_frame(&mut w, &mut f, 0.1);
        assert!(h.rested);
        let hero = &w.hero.as_ref().unwrap().1;
        assert_eq!(hero.hp, hero.max_hp);
        assert_eq!(w.spawn.0, [0.0, 0.0, 4.0]);
        assert_eq!(w.home.as_ref().map(|h| h.pos), Some([0.0, 0.0, 4.0]));
    }

    /// A floor message under the hero's feet beside a bonfire: the bonfire has the button and the
    /// prompt; with nothing else in reach the message is read.
    #[test]
    fn floor_messages_yield_the_button_to_other_prompts() {
        let (mut h, mut w) = (host(), world());
        let mut f = Flags::new();
        assert!(Bind { host: &mut h, world: &mut w }.command(2009, 3, &[Arg::I(11010984), Arg::I(700), Arg::F(2.0), Arg::F(180.0), Arg::I(0)], &mut f));
        w.hero.as_mut().unwrap().1.body.pos = [0.0, 0.0, 4.0];
        h.floor_messages.push(FloorMessage { entity: -1, msg: 9019, pos: [0.0, 0.0, 4.0], yaw: 0.0, visible: true });
        h.begin_frame(true);
        h.end_frame(&mut w, &mut f, 0.1);
        assert!(crate::event::flag(&f, 11010984), "the bonfire was lit");
        assert!(h.ui.messages.iter().all(|m| m.0 != Prompt::Floor(9019)), "the message wasn't read");
        h.begin_frame(false);
        h.end_frame(&mut w, &mut f, 0.1);
        assert_eq!(h.ui.prompt, Some(Prompt::Text("Rest at bonfire")));
        h.bonfires.clear();
        h.begin_frame(true);
        h.end_frame(&mut w, &mut f, 0.1);
        assert_eq!(h.ui.prompt, Some(Prompt::Msg(MSG_READ_MESSAGE)));
        assert!(h.ui.messages.iter().any(|m| m.0 == Prompt::Floor(9019)), "read");
        // The second press closes it, the third reads it again.
        h.begin_frame(true);
        h.end_frame(&mut w, &mut f, 0.1);
        assert!(h.ui.messages.iter().all(|m| m.0 != Prompt::Floor(9019)), "closed");
        h.begin_frame(true);
        h.end_frame(&mut w, &mut f, 0.1);
        assert!(h.ui.messages.iter().any(|m| m.0 == Prompt::Floor(9019)), "read again");
        // Hidden (Seek Guidance): nothing.
        h.floor_messages[0].visible = false;
        h.begin_frame(false);
        h.end_frame(&mut w, &mut f, 0.1);
        assert_eq!(h.ui.prompt, None);
    }

    /// The wikis: no resting while phantoms are summoned or an enemy is near; the
    /// flame shrinks as if unlit. openDS: no bonfire prompt then, and no fire drawn.
    #[test]
    fn bonfires_are_out_of_use_with_phantoms_or_an_enemy_upon_the_hero() {
        let mut chr = crate::game::tests::chr();
        let mut w = crate::game::tests::world(&mut chr, 50.0);
        let mut h = host();
        let mut f = Flags::new();
        f.insert(11010984, true);
        assert!(Bind { host: &mut h, world: &mut w }.command(2009, 3, &[Arg::I(11010984), Arg::I(700), Arg::F(2.0), Arg::F(180.0), Arg::I(0)], &mut f));
        w.hero.as_mut().unwrap().1.body.pos = [0.0, 0.0, 4.0];
        let offered = |h: &mut Host, w: &mut World, f: &mut Flags| {
            h.begin_frame(false);
            h.end_frame(w, f, 0.1);
            h.ui.prompt.clone()
        };
        // The enemy (1.2 m from the origin, 2.8 m from the hero) idles: the bonfire is usable.
        assert_eq!(offered(&mut h, &mut w, &mut f), Some(Prompt::Text("Rest at bonfire")));
        assert_eq!(crate::fx::effects(&h, &w, &f).fires.len(), 1);
        w.npcs[0].state = crate::actor::AiState::Chase;
        assert!(h.bonfires_blocked(&w));
        assert_eq!(offered(&mut h, &mut w, &mut f), None, "an enemy upon him");
        assert!(crate::fx::effects(&h, &w, &f).fires.is_empty(), "the flame is out");
        // The same NPC as a summoned phantom.
        (w.npcs[0].state, w.npcs[0].entity, w.npcs[0].ally) = (crate::actor::AiState::Idle, 6540, true);
        h.phantoms.push(SummonSign { npc: 6540, at: [0.0; 3], summon_flag: 1, dismiss_flag: 2, kind: 0 });
        assert_eq!(offered(&mut h, &mut w, &mut f), None, "a phantom summoned");
        assert!(crate::fx::effects(&h, &w, &f).fires.is_empty());
        h.phantoms.clear();
        assert_eq!(offered(&mut h, &mut w, &mut f), Some(Prompt::Text("Rest at bonfire")));
    }

    #[test]
    fn object_hide_boss_bar_and_fog_walk() {
        let (mut h, mut w) = (host(), world());
        let mut f = Flags::new();
        let mut b = Bind { host: &mut h, world: &mut w };
        assert!(b.command(2005, 3, &[Arg::I(700), Arg::I(0)], &mut f));
        assert!(b.host.vis[0].hidden && !b.host.solid(0));
        assert_eq!(b.condition(5, 0, &[Arg::I(0), Arg::I(1), Arg::I(700)], &f), Some(true));
        assert!(b.command(2003, 11, &[Arg::I(1), Arg::I(1500), Arg::I(0), Arg::I(5350)], &mut f));
        assert_eq!(b.host.ui.boss_bars, vec![(1500, 5350)]);
        assert!(b.command(2003, 11, &[Arg::I(0), Arg::I(1500), Arg::I(0), Arg::I(5350)], &mut f));
        assert!(b.host.ui.boss_bars.is_empty());
        crate::gameparam::tests::table(&mut b.world.params, "GameAreaParam", &["bonusSoul_single"], &[(1500, &[2000.0])]);
        let souls = b.world.progress.souls;
        assert!(b.command(2003, 11, &[Arg::I(1), Arg::I(1500), Arg::I(0), Arg::I(5350)], &mut f));
        assert!(b.command(2003, 12, &[Arg::I(1500)], &mut f));
        assert!(b.host.ui.boss_bars.is_empty() && b.host.ui.banner.map(|b| b.0) == Some(1));
        assert_eq!(b.world.progress.souls, souls + 2000);
        assert!(b.command(2003, 18, &[Arg::I(PLAYER), Arg::I(ANIM_FOG_WALK), Arg::I(0), Arg::I(0), Arg::I(0)], &mut f));
        // No jump: the hero walks through (`Hero::start_fog_walk`), facing +Z here.
        let h = &b.world.hero.as_ref().unwrap().1;
        assert_eq!(h.body.pos, [0.0, 0.0, 0.0]);
        assert_eq!(h.fog_walk, Some(([0.0, 1.0], FOG_WALK_DIST)));
    }

    #[test]
    fn set_and_clear_speffects_on_the_player_and_npcs() {
        let (mut h, mut w) = (host(), world());
        crate::gameparam::tests::table(&mut w.params, "SpEffectParam", &["effectEndurance", "physicsAttackPowerRate"], &[(2010, &[-1.0, 1.5])]);
        let mut f = Flags::new();
        let mut b = Bind { host: &mut h, world: &mut w };
        assert!(b.command(2004, 8, &[Arg::I(PLAYER), Arg::I(2010)], &mut f));
        assert!(b.world.hero.as_ref().unwrap().1.effects.has(2010));
        assert_eq!(b.world.hero.as_ref().unwrap().1.effects.mods().attack(100.0), 150.0);
        assert!(b.command(2004, 21, &[Arg::I(PLAYER), Arg::I(2010)], &mut f));
        assert!(!b.world.hero.as_ref().unwrap().1.effects.has(2010));
        // Unknown characters and rows are logged, not fatal.
        assert!(b.command(2004, 8, &[Arg::I(1234), Arg::I(2010)], &mut f));
        assert!(b.command(2004, 8, &[Arg::I(PLAYER), Arg::I(999)], &mut f));
    }

    /// SetCharacterTeamType (the Asylum's hollowed Oscar 6024: 9, hostile ally), the same with
    /// leaving the pose (44), and SetCharacterGravity / SetCharacterMapHits (the Burg's drake).
    /// Solaire's sign at the Bell Gargoyles' fog (m10_01 11015100):
    /// PlaceNpcSummonSign puts it at the region; a hollow hero sees nothing, a human one gets
    /// "Phantom Sign", then "Summon this phantom?"; OK summons the phantom at the sign a few
    /// seconds later (its summon flag on: Solaire then follows through the fog, 11015101).
    /// The scripts' backread check finds him though he is disabled. Killed, he is vanquished.
    #[test]
    fn npc_summon_sign_asks_then_summons_a_phantom() {
        let mut chr = crate::game::tests::chr();
        let mut w = crate::game::tests::world(&mut chr, 50.0);
        w.npcs[0].entity = 6540;
        w.npcs[0].enabled = false;
        let mut h = host();
        let mut f = Flags::new();
        let mut b = Bind { host: &mut h, world: &mut w };
        assert_eq!(b.condition(4, 7, &[Arg::I(0), Arg::I(6540), Arg::I(1)], &f), Some(true), "backread though disabled");
        assert!(b.command(2003, 25, &[Arg::I(0), Arg::I(6540), Arg::I(500), Arg::I(11015102), Arg::I(11015106)], &mut f));
        assert!(b.command(2003, 25, &[Arg::I(0), Arg::I(6540), Arg::I(500), Arg::I(11015102), Arg::I(11015106)], &mut f));
        assert_eq!(h.signs, vec![SummonSign { npc: 6540, at: [10.0, 0.0, 0.0], summon_flag: 11015102, dismiss_flag: 11015106, kind: 0 }], "placed once");
        w.hero.as_mut().unwrap().1.body.pos = [10.5, 0.0, 0.3];
        w.progress.human = false;
        h.begin_frame(true);
        h.end_frame(&mut w, &mut f, 0.1);
        assert_eq!((h.ui.prompt.clone(), h.sign_question), (None, None), "hollow: no sign");
        w.progress.human = true;
        h.begin_frame(false);
        h.end_frame(&mut w, &mut f, 0.1);
        assert_eq!(h.ui.prompt, Some(Prompt::Msg(MSG_SIGN)));
        h.begin_frame(true);
        h.end_frame(&mut w, &mut f, 0.1);
        assert_eq!(h.sign_question, Some(0));
        h.answer_sign(false);
        assert_eq!((h.sign_question, h.signs.len()), (None, 1), "CANCEL keeps the sign");
        h.sign_question = Some(0);
        h.answer_sign(true);
        assert!(h.signs.is_empty() && h.summoning.is_some());
        for _ in 0..(SUMMON_TIME / 0.1) as usize + 2 {
            h.begin_frame(false);
            h.end_frame(&mut w, &mut f, 0.1);
        }
        let n = &w.npcs[0];
        assert!(n.enabled && n.ally && n.ai && !n.stats.hostile && n.pos == [10.0, 0.0, 0.0]);
        assert_eq!((f.get(&11015102), h.phantoms.len()), (Some(&true), 1));
        assert!(h.ui.messages.iter().any(|m| matches!(&m.0, Prompt::Named(MSG_SUMMONED, _))));
        // Killed: vanquished, his dismissal flag on.
        w.npcs[0].stats.hp = 1.0;
        w.npcs[0].hurt_poise(10.0, 0.0);
        h.end_frame(&mut w, &mut f, 0.1);
        assert!(h.phantoms.is_empty());
        assert_eq!((f.get(&11015106), f.get(&11015102)), (Some(&true), Some(&false)));
        assert!(h.ui.messages.iter().any(|m| matches!(&m.0, Prompt::Named(MSG_VANQUISHED, _))));
    }

    #[test]
    fn team_type_gravity_and_map_hits_reach_the_character() {
        let mut chr = crate::game::tests::chr();
        let mut w = crate::game::tests::world(&mut chr, 50.0);
        w.npcs[0].entity = 6024;
        w.npcs[0].stats.hostile = false;
        w.npcs[0].set_start_pose(0);
        let mut h = host();
        let mut f = Flags::new();
        let mut b = Bind { host: &mut h, world: &mut w };
        assert!(b.command(2004, 2, &[Arg::I(6024), Arg::I(9)], &mut f));
        assert!(b.world.npcs[0].stats.hostile && b.world.npcs[0].posed);
        assert!(b.command(2004, 2, &[Arg::I(6024), Arg::I(0)], &mut f));
        assert!(b.world.npcs[0].stats.hostile, "0 keeps the team");
        assert!(b.command(2004, 44, &[Arg::I(6024), Arg::I(8)], &mut f));
        assert!(!b.world.npcs[0].stats.hostile && !b.world.npcs[0].posed);
        assert!(b.command(2004, 10, &[Arg::I(6024), Arg::I(0)], &mut f));
        assert!(b.command(2004, 31, &[Arg::I(6024), Arg::I(1)], &mut f));
        assert!(!b.world.npcs[0].gravity && !b.world.npcs[0].map_hits);
        assert!(b.command(2004, 10, &[Arg::I(6024), Arg::I(1)], &mut f));
        assert!(b.command(2004, 31, &[Arg::I(6024), Arg::I(0)], &mut f));
        assert!(b.world.npcs[0].gravity && b.world.npcs[0].map_hits);
        // Backread: unloaded and back; an NPC the events disabled stays disabled.
        assert!(b.command(2004, 29, &[Arg::I(6024), Arg::I(1)], &mut f));
        assert!(!b.world.npcs[0].enabled);
        assert!(b.command(2004, 29, &[Arg::I(6024), Arg::I(0)], &mut f));
        assert!(b.world.npcs[0].enabled);
        b.world.npcs[0].enabled = false;
        assert!(b.command(2004, 29, &[Arg::I(6024), Arg::I(1)], &mut f));
        assert!(b.command(2004, 29, &[Arg::I(6024), Arg::I(0)], &mut f));
        assert!(!b.world.npcs[0].enabled);
        assert!(b.command(2004, 39, &[Arg::I(6024), Arg::I(0)], &mut f));
        assert!(b.world.npcs[0].frozen);
        assert!(b.command(2004, 39, &[Arg::I(6024), Arg::I(1)], &mut f));
        assert!(!b.world.npcs[0].frozen);
    }

    /// IfCharacterHasSpEffect reads the real effects (the mimic's 5421 chest form), and a
    /// player ForceAnimationPlayback plays the hero's event clip (the mimic's bite 7521).
    #[test]
    fn speffect_conditions_and_player_event_clips() {
        let mut chr = crate::game::tests::chr();
        let mut w = crate::game::tests::world(&mut chr, 50.0);
        w.npcs[0].entity = 1510200;
        let chest = crate::speffect::Def { id: 5421, duration: f32::INFINITY, anim_offset: 10000, category: 100, ..Default::default() };
        w.npcs[0].effects.set_resident(&[chest]);
        w.hero.as_mut().unwrap().1.clips.events = vec![(7521, 0)];
        let mut h = host();
        let mut f = Flags::new();
        let mut b = Bind { host: &mut h, world: &mut w };
        assert_eq!(b.condition(4, 5, &[Arg::I(1), Arg::I(1510200), Arg::I(5421), Arg::I(1)], &f), Some(true));
        assert_eq!(b.condition(4, 5, &[Arg::I(1), Arg::I(1510200), Arg::I(5420), Arg::I(0)], &f), Some(true));
        assert_eq!(b.condition(4, 5, &[Arg::I(1), Arg::I(PLAYER), Arg::I(5421), Arg::I(1)], &f), Some(false));
        assert!(b.command(2003, 18, &[Arg::I(PLAYER), Arg::I(7521), Arg::I(0), Arg::I(0), Arg::I(0)], &mut f));
        assert_eq!(b.world.hero.as_ref().unwrap().1.action, crate::actor::Action::Event);
        // Unknown clips are logged, not fatal.
        assert!(b.command(2003, 18, &[Arg::I(PLAYER), Arg::I(9999), Arg::I(0), Arg::I(0), Arg::I(0)], &mut f));
    }

    #[test]
    fn cutscenes_that_move_the_player_warp() {
        let (mut h, mut w) = (host(), world());
        h.map = (18, 1);
        let mut f = Flags::new();
        let mut b = Bind { host: &mut h, world: &mut w };
        // The Asylum crow: PlayCutsceneToPlayer, then PlayCutsceneAndWarpPlayer to Firelink.
        assert!(b.command(2002, 3, &[Arg::I(180125), Arg::I(0), Arg::I(PLAYER)], &mut f));
        assert_eq!(b.host.warp, None);
        assert!(b.command(2002, 4, &[Arg::I(100225), Arg::I(0), Arg::I(1022100), Arg::I(10), Arg::I(2), Arg::I(PLAYER)], &mut f));
        assert_eq!(b.host.warp, Some(("m10_02_00_00".to_string(), 1022100)));
        // Both play: the crow here, the landing in Firelink after the warp.
        assert_eq!(b.host.cutscenes, vec![(180125, None), (100225, Some("m10_02_00_00".to_string()))]);
        // The intro plays here, then puts the hero in his cell.
        assert!(b.command(2002, 2, &[Arg::I(180101), Arg::I(0), Arg::I(1812011), Arg::I(18), Arg::I(1)], &mut f));
        assert_eq!(b.host.cutscenes.last(), Some(&(180101, None)));
        assert_eq!(b.host.warp, Some(("m18_01_00_00".to_string(), 1812011)));
        // To all players (no player argument).
        assert!(b.command(2002, 2, &[Arg::I(150120), Arg::I(0), Arg::I(1502100), Arg::I(15), Arg::I(1)], &mut f));
        assert_eq!(b.host.warp, Some(("m15_01_00_00".to_string(), 1502100)));
    }

    /// Sen's blades: `CreateDamagingObject(.., dummy 101, .., radius 0.3, lifespan 0, repetition
    /// 2)`. Lifespan 0 lasts for good, the hero is struck again every 2 s, from the dummy poly.
    #[test]
    fn a_lasting_damage_object_strikes_again_after_its_repetition_time() {
        let (mut h, mut w) = (host(), world());
        h.dummies = vec![vec![crate::map::ObjDummy { id: 101, pos: [0.0, 1.0, 0.2], bone: -1, dir: [0.0, 0.0, 1.0], local: [0.0, 0.0, 1.0] }]];
        let atk = crate::combat::Attack::new(50.0, 0.0, [-1, -1]);
        h.damagers.push(Damager::new(0, 101, 0.3, 0.0, 2.0, atk));
        let mut f = Flags::new();
        let hp = |w: &World| w.hero.as_ref().unwrap().1.hp;
        let mut hits = 0;
        for _ in 0..30 * 5 {
            let before = hp(&w);
            h.end_frame(&mut w, &mut f, 1.0 / 30.0);
            if hp(&w) < before {
                hits += 1;
                w.hero.as_mut().unwrap().1.hp = before;
            }
        }
        assert_eq!(hits, 3, "at 0, 2 and 4 s (the dummy, not the centre 5 m away, touches him)");
        assert_eq!(h.damagers.len(), 1, "lifespan 0 never runs out");
    }

    #[test]
    fn damage_object_hits_the_hero_once_and_breaks_only_visible_walls() {
        use crate::dynamic::Breakable;
        let (mut h, mut w) = (host(), world());
        // Object 0 (centre [0, 1.25, 5]) carries the damage; 1 is a wall beside it, 2 its hidden spare.
        let (lo, hi) = ([-1.0, 0.0, 5.4], [1.0, 2.5, 5.6]);
        h.parts.extend([([0.0, 0.0, 5.5], lo, hi); 2]);
        h.vis = vec![ObjVis::default(); 3];
        h.vis[2].hidden = true;
        w.breakables = (1..3)
            .map(|p| {
                let mut b = Breakable::new(p, "o8520", lo, hi, 1.0);
                b.defense = 90.0;
                b
            })
            .collect();
        w.hero.as_mut().unwrap().1.body.pos = [0.0, 0.0, 4.5];
        let atk = crate::combat::Attack { obj: 100.0, ..crate::combat::Attack::new(200.0, 0.8, [-1, -1]) };
        h.damagers.push(Damager::new(0, -1, 0.8, 0.1, 0.0, atk));
        let mut f = Flags::new();
        let hp = w.hero.as_ref().unwrap().1.hp;
        h.end_frame(&mut w, &mut f, 1.0 / 30.0);
        let hurt = w.hero.as_ref().unwrap().1.hp;
        assert!(hurt < hp, "hero hit: {hp} -> {hurt}");
        assert!(!w.breakables[0].intact() && w.breakables[1].intact(), "only the visible wall breaks");
        assert_eq!(w.broken, vec![0]);
        h.end_frame(&mut w, &mut f, 1.0 / 30.0);
        assert_eq!(w.hero.as_ref().unwrap().1.hp, hurt, "one hit per damage object");
        for _ in 0..3 {
            h.end_frame(&mut w, &mut f, 1.0 / 30.0);
        }
        assert!(h.damagers.is_empty(), "expires after its lifespan");
    }

    #[test]
    fn activate_hit_and_standing_on_hit() {
        let (mut h, mut w) = (host(), world());
        h.hits.insert(1813121, 10..20);
        h.hits.insert(1813120, 20..30);
        let mut f = Flags::new();
        let mut b = Bind { host: &mut h, world: &mut w };
        // Constructor switches the gateway's invisible wall off.
        assert!(b.command(2011, 1, &[Arg::I(1813121), Arg::I(0)], &mut f));
        assert!(b.host.hits_off.contains(&1813121));
        assert_eq!(std::mem::take(&mut b.host.hits_dirty), vec![1813121]);
        // Switching it off again changes nothing; unknown parts are ignored.
        b.command(2011, 1, &[Arg::I(1813121), Arg::I(0)], &mut f);
        b.command(2011, 1, &[Arg::I(42), Arg::I(0)], &mut f);
        assert!(b.host.hits_dirty.is_empty());
        // IfPlayerStandingOnHit follows the triangle under the hero.
        let on = |b: &mut Bind, t: Option<usize>| {
            b.host.standing = t;
            b.condition(11, 2, &[Arg::I(1), Arg::I(1813120)], &f)
        };
        assert_eq!(on(&mut b, None), Some(false));
        assert_eq!(on(&mut b, Some(15)), Some(false));
        assert_eq!(on(&mut b, Some(25)), Some(true));
        // A map reload brings the part back (the events switch it off again).
        b.host.reload(b.world);
        assert!(b.host.hits_off.is_empty());
        assert_eq!(b.host.hits_dirty, vec![1813121]);
    }

    #[test]
    fn the_characters_take_the_light_of_the_collision_underfoot() {
        let mut h = Host { map: (15, 1), ..Default::default() };
        h.places = vec![(0..10, -1), (10..20, -1)];
        h.hit_envs = vec![3, 7];
        let (mut w, mut f) = (World::new(GameParams::default(), 30.0), Flags::default());
        let mut at = |h: &mut Host, t: Option<usize>| {
            h.standing = t;
            h.begin_frame(false);
            h.end_frame(&mut w, &mut f, 0.1);
        };
        at(&mut h, None);
        assert_eq!(h.hero_env, None, "no ground yet: the map's own light");
        at(&mut h, Some(5));
        assert_eq!(h.hero_env, Some(3));
        at(&mut h, Some(15));
        assert_eq!(h.hero_env, Some(7));
        at(&mut h, None);
        assert_eq!(h.hero_env, Some(7), "kept in the air");
        at(&mut h, Some(25));
        assert_eq!(h.hero_env, Some(7), "kept off the map's own collision");
    }

    #[test]
    fn helpers() {
        assert_eq!(map_ids("m10_01_00_00"), (10, 1));
        assert_eq!(model_number("o1318"), Some(1318));
        assert_eq!(model_number("o1318_0001"), Some(1318));
    }

    #[test]
    fn a_collisions_place_and_the_banners_fade() {
        // -1: the map's own; positive: its own; other negatives: no place.
        assert_eq!(place_of(-1, (18, 1), None), Some(1810));
        assert_eq!(place_of(-1, (10, 2), None), Some(1020));
        assert_eq!(place_of(-1, (10, 1), Some(1011)), None, "-1 keeps the place");
        assert_eq!(place_of(1011, (10, 1), Some(1010)), Some(1011));
        assert_eq!(place_of(-1011, (10, 1), None), None);
        assert_eq!(place_alpha(0.4), Some(0.5));
        assert_eq!(place_alpha(1.0), Some(1.0));
        assert_eq!(place_alpha(2.5), Some(1.0));
        assert!(place_alpha(2.85).is_some_and(|a| (a - 0.5).abs() < 1e-4));
        assert_eq!(place_alpha(3.2), None);
        // Stepping from place to place: a banner on each change only.
        let mut h = Host { map: (10, 1), ..Default::default() };
        h.places = vec![(0..10, 1010), (10..20, -1011), (20..30, 1011), (30..40, -1)];
        let (mut w, mut f) = (World::new(GameParams::default(), 30.0), Flags::default());
        let mut at = |h: &mut Host, t: Option<usize>| {
            h.standing = t;
            h.begin_frame(false);
            h.end_frame(&mut w, &mut f, 0.1);
        };
        at(&mut h, Some(5));
        assert_eq!((h.ui.place, h.ui.place_banner.map(|b| b.0)), (Some(1010), Some(1010)));
        for _ in 0..40 {
            at(&mut h, Some(6));
        }
        assert_eq!((h.ui.place, h.ui.place_banner), (Some(1010), None), "once per entry");
        at(&mut h, Some(15));
        at(&mut h, None);
        assert_eq!((h.ui.place, h.ui.place_banner), (Some(1010), None), "a neutral border, the air");
        at(&mut h, Some(25));
        assert_eq!(h.ui.place_banner.map(|b| b.0), Some(1011));
        for _ in 0..40 {
            at(&mut h, Some(35));
        }
        at(&mut h, Some(25));
        assert_eq!((h.ui.place, h.ui.place_banner), (Some(1011), None), "Parish, -1, Parish: no flash");
        // A death respawns him elsewhere in the map: no name, as in the original.
        h.reload(&mut World::new(GameParams::default(), 30.0));
        at(&mut h, None);
        at(&mut h, Some(5));
        assert_eq!((h.ui.place, h.ui.place_banner), (Some(1010), None), "silent after a respawn");
        at(&mut h, Some(25));
        assert_eq!(h.ui.place_banner.map(|b| b.0), Some(1011), "the next step names the place again");
        // Respawned in the very place he died in, the next change still shows its name.
        for _ in 0..40 {
            at(&mut h, Some(26));
        }
        h.reload(&mut World::new(GameParams::default(), 30.0));
        at(&mut h, Some(26));
        assert_eq!(h.ui.place_banner, None);
        at(&mut h, Some(5));
        assert_eq!(h.ui.place_banner.map(|b| b.0), Some(1010));
        // The first ground of a map on -1 names the map.
        let mut h = Host { map: (18, 1), ..Default::default() };
        h.places = vec![(0..10, -1)];
        at(&mut h, Some(3));
        assert_eq!((h.ui.place, h.ui.place_banner.map(|b| b.0)), (Some(1810), Some(1810)));
    }
}
